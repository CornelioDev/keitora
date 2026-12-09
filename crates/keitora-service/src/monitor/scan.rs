// SPDX-License-Identifier: MIT OR Apache-2.0

//! One scan of the running processes: find the owner's processes that the
//! published blocklist blocks, and end them. See the [parent
//! module](super) for the rules each step follows.

use std::cell::Cell;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::Arc;

use keitora_core::app::ProtectedProcesses;
use keitora_sys::file_system::{drive_type, long_path_name};
use keitora_sys::process::{ProcessAccess, ProcessHandle, current_process_id, process_ids};
use keitora_sys::remote_desktop::{active_console_session_id, user_token};
use keitora_sys::security::Token;
use keitora_sys::system_information::system_windows_directory;

use super::Owner;
use super::recorder::{BlockRecord, RecordSender};
use super::rules::{Decision, Rules};
use crate::engine::{Enforcement, ServiceEngine};

/// The file names of Keitora's executables, next to the service's own:
/// the service, the native messaging host, and the desktop app under its
/// crate's name and under its product name (which Tauri's bundler gives it,
/// T-6.1).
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
const SERVICE_ACCOUNT_SIDS: [&str; 3] = ["S-1-5-18", "S-1-5-19", "S-1-5-20"];

/// Whose processes a scan may end, resolved for that scan.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Resolved {
    /// The token user's SID, in text form.
    sid: String,
    /// The Terminal Services session.
    session_id: u32,
}

/// Whether a scan goes on after one process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    /// Look at the next process.
    Continue,
    /// What to enforce changed: stop here, the next scan uses the new copy.
    Stop,
}

/// The monitor's state between scans. It lives on the monitor's thread.
#[derive(Debug)]
pub(super) struct Scanner {
    /// The engine, read through [`ServiceEngine::enforcement`] only.
    engine: Arc<ServiceEngine>,
    /// Whose processes may be ended.
    owner: Owner,
    /// The service's own process id, never ended.
    own_id: u32,
    /// The full paths of Keitora's executables, from the service's own
    /// module path.
    keitora_exes: Vec<String>,
    /// The protected programs, once the Windows directory was read.
    protected: Option<ProtectedProcesses>,
    /// The copy the rules were built from.
    seen: Option<Arc<Enforcement>>,
    /// The rules of `seen`; `None` when nothing is blocked.
    rules: Option<Rules>,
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
    /// A short path couldn't be expanded.
    long_path: Cell<bool>,
    /// The owner couldn't be resolved.
    owner: Cell<bool>,
}

impl Scanner {
    /// A scanner that enforces what `engine` publishes on `owner`'s
    /// processes, and sends blocks to `records`.
    pub(super) fn new(engine: Arc<ServiceEngine>, owner: Owner, records: RecordSender) -> Self {
        Self {
            engine,
            owner,
            own_id: current_process_id(),
            keitora_exes: keitora_exes(),
            protected: None,
            seen: None,
            rules: None,
            records,
            logged: Logged::default(),
        }
    }

    /// Forgets the rules, so that the next scan builds them again: after a
    /// scan panicked, they may be half built.
    pub(super) fn forget_rules(&mut self) {
        self.seen = None;
        self.rules = None;
    }

    /// One scan: reads what to enforce, and if anything is blocked, looks at
    /// every running process once.
    pub(super) fn scan(&mut self) {
        let enforcement = self.engine.enforcement();
        self.update_rules(&enforcement);
        let Some(rules) = &self.rules else {
            return;
        };
        let Some(owner) = self.resolve_owner() else {
            return;
        };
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
        for id in ids {
            if SYSTEM_PROCESS_IDS.contains(&id) || id == self.own_id {
                continue;
            }
            if self.enforce_on(id, rules, &owner, &enforcement) == Next::Stop {
                break;
            }
        }
    }

    /// Builds the rules of `enforcement` if they aren't built yet.
    fn update_rules(&mut self, enforcement: &Arc<Enforcement>) {
        if self
            .seen
            .as_ref()
            .is_some_and(|seen| Arc::ptr_eq(seen, enforcement))
        {
            return;
        }
        self.rules = match enforcement.blocklist() {
            None => None,
            // With no Windows directory nothing is protected, so nothing is
            // blocked (`keitora_core::app`, "What the service must do").
            Some(blocklist) => self
                .protected()
                .map(|protected| Rules::new(blocklist, &protected)),
        };
        self.seen = Some(Arc::clone(enforcement));
    }

    /// The protected programs, reading the Windows directory the first
    /// time; `None` while it can't be read.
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
                    let exes: Vec<&str> = self.keitora_exes.iter().map(String::as_str).collect();
                    self.protected = Some(ProtectedProcesses::new(&windows_dir, &exes));
                }
                Err(error) => {
                    if !self.logged.windows_dir.replace(true) {
                        tracing::error!(
                            "couldn't read the Windows directory, so nothing is blocked: {error}"
                        );
                    }
                }
            }
        }
        self.protected.clone()
    }

    /// Whose processes this scan may end, or `None` if no one's.
    fn resolve_owner(&self) -> Option<Resolved> {
        let resolved = match &self.owner {
            Owner::User { sid, session_id } => Ok(Resolved {
                sid: sid.clone(),
                session_id: *session_id,
            }),
            Owner::InteractiveUser => interactive_user(),
        };
        match resolved {
            Ok(resolved) => {
                self.logged.owner.set(false);
                Some(resolved)
            }
            Err(error) => {
                if !self.logged.owner.replace(true) {
                    tracing::info!(
                        "no one is signed in at the console, so nothing is ended: {error}"
                    );
                }
                None
            }
        }
    }

    /// Looks at the process `id`, and ends it if it is `owner`'s and the
    /// rules block it. Any failure to learn something leaves the process
    /// alone.
    fn enforce_on(
        &self,
        id: u32,
        rules: &Rules,
        owner: &Resolved,
        enforcement: &Arc<Enforcement>,
    ) -> Next {
        // Held until the process is ended: while it is open, Windows can't
        // give `id` to another process, so the second handle opened below,
        // by the same id, is to this very process.
        let Ok(process) = ProcessHandle::open(id, ProcessAccess::Inspect) else {
            return Next::Continue;
        };
        if !is_owners(&process, owner) {
            return Next::Continue;
        }
        // From the kernel, never from the process's memory; without it the
        // process isn't ended.
        let Ok(image) = process.image_path() else {
            return Next::Continue;
        };
        let short = image.to_string_lossy();
        let long = self.long_form(&image, &short);
        let Decision::Blocked(target) = rules.decide(&short, long.as_deref()) else {
            return Next::Continue;
        };
        // A protected (PPL) process is never ended, and one whose protection
        // can't be read counts as protected.
        if process.is_protected().unwrap_or(true) || process.has_exited().unwrap_or(true) {
            return Next::Continue;
        }
        // A stop or the end of a phase may have come since the scan began.
        if !Arc::ptr_eq(&self.engine.enforcement(), enforcement) {
            return Next::Stop;
        }
        let Ok(terminator) = ProcessHandle::open(id, ProcessAccess::Terminate) else {
            return Next::Continue;
        };
        if terminator.terminate(EXIT_CODE).is_err() {
            return Next::Continue;
        }
        drop(process);
        // Neither the program's name nor its path is logged.
        tracing::debug!("ended a blocked process");
        self.records.send(BlockRecord {
            at: self.engine.wall_time(),
            target,
        });
        Next::Continue
    }

    /// The long form of `image` (whose text is `short`) when it holds a `~`
    /// and is on a local drive, from `GetLongPathNameW`; `None` when it
    /// needs none, isn't on a local drive, or can't be expanded. A failure
    /// is logged once, without the path.
    fn long_form(&self, image: &OsStr, short: &str) -> Option<String> {
        if !short.contains('~') {
            return None;
        }
        let root = local_drive_root(short)?;
        if !drive_type(OsStr::new(&root)).is_local() {
            return None;
        }
        match long_path_name(image) {
            Ok(long) => Some(long.to_string_lossy().into_owned()),
            Err(error) => {
                if !self.logged.long_path.replace(true) {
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

/// The user signed in at the console and that session, from the session's
/// token (`WTSQueryUserToken`, which only `LocalSystem` may call).
fn interactive_user() -> Result<Resolved, String> {
    let session_id = active_console_session_id().ok_or("no session is at the console")?;
    let token = user_token(session_id).map_err(|error| error.to_string())?;
    let sid = token.user_sid().map_err(|error| error.to_string())?;
    Ok(Resolved { sid, session_id })
}

/// Whether `process` runs as `owner`'s SID in `owner`'s session, and not as
/// a service account. A token that can't be read is no one's.
fn is_owners(process: &ProcessHandle, owner: &Resolved) -> bool {
    let Ok(token) = Token::of_process(process) else {
        return false;
    };
    if token.session_id().ok() != Some(owner.session_id) {
        return false;
    }
    token
        .user_sid()
        .is_ok_and(|sid| sid == owner.sid && !SERVICE_ACCOUNT_SIDS.contains(&sid.as_str()))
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

/// The full paths of Keitora's executables: the service's own module path
/// (`GetModuleFileNameW`, through [`std::env::current_exe`]) and
/// [`KEITORA_EXE_NAMES`] next to it. Never from a client, `HKCU` or a
/// manifest.
fn keitora_exes() -> Vec<String> {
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
    fn the_current_process_is_its_owners() {
        let token = Token::of_current_process().expect("the token");
        let owner = Resolved {
            sid: token.user_sid().expect("a SID"),
            session_id: token.session_id().expect("a session"),
        };
        let process =
            ProcessHandle::open(current_process_id(), ProcessAccess::Inspect).expect("opens");
        assert!(is_owners(&process, &owner));
        let other_session = Resolved {
            session_id: owner.session_id.wrapping_add(1),
            ..owner.clone()
        };
        assert!(!is_owners(&process, &other_session));
        let system = Resolved {
            sid: "S-1-5-18".to_owned(),
            ..owner
        };
        assert!(!is_owners(&process, &system));
    }
}
