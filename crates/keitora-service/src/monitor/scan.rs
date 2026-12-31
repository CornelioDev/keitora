// SPDX-License-Identifier: MIT OR Apache-2.0

//! One scan of the running processes: find the session owner's processes
//! that the published blocklist blocks and, while it blocks a website, the
//! browsers whose extension isn't active and the browsers the extension
//! can't run in, and, while a strict session ends them, the system tools,
//! and end them. See the [parent module](super) for the rules each step
//! follows.
//!
//! [`Programs`] opens, filters and names a process. The warning before a
//! session starts ([`super::preview`]) uses it too, and [`Rules`],
//! [`unsupported_browser`] and [`Program::can_be_ended`], so that it names
//! what a scan would end.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use keitora_core::app::ProtectedProcesses;
use keitora_core::clock::MonotonicInstant;
use keitora_core::model::{Blocklist, Target};
use keitora_ipc::Browser;
use keitora_sys::file_system::{drive_type, open_without_reparse};
use keitora_sys::process::{ProcessAccess, ProcessHandle, current_process_id, process_ids};
use keitora_sys::security::Token;
use keitora_sys::system_information::system_windows_directory;

use super::Owner;
use super::recorder::{BlockRecord, RecordSender};
use super::rules::{Decision, Rules};
use super::system_tools::SystemTools;
use crate::engine::{Enforcement, ServiceEngine};
use crate::extension::{ExtensionSettings, Extensions, display_name};
use crate::pipe::ClientIdentity;

/// The file names of Keitora's executables, next to the service's own:
/// the service, the native messaging host, and the desktop app under its
/// crate's name, as the MSI installs it, and under its product name (which
/// Tauri's bundler would give it).
pub(super) const KEITORA_EXE_NAMES: [&str; 4] = [
    "keitora-service.exe",
    "keitora-nmh.exe",
    "keitora-desktop.exe",
    "Keitora.exe",
];

/// The exit code of an ended process.
const EXIT_CODE: u32 = 1;

/// Process ids that never name a program to end: the idle process and the
/// `System` process.
const SYSTEM_PROCESS_IDS: [u32; 2] = [0, 4];

/// The SIDs of the service accounts, whose processes are never ended,
/// whatever the owner: `SYSTEM`, `LOCAL SERVICE` and `NETWORK SERVICE`.
pub(crate) const SERVICE_ACCOUNT_SIDS: [&str; 3] = ["S-1-5-18", "S-1-5-19", "S-1-5-20"];

/// The start of the kernel's name of a volume on a local disk (fixed,
/// removable or a mounted virtual disk). Only image paths under such a
/// device are opened to expand their short names.
const LOCAL_VOLUME_PREFIX: &str = r"\device\harddiskvolume";

/// Whose processes a scan may end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Candidates {
    /// The token user's SID, in text form: the session's starter's.
    sid: String,
    /// The Terminal Services session the process must run in, or `None`
    /// for any session.
    session_id: Option<u32>,
}

impl Candidates {
    /// The processes of `user` in every Windows session.
    pub(super) fn everywhere(user: &ClientIdentity) -> Self {
        Self {
            sid: user.sid.clone(),
            session_id: None,
        }
    }

    /// Whose processes the monitor for `owner` may end in a session
    /// started by `starter`; `None` if no one's.
    ///
    /// - [`Owner::InteractiveUser`]: the starter's SID, in every Windows
    ///   session, so that signing out and in again, which gives a new
    ///   session id, or a second session of the same user, never escapes a
    ///   session. Another user never has that SID.
    /// - [`Owner::User`]: its SID in its session, and only if the starter
    ///   has that SID.
    fn of(owner: &Owner, starter: &ClientIdentity) -> Option<Self> {
        match owner {
            Owner::InteractiveUser => Some(Self::everywhere(starter)),
            Owner::User { sid, session_id } => (*sid == starter.sid).then(|| Self {
                sid: sid.clone(),
                session_id: Some(*session_id),
            }),
        }
    }

    /// Whether a process whose token user is `sid`, in session
    /// `session_id`, is one of them. A service account's never is.
    fn include(&self, sid: &str, session_id: u32) -> bool {
        sid == self.sid
            && !SERVICE_ACCOUNT_SIDS.contains(&sid)
            && self.session_id.is_none_or(|wanted| wanted == session_id)
    }
}

/// Opens, filters and names processes, for a scan and for the warning
/// before a session starts.
#[derive(Debug)]
pub(super) struct Programs {
    /// The service's own process id, never ended.
    own_id: u32,
    /// The long form of each process's image path whose short form holds a
    /// `~`, or `None` where it couldn't be expanded, so that a process is
    /// opened on disk once, not on every scan. Pruned to the running
    /// processes after each scan, and emptied while nothing is blocked.
    long_forms: RefCell<HashMap<ProcessKey, Option<String>>>,
    /// Whether it was logged already that a short path couldn't be expanded.
    long_path_logged: Cell<bool>,
}

/// A running process that a session could end, held open: while it is,
/// Windows can't give its id to another process.
#[derive(Debug)]
pub(super) struct Program {
    /// The process, opened for inspection only.
    process: ProcessHandle,
    /// Its id.
    id: u32,
    /// Its image path, as Windows reports it.
    short: String,
    /// The long form of `short`, when it holds a `~` and was expanded.
    long: Option<String>,
}

impl Program {
    /// Its image path, as Windows reports it.
    pub(super) fn short(&self) -> &str {
        &self.short
    }

    /// The long form of its image path, if it was expanded.
    pub(super) fn long(&self) -> Option<&str> {
        self.long.as_deref()
    }

    /// Whether it may be ended: a protected (PPL) process never is, and one
    /// whose protection can't be read counts as protected; one that has
    /// exited has nothing to end.
    pub(super) fn can_be_ended(&self) -> bool {
        !self.process.is_protected().unwrap_or(true) && !self.process.has_exited().unwrap_or(true)
    }
}

/// Whether a scan goes on after one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// Look at the next process.
    Continue,
    /// What to enforce changed: stop here, the next scan uses the new copy.
    Stop,
}

/// A process, by its id and creation time: an id alone can name another
/// process once the first one ends.
type ProcessKey = (u32, u64);

/// Why a process is to be ended, so that the check right before ending it
/// asks whether that reason still holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    /// What the session's blocklist blocks now: an app target, or a browser
    /// while it blocks a website.
    Blocklist,
    /// A system tool, while the session ends them (T-5.6).
    SystemTool,
}

/// What one scan enforces, read once at its start.
#[derive(Debug)]
struct Scope<'a> {
    /// The rules of the blocklist, while it blocks now.
    rules: Option<&'a Rules>,
    /// Which browsers to end, while the blocklist blocks a website.
    browsers: Option<BrowserCheck<'a>>,
    /// The protected programs, while the session ends the system tools;
    /// `None` while it doesn't.
    system_tools: Option<&'a ProtectedProcesses>,
    /// Whose processes may be ended.
    candidates: &'a Candidates,
    /// The published copy the scan started with.
    enforcement: &'a Arc<Enforcement>,
}

/// Which browsers a scan ends, when the session blocks a website: the
/// unsupported ones at once, and the supported ones whose extension hasn't
/// been active for the whole grace, read once at the start of the scan.
#[derive(Debug)]
struct BrowserCheck<'a> {
    /// The browsers' names and the grace.
    extensions: &'a Extensions,
    /// When the scan started, by the service's clock.
    now: MonotonicInstant,
    /// Whether each browser, in the order of [`Browser::ALL`], has been
    /// without an active extension for at least the grace.
    overdue: [bool; Browser::ALL.len()],
}

impl BrowserCheck<'_> {
    /// Whether `browser` has been without an active extension for at least
    /// the grace.
    fn is_overdue(&self, browser: Browser) -> bool {
        Browser::ALL
            .iter()
            .zip(self.overdue)
            .any(|(&candidate, overdue)| candidate == browser && overdue)
    }
}

/// The monitor's state between scans. It lives on the monitor's thread.
#[derive(Debug)]
pub(super) struct Scanner {
    /// The engine, read through [`ServiceEngine::enforcement`] and
    /// [`ServiceEngine::clock`] only.
    engine: Arc<ServiceEngine>,
    /// Whose processes may be ended, with the session's starter.
    owner: Owner,
    /// Opens and names the processes.
    programs: Programs,
    /// The full paths of Keitora's executables, from the service's own
    /// module path.
    keitora_exes: Vec<String>,
    /// The protected programs, once the Windows directory was read.
    protected: Option<ProtectedProcesses>,
    /// The rules, with the blocklist they were built from: built again when
    /// the published blocklist is another one.
    rules: Option<(Arc<Blocklist>, Rules)>,
    /// The browsers' extension statuses, when the monitor ends browsers
    /// without an active extension during a session that blocks a website
    /// (T-4.6), and the unsupported browsers at once (T-4.7); `None` to
    /// leave browsers alone.
    extensions: Option<Arc<Extensions>>,
    /// When each browser process was first seen by a scan while browsers
    /// could be ended, by id and creation time: one is ended only once it
    /// has been seen running for the whole grace. Pruned to the running
    /// processes after each scan, and emptied while browsers can't be
    /// ended.
    first_seen: RefCell<HashMap<ProcessKey, MonotonicInstant>>,
    /// Which programs are the system tools.
    system_tools: SystemTools,
    /// Where blocks go to be recorded.
    records: RecordSender,
    /// Failures already logged, so that a scan every 500 ms doesn't repeat
    /// them.
    logged: Logged,
}

/// Which failures were logged already.
#[derive(Debug, Default)]
struct Logged {
    /// The Windows directory couldn't be read.
    windows_dir: Cell<bool>,
    /// The processes couldn't be listed.
    process_ids: Cell<bool>,
    /// The session's starter isn't the monitor's owner.
    owner: Cell<bool>,
    /// Looking at one process panicked.
    process_panic: Cell<bool>,
}

impl Scanner {
    /// A scanner that enforces what `engine` publishes on `owner`'s
    /// processes, and sends blocks to `records`. With `extensions`, it
    /// also ends, during a session that blocks a website, the browsers whose
    /// extension isn't active and the browsers the extension can't run in.
    /// While a strict session ends the system tools, it ends the programs
    /// that `system_tools` names.
    pub(super) fn new(
        engine: Arc<ServiceEngine>,
        owner: Owner,
        records: RecordSender,
        extensions: Option<Arc<Extensions>>,
        system_tools: SystemTools,
    ) -> Self {
        Self {
            engine,
            owner,
            programs: Programs::new(),
            keitora_exes: keitora_exes(),
            protected: None,
            rules: None,
            extensions,
            first_seen: RefCell::default(),
            system_tools,
            records,
            logged: Logged::default(),
        }
    }

    /// Forgets the rules and the long forms, so that the next scan builds
    /// them again: after a scan panicked, they may be half built.
    pub(super) fn forget_rules(&mut self) {
        self.rules = None;
        self.programs.long_forms.get_mut().clear();
    }

    /// What to check of the browsers in a scan that enforces `blocklist`:
    /// `None` unless the scanner ends browsers and the blocklist has a
    /// website.
    fn browser_check(&self, blocklist: &Blocklist) -> Option<BrowserCheck<'_>> {
        let extensions = self.extensions.as_deref()?;
        if !blocks_a_site(blocklist) {
            return None;
        }
        let now = self.engine.clock().monotonic();
        let grace = extensions.settings().grace();
        let overdue = Browser::ALL.map(|browser| {
            extensions
                .inactive_since(browser)
                .is_some_and(|since| now.saturating_duration_since(since) >= grace)
        });
        Some(BrowserCheck {
            extensions,
            now,
            overdue,
        })
    }

    /// One scan: reads what to enforce now, and if any program can be
    /// blocked, looks at every running process once.
    pub(super) fn scan(&mut self) {
        let enforcement = self.engine.enforcement();
        let blocking = enforcement.blocking_at(self.engine.clock());
        let ends_system_tools = enforcement.blocks_system_tools_at(self.engine.clock());
        let starter = match &blocking {
            Some(blocking) => Some(blocking.owner()),
            None if ends_system_tools => enforcement.owner(),
            None => None,
        };
        let Some(starter) = starter else {
            self.programs.long_forms.get_mut().clear();
            self.first_seen.get_mut().clear();
            return;
        };
        let Some(candidates) = self.resolve_owner(starter) else {
            self.first_seen.get_mut().clear();
            return;
        };
        // With no Windows directory nothing is protected, so nothing is
        // ended, and the next scan tries again.
        let ready = match &blocking {
            Some(blocking) => self.update_rules(blocking.blocklist()),
            None => self.protected().is_some(),
        };
        if !ready {
            return;
        }
        let rules = blocking
            .as_ref()
            .and(self.rules.as_ref())
            .map(|(_, rules)| rules);
        let browsers = blocking
            .as_ref()
            .and_then(|blocking| self.browser_check(blocking.blocklist()));
        if browsers.is_none() {
            self.first_seen.borrow_mut().clear();
        }
        let system_tools = if ends_system_tools {
            self.protected.as_ref()
        } else {
            None
        };
        let blocks_an_app = rules.is_some_and(|rules| !rules.blocks_nothing());
        if !blocks_an_app && browsers.is_none() && system_tools.is_none() {
            // No app to block, no browser and no system tool to end: no
            // path is read, no file opened.
            self.programs.long_forms.borrow_mut().clear();
            return;
        }
        let ids = match process_ids() {
            Ok(ids) => {
                self.logged.process_ids.set(false);
                ids
            }
            Err(error) => {
                if !self.logged.process_ids.replace(true) {
                    tracing::error!("couldn't list the running processes: {error}");
                }
                return;
            }
        };
        let scope = Scope {
            rules,
            browsers,
            system_tools,
            candidates: &candidates,
            enforcement: &enforcement,
        };
        // Newest first: `K32EnumProcesses` lists the processes, in practice,
        // in the order they started, so a program just started is ended at
        // the start of a scan, not after every other process was looked at.
        for &id in ids.iter().rev() {
            // One process that makes a call panic is skipped; the others
            // are still looked at.
            let looked = catch_unwind(AssertUnwindSafe(|| self.enforce_on(id, &scope)));
            match looked {
                Ok(Next::Continue) => {}
                Ok(Next::Stop) => break,
                Err(_) => {
                    if !self.logged.process_panic.replace(true) {
                        tracing::error!(
                            "looking at a process panicked; the scan goes on with the next one"
                        );
                    }
                }
            }
        }
        let running: HashSet<u32> = ids.into_iter().collect();
        self.programs
            .long_forms
            .borrow_mut()
            .retain(|(id, _), _| running.contains(id));
        self.first_seen
            .borrow_mut()
            .retain(|(id, _), _| running.contains(id));
    }

    /// Builds the rules of `blocklist` unless they are built already.
    /// Returns whether they are built; with no Windows directory nothing is
    /// protected, so nothing is blocked (`keitora_core::app`, "What the
    /// service must do"), and the next scan tries again.
    fn update_rules(&mut self, blocklist: &Arc<Blocklist>) -> bool {
        if self
            .rules
            .as_ref()
            .is_some_and(|(built_for, _)| Arc::ptr_eq(built_for, blocklist))
        {
            return true;
        }
        self.rules = None;
        let Some(protected) = self.protected() else {
            return false;
        };
        self.rules = Some((Arc::clone(blocklist), Rules::new(blocklist, &protected)));
        true
    }

    /// The protected programs, reading the Windows directory until it is
    /// read once; `None` while it can't be.
    fn protected(&mut self) -> Option<ProtectedProcesses> {
        if self.protected.is_none() {
            let windows_dir = system_windows_directory()
                .map_err(|error| error.to_string())
                .and_then(|dir| {
                    dir.into_string()
                        .map_err(|_| "it isn't valid Unicode".to_owned())
                });
            match windows_dir {
                Ok(windows_dir) => {
                    if self.logged.windows_dir.replace(false) {
                        tracing::info!("the Windows directory was read; blocking applies");
                    }
                    let exes: Vec<&str> = self.keitora_exes.iter().map(String::as_str).collect();
                    self.protected = Some(ProtectedProcesses::new(&windows_dir, &exes));
                }
                Err(error) => {
                    if !self.logged.windows_dir.replace(true) {
                        tracing::error!(
                            "couldn't read the Windows directory, so nothing is blocked; \
                             every scan tries again: {error}"
                        );
                    }
                }
            }
        }
        self.protected.clone()
    }

    /// Whose processes this scan may end, in a session `starter` started
    /// ([`Candidates::of`]); `None` if no one's.
    fn resolve_owner(&self, starter: &ClientIdentity) -> Option<Candidates> {
        let candidates = Candidates::of(&self.owner, starter);
        if candidates.is_some() {
            self.logged.owner.set(false);
        } else if !self.logged.owner.replace(true) {
            tracing::info!(
                "the session was started by another user than the monitor's owner, so nothing \
                 is ended"
            );
        }
        candidates
    }

    /// Looks at the process `id`, and ends it if it is one of the scope's
    /// candidates and [`Scanner::decide`] says to end it. Any failure to
    /// learn something leaves the process alone.
    fn enforce_on(&self, id: u32, scope: &Scope<'_>) -> Next {
        // Held until the process is ended: while it is open, Windows can't
        // give `id` to another process, so the second handle opened below,
        // by the same id, is to this very process.
        let Some(program) = self.programs.open(id, scope.candidates) else {
            return Next::Continue;
        };
        let Some((target, reason)) = self.decide(scope, &program) else {
            return Next::Continue;
        };
        if !program.can_be_ended() {
            return Next::Continue;
        }
        // A change to the session, or the end of a phase, may have come
        // since the scan began.
        let clock = self.engine.clock();
        let still_applies = match reason {
            Reason::Blocklist => scope.enforcement.blocking_at(clock).is_some(),
            Reason::SystemTool => scope.enforcement.blocks_system_tools_at(clock),
        };
        if !Arc::ptr_eq(&self.engine.enforcement(), scope.enforcement) || !still_applies {
            return Next::Stop;
        }
        let Ok(terminator) = ProcessHandle::open(id, ProcessAccess::Terminate) else {
            return Next::Continue;
        };
        if terminator.terminate(EXIT_CODE).is_err() {
            return Next::Continue;
        }
        drop(program);
        // Neither the program's name nor its path is logged.
        tracing::debug!("ended a blocked process");
        self.records.send(BlockRecord {
            at: self.engine.clock().wall(),
            target,
        });
        Next::Continue
    }

    /// What to record `program` as, and why it is to be ended; `None` to
    /// leave it alone. In this order:
    ///
    /// 1. the blocklist's rules: blocked by an app target, or protected,
    ///    which leaves it alone whatever follows;
    /// 2. a system tool, while the session ends them, unless protected;
    /// 3. a browser to end: an unsupported one, or a supported one past its
    ///    grace.
    fn decide(&self, scope: &Scope<'_>, program: &Program) -> Option<(String, Reason)> {
        let (short, long) = (program.short(), program.long());
        if let Some(rules) = scope.rules {
            match rules.decide(short, long) {
                Decision::Blocked(target) => return Some((target, Reason::Blocklist)),
                Decision::Protected => return None,
                Decision::Allowed => {}
            }
        }
        if let Some(protected) = scope.system_tools
            && let Some(tool) =
                file_names(short, long).find_map(|name| self.system_tools.tool_of_exe(name))
        {
            let is_protected = protected.is_protected(short)
                || long.is_some_and(|long| protected.is_protected(long));
            return (!is_protected).then(|| (tool.to_owned(), Reason::SystemTool));
        }
        let check = scope.browsers.as_ref()?;
        if let Some(name) = unsupported_browser(check.extensions.settings(), program) {
            return Some((name.to_owned(), Reason::Blocklist));
        }
        let browser = self.browser_to_end(check, program)?;
        Some((display_name(browser).to_owned(), Reason::Blocklist))
    }

    /// The browser that `program` is (by file name, in any folder), if
    /// `check` says to end it now: the browser has been without an active
    /// extension for the whole grace, and the process has been seen running
    /// for the whole grace. A browser process is noted when first seen,
    /// whatever its extension's status, so that the grace counts from then.
    fn browser_to_end(&self, check: &BrowserCheck<'_>, program: &Program) -> Option<Browser> {
        let settings = check.extensions.settings();
        let browser = file_names(program.short(), program.long())
            .find_map(|name| settings.browser_of_exe(name))?;
        let created = program.process.creation_time().ok()?;
        let first_seen = *self
            .first_seen
            .borrow_mut()
            .entry((program.id, created))
            .or_insert(check.now);
        let grace = settings.grace();
        let seen_long_enough = check.now.saturating_duration_since(first_seen) >= grace;
        (check.is_overdue(browser) && seen_long_enough).then_some(browser)
    }
}

impl Programs {
    /// No long form known yet; the first that can't be found is logged.
    fn new() -> Self {
        Self {
            own_id: current_process_id(),
            long_forms: RefCell::default(),
            long_path_logged: Cell::new(false),
        }
    }

    /// Like [`Programs::new`], but logs nothing: for a client's request,
    /// which it may repeat as often as it likes.
    pub(super) fn without_logging() -> Self {
        Self {
            long_path_logged: Cell::new(true),
            ..Self::new()
        }
    }

    /// The process `id`, opened for inspection only, if it is one of
    /// `candidates`; `None` for the system's and the service's own, and if
    /// anything about it can't be read, which leaves it alone.
    pub(super) fn open(&self, id: u32, candidates: &Candidates) -> Option<Program> {
        if SYSTEM_PROCESS_IDS.contains(&id) || id == self.own_id {
            return None;
        }
        let process = ProcessHandle::open(id, ProcessAccess::Inspect).ok()?;
        if !is_candidate(&process, candidates) {
            return None;
        }
        // From the kernel, never from the process's memory; without it the
        // process isn't ended.
        let short = process
            .image_path()
            .ok()?
            .into_string()
            .unwrap_or_else(|image| image.to_string_lossy().into_owned());
        let long = self.long_form(&process, id, &short);
        Some(Program {
            process,
            id,
            short,
            long,
        })
    }

    /// The long form of the image path of `process` (`id`), whose Win32
    /// text is `short`, when it holds a `~` and is on a local drive;
    /// `None` when it needs none, isn't on a local drive, or can't be
    /// expanded. Remembered per process, so each is expanded once.
    fn long_form(&self, process: &ProcessHandle, id: u32, short: &str) -> Option<String> {
        if !short.contains('~') {
            return None;
        }
        let root = local_drive_root(short)?;
        if !drive_type(OsStr::new(&root)).is_local() {
            return None;
        }
        let key = process.creation_time().ok().map(|created| (id, created));
        if let Some(key) = key
            && let Some(known) = self.long_forms.borrow().get(&key)
        {
            return known.clone();
        }
        let long = self.expand(process);
        if let Some(key) = key {
            self.long_forms.borrow_mut().insert(key, long.clone());
        }
        long
    }

    /// Expands the image path of `process` to its long form: opens the
    /// image by its kernel path (`\Device\HarddiskVolumeN\…`), refusing any
    /// reparse point on the way and asking only for its attributes, and
    /// reads the normalized name of the open file. So no symbolic link,
    /// junction or mount point can send the service, as `SYSTEM`, to a
    /// network share. A failure is logged once, without the path.
    fn expand(&self, process: &ProcessHandle) -> Option<String> {
        let expanded = process
            .native_image_path()
            .and_then(|native| {
                if is_local_volume_path(&native.to_string_lossy()) {
                    open_without_reparse(&native)
                } else {
                    Err(std::io::Error::other("not on a local volume"))
                }
            })
            .and_then(|file| file.normalized_path());
        match expanded {
            Ok(long) => Some(long.to_string_lossy().into_owned()),
            Err(error) => {
                if !self.long_path_logged.replace(true) {
                    tracing::warn!(
                        "couldn't expand a short path name, so only its short form is checked: \
                         {error}"
                    );
                }
                None
            }
        }
    }
}

/// The file names of an image path, `short`, and of its long form, `long`,
/// when there is one.
fn file_names<'a>(short: &'a str, long: Option<&'a str>) -> impl Iterator<Item = &'a str> {
    [Some(short), long]
        .into_iter()
        .flatten()
        .filter_map(|path| path.rsplit(['\\', '/']).next())
}

/// Whether `blocklist` blocks a website, and so the browsers that can't.
pub(super) fn blocks_a_site(blocklist: &Blocklist) -> bool {
    blocklist
        .targets
        .iter()
        .any(|target| matches!(target, Target::Site { .. }))
}

/// The display name of the unsupported browser that `program` is, by file
/// name in any folder. Only asked while the blocklist blocks a website: such
/// a browser is ended then at once, with no grace (T-4.7).
pub(super) fn unsupported_browser(
    settings: &ExtensionSettings,
    program: &Program,
) -> Option<&'static str> {
    file_names(program.short(), program.long())
        .find_map(|name| settings.unsupported_browser_of_exe(name))
}

/// Whether `process` is one of `candidates`, by its token's user and
/// session. A token that can't be read is no one's.
fn is_candidate(process: &ProcessHandle, candidates: &Candidates) -> bool {
    let Ok(token) = Token::of_process(process) else {
        return false;
    };
    let (Ok(sid), Ok(session_id)) = (token.user_sid(), token.session_id()) else {
        return false;
    };
    candidates.include(&sid, session_id)
}

/// The root (`C:\`) of `path` if it is a drive path, plain or after a
/// `\\?\` or `\\.\` prefix; `None` for a UNC path or anything else.
fn local_drive_root(path: &str) -> Option<String> {
    let rest = [r"\\?\", r"\\.\"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix))
        .unwrap_or(path);
    let mut chars = rest.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let colon = chars.next() == Some(':');
    let separator = chars.next().is_some_and(|c| c == '\\' || c == '/');
    (colon && separator).then(|| format!(r"{letter}:\"))
}

/// Whether `native`, a kernel path, is under a local disk's volume device:
/// `\Device\HarddiskVolume` followed by its number and a separator. Never
/// the network redirector (`\Device\Mup`) or any other device.
fn is_local_volume_path(native: &str) -> bool {
    let Some(head) = native.get(..LOCAL_VOLUME_PREFIX.len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case(LOCAL_VOLUME_PREFIX) {
        return false;
    }
    let rest = native.get(LOCAL_VOLUME_PREFIX.len()..).unwrap_or_default();
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    digits > 0
        && rest
            .get(digits..)
            .is_some_and(|tail| tail.starts_with('\\'))
}

/// The full paths of Keitora's executables: the service's own module path
/// (`GetModuleFileNameW`, through [`std::env::current_exe`]) and
/// [`KEITORA_EXE_NAMES`] next to it. Never from a client, `HKCU` or a
/// manifest.
pub(crate) fn keitora_exes() -> Vec<String> {
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(error) => {
            tracing::warn!(
                "couldn't read the service's own path, so Keitora's programs aren't protected: {error}"
            );
            return Vec::new();
        }
    };
    let mut paths: Vec<PathBuf> = vec![own.clone()];
    if let Some(dir) = own.parent() {
        paths.extend(KEITORA_EXE_NAMES.iter().map(|name| dir.join(name)));
    }
    paths
        .into_iter()
        .filter_map(|path| path.into_os_string().into_string().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_root_of_drive_paths_only() {
        assert_eq!(
            local_drive_root(r"C:\PROGRA~1\a.exe").as_deref(),
            Some(r"C:\")
        );
        assert_eq!(
            local_drive_root(r"\\?\d:\A~1\a.exe").as_deref(),
            Some(r"d:\")
        );
        assert_eq!(
            local_drive_root(r"\\.\E:/A~1/a.exe").as_deref(),
            Some(r"E:\")
        );
        for not_a_drive in [
            r"\\server\share\A~1.exe",
            r"\\?\UNC\server\share\A~1.exe",
            r"C:A~1.exe",
            r"\A~1.exe",
            "",
            r"1:\A~1.exe",
            r"é:\A~1.exe",
        ] {
            assert_eq!(local_drive_root(not_a_drive), None, "{not_a_drive}");
        }
    }

    #[test]
    fn file_names_are_read_from_both_forms_of_a_path() {
        let names: Vec<&str> = file_names(
            r"C:\PROGRA~1\MOZILL~1\firefox.exe",
            Some(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
        )
        .collect();
        assert_eq!(names, ["firefox.exe", "firefox.exe"]);
        let names: Vec<&str> = file_names(r"C:/Tools/Vivaldi.EXE", None).collect();
        assert_eq!(names, ["Vivaldi.EXE"]);
        let names: Vec<&str> = file_names("brave.exe", None).collect();
        assert_eq!(names, ["brave.exe"]);
    }

    #[test]
    fn only_local_volume_devices_are_opened() {
        for local in [
            r"\Device\HarddiskVolume3\PROGRA~1\a.exe",
            r"\device\harddiskvolume12\a.exe",
        ] {
            assert!(is_local_volume_path(local), "{local}");
        }
        for other in [
            r"\Device\Mup\server\share\A~1.exe",
            r"\Device\HarddiskVolume\a.exe",
            r"\Device\HarddiskVolume3",
            r"\Device\HarddiskVolume3x\a.exe",
            r"\Device\HarddiskVolumeShadowCopy1\a.exe",
            r"\??\C:\a.exe",
            r"C:\PROGRA~1\a.exe",
            "",
            "é",
        ] {
            assert!(!is_local_volume_path(other), "{other}");
        }
    }

    #[test]
    fn keitora_exes_are_next_to_the_running_program() {
        let exes = keitora_exes();
        let own = std::env::current_exe().expect("the test binary's path");
        let dir = own.parent().expect("a folder");
        assert_eq!(exes.first(), own.to_str().map(str::to_owned).as_ref());
        for name in KEITORA_EXE_NAMES {
            let expected = dir.join(name);
            assert!(
                exes.iter()
                    .any(|exe| Some(exe.as_str()) == expected.to_str()),
                "{exes:?}"
            );
        }
    }

    #[test]
    fn the_current_process_is_a_candidate_of_its_own_user() {
        let own = ClientIdentity::of_current_process().expect("the identity");
        let process =
            ProcessHandle::open(current_process_id(), ProcessAccess::Inspect).expect("opens");
        let interactive = Candidates::of(&Owner::InteractiveUser, &own).expect("its starter");
        assert!(is_candidate(&process, &interactive));
        let same_session = Owner::User {
            sid: own.sid.clone(),
            session_id: own.session_id,
        };
        let console = Candidates::of(&same_session, &own).expect("the same user");
        assert!(is_candidate(&process, &console));
        let other_session = Owner::User {
            sid: own.sid.clone(),
            session_id: own.session_id.wrapping_add(1),
        };
        let elsewhere = Candidates::of(&other_session, &own).expect("the same user");
        assert!(!is_candidate(&process, &elsewhere));
        let foreign = ClientIdentity {
            sid: "S-1-5-21-1-2-3-1001".to_owned(),
            ..own
        };
        let foreigners = Candidates::of(&Owner::InteractiveUser, &foreign).expect("its starter");
        assert!(!is_candidate(&process, &foreigners));
    }

    #[test]
    fn the_interactive_owner_follows_the_starter_into_every_session() {
        let starter = ClientIdentity {
            sid: "S-1-5-21-1-2-3-1001".to_owned(),
            session_id: 1,
        };
        let candidates = Candidates::of(&Owner::InteractiveUser, &starter).expect("its starter");
        assert_eq!(candidates.session_id, None);
        // Signed out and in again, or a second session of the same user.
        for session_id in [0, 1, 2, 7, u32::MAX] {
            assert!(
                candidates.include("S-1-5-21-1-2-3-1001", session_id),
                "{session_id}"
            );
        }
        assert!(
            !candidates.include("S-1-5-21-1-2-3-1002", 1),
            "another user"
        );
        assert!(!candidates.include("S-1-5-18", 1), "SYSTEM");
    }

    #[test]
    fn a_user_owner_keeps_to_its_session_and_to_a_starter_with_its_sid() {
        let starter = ClientIdentity {
            sid: "S-1-5-21-1-2-3-1001".to_owned(),
            session_id: 1,
        };
        let owner = Owner::User {
            sid: starter.sid.clone(),
            session_id: 1,
        };
        let candidates = Candidates::of(&owner, &starter).expect("the same SID");
        assert!(candidates.include("S-1-5-21-1-2-3-1001", 1));
        assert!(
            !candidates.include("S-1-5-21-1-2-3-1001", 2),
            "another session"
        );
        assert!(
            !candidates.include("S-1-5-21-1-2-3-1002", 1),
            "another user"
        );
        let other_starter = ClientIdentity {
            sid: "S-1-5-21-1-2-3-1002".to_owned(),
            session_id: 1,
        };
        assert_eq!(Candidates::of(&owner, &other_starter), None);
        // A service account never matches, even as the owner's SID.
        let system = Owner::User {
            sid: "S-1-5-18".to_owned(),
            session_id: 0,
        };
        let system_starter = ClientIdentity {
            sid: "S-1-5-18".to_owned(),
            session_id: 0,
        };
        let candidates = Candidates::of(&system, &system_starter).expect("the same SID");
        assert!(!candidates.include("S-1-5-18", 0));
    }
}
