// SPDX-License-Identifier: MIT OR Apache-2.0

//! The process monitor: ends the programs the session's blocklist blocks,
//! and records each block. ADR-0018 records its design.
//!
//! # What it enforces, and when
//!
//! The [`ServiceEngine`] publishes an immutable
//! [`Enforcement`](crate::engine::Enforcement) right after every change to
//! the session: a copy of the core engine, the session's blocklist and who
//! started the session. The monitor reads only that copy
//! ([`ServiceEngine::enforcement`]) and the service's clock, never the
//! engine's lock, the store or the logs, so a client or a reader holding
//! `keitora.db` can't delay a termination (ADR-0017). From the clock it
//! computes what is blocked now ([`Enforcement::blocking_at`](crate::engine::Enforcement::blocking_at)):
//! the blocklist during focus, paused or not, and during a break when the
//! blocklist sets `block_during_breaks`; nothing otherwise. So a phase
//! change applies at the next scan even while a save holds the engine.
//!
//! Every [`POLL_INTERVAL`], on a thread of its own, it reads the copy, and
//! if a program can be blocked (the blocklist has an app target), looks at
//! every running process once. A program already running when focus starts
//! is ended at the next scan, as is one started later. Each scan starts
//! [`POLL_INTERVAL`] after the previous one started, not after it finished,
//! and looks at the newest processes first (`K32EnumProcesses` lists them,
//! in practice, in the order they started): so a program just started is
//! ended within about [`POLL_INTERVAL`] even on a busy machine where a scan
//! of every process is slow, rather than within that plus two scans.
//! Looking at one
//! process that panics is logged once, and the scan goes on with the next;
//! a whole scan that panics is logged, and the next one runs as usual, with
//! its rules built again. Each finished scan moves a counter that the
//! service's main loop checks every tick ([`ProcessMonitor::check_progress`]):
//! a scan stuck in a system call is logged, once.
//!
//! # Which processes it ends (`keitora_core::app`, "What the service must do")
//!
//! Only the processes of the user who started the session: the pipe server
//! reads the starter's SID from the client's token when the session starts
//! (ADR-0018). [`Owner`] says where: [`Owner::InteractiveUser`], what the
//! installed service uses, ends the starter's processes in every Windows
//! session, so signing out and in again, which gives a new session id, or
//! a second session of the same user (Remote Desktop, fast user switching)
//! never escapes a session; [`Owner::User`] ends that user's processes in
//! its own session only, and nothing unless the starter has that SID. For
//! each process id (`K32EnumProcesses`), it:
//!
//! 1. opens the process with `PROCESS_QUERY_LIMITED_INFORMATION` and
//!    `SYNCHRONIZE` only, and keeps that handle until it is done with the
//!    process, so that its id can't be reused meanwhile;
//! 2. reads its token: the process must run as the starter's SID (and,
//!    for an [`Owner::User`], in its session), never as `SYSTEM`, `LOCAL SERVICE` or `NETWORK
//!    SERVICE` (#10). Elevated processes of that user are ended too: a
//!    session can't be escaped by running a program as administrator;
//! 3. reads its image path from the kernel (`QueryFullProcessImageNameW`
//!    with flags 0), never from its memory; if that fails, it is left alone;
//! 4. if the path holds a `~` and is on a local drive (`GetDriveTypeW`;
//!    never a network drive or a UNC path), expands it once per process
//!    (by id and creation time): it opens the image by its kernel path
//!    (`\Device\HarddiskVolumeN\…`) with `NtCreateFile`, refusing any
//!    reparse point (`OBJ_DONT_REPARSE`) and asking only for its
//!    attributes, and reads the open file's normalized name
//!    (`GetFinalPathNameByHandleW`). No symbolic link, junction or mount
//!    point can make the service, as `SYSTEM`, open a network share. It
//!    asks the matcher about both forms: blocked if either is, protected if
//!    either is, and protected wins. If the expansion fails, only the short
//!    form is checked, and the first failure is logged, without the path;
//! 5. leaves it alone unless it is blocked, isn't a protected (PPL)
//!    process, hasn't exited, the published copy is still the one the scan
//!    started with, and it still blocks at that instant;
//! 6. opens it again, by the same id, with `PROCESS_TERMINATE` only, ends
//!    it, and queues a block record.
//!
//! Protected programs are `explorer.exe` and the `System32` list in the
//! Windows directory, read with `GetSystemWindowsDirectoryW` (if that fails,
//! nothing is blocked at all, and every scan tries again), and Keitora's own
//! executables: the service's module path and fixed file names next to it,
//! never from a client, `HKCU` or a manifest. The service's own process is
//! never ended either.
//!
//! # Browsers
//!
//! While what the session blocks now includes a website target, a scan
//! also looks at the browsers, by the file name of their image in any
//! folder, with the same owner, protected and PPL rules (ADR-0028):
//!
//! - a supported browser (Chrome, Edge, Brave) is ended once its extension
//!   hasn't been active for the whole grace and the process has been seen
//!   for as long (T-4.6), and recorded as `Google Chrome`,
//!   `Microsoft Edge` or `Brave`;
//! - a browser the extension can't run in
//!   ([`UNSUPPORTED_BROWSERS`](crate::extension::UNSUPPORTED_BROWSERS))
//!   is ended as soon as it is seen, with no grace, and recorded with its
//!   display name (T-4.7).
//!
//! Sessions that block only apps, breaks that don't block and idle never
//! touch them, nor `msedgewebview2.exe`, which runs the desktop app.
//!
//! # System tools (T-5.6)
//!
//! While a strict session that started with the setting
//! `block_system_tools` on is active, in focus or in a break
//! ([`Enforcement::blocks_system_tools_at`](crate::engine::Enforcement::blocks_system_tools_at)),
//! a scan also ends [`SYSTEM_TOOLS`] (Task Manager and the service
//! management tools), by the file name of their image in any folder, as
//! soon as they are seen, with the same owner, protected and PPL rules,
//! whatever the session's blocklist holds. Each is recorded with its name
//! in [`SYSTEM_TOOLS`]. It is a deterrent against stopping the service on
//! impulse, not a barrier: an administrator has other ways
//! (`docs/threat-model.md`).
//!
//! # Before a session starts (T-6.18)
//!
//! `ListAppsToClose` asks which open programs a session with a blocklist
//! would end at once, so that the desktop app warns the user. `preview`
//! answers it on the request's own thread, with the code a scan opens,
//! filters and matches processes with, and ends and records nothing
//! (ADR-0042).
//!
//! # Recording blocks
//!
//! Each ended process is queued, without waiting, on a bounded queue; a
//! thread of its own records what is queued in the store as block events
//! (`kind` app, `target` the app target's name, never a path), in one
//! transaction per batch, and publishes each as `TargetBlocked`, with the
//! time of the service's clock when it was ended. A full queue drops the
//! record and counts it, so the monitor never waits; the store bounds how
//! many events it keeps (`store::MAX_BLOCK_EVENTS`).
//!
//! # Logs
//!
//! Nothing here logs a program's name or path, or a blocklist. Each block is
//! logged at `DEBUG` without either.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use keitora_sys::security::Token;

use crate::engine::ServiceEngine;
use crate::extension::Extensions;

mod preview;
mod recorder;
mod rules;
mod scan;
mod system_tools;
#[cfg(test)]
mod testing;

pub(crate) use self::preview::apps_to_close;
use self::recorder::Recorder;
use self::scan::Scanner;
pub(crate) use self::scan::{SERVICE_ACCOUNT_SIDS, keitora_exes};
pub use self::system_tools::{SYSTEM_TOOL_EXE_PREFIX_ENV, SYSTEM_TOOLS, SystemTools};

/// How often the monitor looks at the running processes. A blocked program
/// is ended within about this long of starting: scans start this often,
/// unless one takes longer, and look at the newest processes first.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// The shortest wait between two scans, even after one that took longer than
/// [`POLL_INTERVAL`]: on a machine so busy that a scan takes that long, the
/// monitor still never scans without a break.
const MIN_PAUSE: Duration = Duration::from_millis(50);

/// How many calls of [`ProcessMonitor::check_progress`] in a row may see no
/// scan finish before a stuck scan is logged: about ten seconds at the
/// service's tick, twenty scans' worth.
pub const STALL_CHECKS: u32 = 10;

/// Whose processes the monitor may end (#10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// The user who started the running session, by the SID the pipe
    /// server read from the client's token (ADR-0018), in **every** Windows
    /// session: what the installed service uses. Despite the name, it is
    /// not whoever sits at the console: another user never matches, signed
    /// in or not, while the starter's processes are ended in the session
    /// they started from, in a session they sign in to later (signing out
    /// and in gives a new session id) and in any other session of theirs
    /// (Remote Desktop, fast user switching). The starter's session id
    /// plays no part. With no session, nothing is ended.
    ///
    /// A session restored after a restart keeps its starter's SID, saved
    /// with its snapshot (ADR-0019); one whose snapshot names no starter
    /// ends nothing.
    InteractiveUser,
    /// Only processes whose token user is `sid` (text form, as
    /// [`keitora_sys::security::current_process_sid`] returns it) and that
    /// run in Terminal Services session `session_id`, and only while the
    /// running session was started by that user (the starter's SID is
    /// `sid`): what `--console` uses, with its own user and session.
    User {
        /// The SID, such as `S-1-5-21-…-1001`.
        sid: String,
        /// The session's id.
        session_id: u32,
    },
}

impl Owner {
    /// The current process's own user and session: what `--console` uses,
    /// as the service then runs as the interactive user.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Identity`] if the process's token can't be read.
    pub fn current_process() -> Result<Self, MonitorError> {
        let token = Token::of_current_process().map_err(MonitorError::Identity)?;
        Ok(Self::User {
            sid: token.user_sid().map_err(MonitorError::Identity)?,
            session_id: token.session_id().map_err(MonitorError::Identity)?,
        })
    }
}

/// Why the monitor couldn't start, or its owner couldn't be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MonitorError {
    /// The current process's user or session couldn't be read.
    #[error("couldn't read the current process's user and session")]
    Identity(#[source] std::io::Error),
    /// A thread of the monitor couldn't be started.
    #[error("couldn't start a thread of the process monitor")]
    Spawn(#[source] std::io::Error),
}

/// The running monitor: a thread that scans and ends processes, and one
/// that records blocks. See the [module documentation](self).
pub struct ProcessMonitor {
    /// Tells the scanning thread to stop.
    stop: Sender<()>,
    /// The scanning thread.
    scanner: JoinHandle<()>,
    /// The recording thread.
    recorder: Recorder,
    /// How many scans finished, moved by the scanning thread.
    scans: Arc<AtomicU64>,
    /// What [`ProcessMonitor::check_progress`] saw last.
    watch: Watch,
}

/// What a check of the scan count found worth logging.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    /// Nothing new.
    Normal,
    /// Scans just got stuck.
    Stuck,
    /// Scans finish again after being stuck.
    Resumed,
}

/// What [`ProcessMonitor::check_progress`] remembers between calls.
#[derive(Debug, Default)]
struct Watch {
    /// The scan count it saw last.
    scans: u64,
    /// How many calls in a row saw it unchanged.
    unchanged: u32,
    /// Whether a stuck scan was logged and not yet its recovery.
    stalled: bool,
}

impl fmt::Debug for ProcessMonitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessMonitor").finish_non_exhaustive()
    }
}

impl ProcessMonitor {
    /// Starts watching processes, on a thread of its own, and enforcing
    /// what `engine` publishes on `owner`'s processes, until
    /// [`ProcessMonitor::shutdown`]. The first scan runs at once.
    ///
    /// It leaves browsers alone whatever their extension's status, and
    /// takes the system tools to be [`SYSTEM_TOOLS`]; the service uses
    /// [`ProcessMonitor::start_with_extensions`].
    ///
    /// # Errors
    ///
    /// [`MonitorError::Spawn`] if a thread can't be started; nothing runs
    /// then.
    pub fn start(engine: Arc<ServiceEngine>, owner: Owner) -> Result<Self, MonitorError> {
        Self::start_scanner(engine, owner, None, SystemTools::default())
    }

    /// Like [`ProcessMonitor::start`], and also ends, during a session that
    /// blocks a website, the browsers whose extension `extensions` hasn't
    /// seen active for its whole grace (T-4.6; see the [module
    /// documentation](self)). `system_tools` says which programs are the
    /// system tools: [`SystemTools::default`] but in tests.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Spawn`] if a thread can't be started; nothing runs
    /// then.
    pub fn start_with_extensions(
        engine: Arc<ServiceEngine>,
        owner: Owner,
        extensions: Arc<Extensions>,
        system_tools: SystemTools,
    ) -> Result<Self, MonitorError> {
        Self::start_scanner(engine, owner, Some(extensions), system_tools)
    }

    /// Starts the threads, with browsers checked through `extensions` if
    /// given.
    fn start_scanner(
        engine: Arc<ServiceEngine>,
        owner: Owner,
        extensions: Option<Arc<Extensions>>,
        system_tools: SystemTools,
    ) -> Result<Self, MonitorError> {
        let (records, recorder) =
            recorder::start(Arc::clone(&engine)).map_err(MonitorError::Spawn)?;
        let scanner = Scanner::new(engine, owner, records, extensions, system_tools);
        let (stop, stopped) = mpsc::channel();
        let scans = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&scans);
        let spawned = thread::Builder::new()
            .name("process monitor".to_owned())
            .spawn(move || scan_until_stopped(scanner, &stopped, &counter));
        match spawned {
            Ok(scanner) => {
                let monitor = Self {
                    stop,
                    scanner,
                    recorder,
                    scans,
                    watch: Watch::default(),
                };
                // Logging is the one step between starting the threads and
                // handing them over that could panic, in a subscriber. Then
                // the threads are stopped before the panic goes on, so that
                // a caller that tries again doesn't end up with a second
                // monitor running beside this one (#192).
                if let Err(panic) = catch_unwind(AssertUnwindSafe(|| {
                    tracing::info!("the process monitor started");
                })) {
                    monitor.stop_threads();
                    resume_unwind(panic);
                }
                Ok(monitor)
            }
            Err(error) => {
                // The scanner, and with it the queue's sender, was dropped
                // with the closure, so the recorder ends.
                recorder.shutdown();
                Err(MonitorError::Spawn(error))
            }
        }
    }

    /// Checks that scans still finish; the service calls it every tick.
    /// After [`STALL_CHECKS`] calls in a row that see no scan finish, as
    /// when a system call never returns, it logs an error, once, and logs
    /// again when scans resume. It never waits on the monitor.
    pub fn check_progress(&mut self) {
        match self.watch.observe(self.scans.load(Ordering::Relaxed)) {
            Progress::Normal => {}
            Progress::Stuck => tracing::error!(
                "the process monitor's scan is stuck, so blocked programs may not be ended"
            ),
            Progress::Resumed => tracing::info!("the process monitor's scans finish again"),
        }
    }

    /// Stops watching and waits for its threads; nothing is ended after it
    /// returns. Blocks still waiting to be recorded are dropped, so this
    /// waits for one write to the store at most.
    pub fn shutdown(self) {
        let stopped = self.stop_threads();
        if stopped.scanner_panicked {
            tracing::error!("the process monitor's thread panicked");
        }
        if stopped.recorder_panicked {
            tracing::error!("the block recorder's thread panicked");
        }
        tracing::info!("the process monitor stopped");
    }

    /// Stops the threads and waits for them, the scanner first, as it holds
    /// the recorder's queue, without logging anything.
    fn stop_threads(self) -> Stopped {
        // An error means the thread is gone already.
        let _ = self.stop.send(());
        let scanner_panicked = self.scanner.join().is_err();
        let recorder_panicked = !self.recorder.stop();
        Stopped {
            scanner_panicked,
            recorder_panicked,
        }
    }
}

/// Which of the monitor's threads had panicked, once stopped.
#[derive(Debug, Clone, Copy)]
struct Stopped {
    /// The scanning thread.
    scanner_panicked: bool,
    /// The recording thread.
    recorder_panicked: bool,
}

impl Watch {
    /// Notes that `scans` scans have finished so far.
    fn observe(&mut self, scans: u64) -> Progress {
        if scans != self.scans {
            self.scans = scans;
            self.unchanged = 0;
            if self.stalled {
                self.stalled = false;
                return Progress::Resumed;
            }
            return Progress::Normal;
        }
        self.unchanged = self.unchanged.saturating_add(1);
        if self.unchanged >= STALL_CHECKS && !self.stalled {
            self.stalled = true;
            return Progress::Stuck;
        }
        Progress::Normal
    }
}

/// How long to wait for the next scan once one took `scan`: what is left
/// of [`POLL_INTERVAL`], but never less than [`MIN_PAUSE`].
fn pause_after(scan: Duration) -> Duration {
    POLL_INTERVAL.saturating_sub(scan).max(MIN_PAUSE)
}

/// Scans every [`POLL_INTERVAL`], counted from the start of each scan, until
/// `stop` receives a message or is closed, counting each finished scan in
/// `scans`.
fn scan_until_stopped(mut scanner: Scanner, stop: &Receiver<()>, scans: &AtomicU64) {
    let mut panicking = false;
    loop {
        let started = Instant::now();
        if catch_unwind(AssertUnwindSafe(|| scanner.scan())).is_err() {
            scanner.forget_rules();
            if panicking {
                tracing::debug!("a scan of the process monitor panicked again");
            } else {
                tracing::error!(
                    "a scan of the process monitor panicked; the next one runs as usual"
                );
            }
            panicking = true;
        } else {
            panicking = false;
        }
        scans.fetch_add(1, Ordering::Relaxed);
        match stop.recv_timeout(pause_after(started.elapsed())) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_core::model::{SitePattern, Target};
    use keitora_ipc::{PageRequest, Request, Response};

    use super::testing::{self, DUMMY_ENV, Dummy};
    use super::*;
    use crate::extension::ExtensionSettings;
    use crate::pipe::{ClientIdentity, RequestHandler as _};

    /// What a dummy runs: it sleeps, but only as a dummy, so that running
    /// the ignored tests doesn't wait for it.
    #[test]
    #[ignore = "run by the monitor's tests as a dummy program to block"]
    fn dummy_process_waits() {
        if std::env::var_os(DUMMY_ENV).is_some() {
            thread::sleep(Duration::from_secs(30));
        }
    }

    fn start_request() -> Request {
        Request::StartSession {
            blocklist_id: "work".to_owned(),
            preset: PomodoroPreset::default(),
            lock: LockKind::None,
        }
    }

    #[test]
    fn the_interactive_owner_ends_the_starters_programs_and_no_one_elses() {
        let dir = testing::sandbox("interactive-owner");
        let exe = format!("zq-t26-unit-{}.exe", std::process::id());
        let engine = testing::engine(&dir, &[testing::blocking(&exe)]);
        let monitor =
            ProcessMonitor::start(Arc::clone(&engine), Owner::InteractiveUser).expect("starts");
        let own = ClientIdentity::of_current_process().expect("the identity");
        let mut dummy = Dummy::launch(&dir, &exe, "monitor::tests::dummy_process_waits");

        // Started by another user, in this very session: nothing of this
        // user is ended.
        let foreign = ClientIdentity {
            sid: "S-1-5-21-1-2-3-1001".to_owned(),
            ..own
        };
        assert_eq!(
            engine.handle_from(Some(&foreign), start_request()),
            Response::Ok
        );
        assert!(
            !dummy.exits_within(Duration::from_millis(1500)),
            "another user's session ends nothing of this user's"
        );
        assert_eq!(
            engine.handle(Request::StopSession { text: None }),
            Response::Ok
        );

        // Started in the process itself: this user's program is ended.
        assert_eq!(engine.handle(start_request()), Response::Ok);
        assert!(
            dummy.exits_within(Duration::from_secs(3)),
            "the starter's blocked program is ended"
        );
        monitor.shutdown();
        drop(dummy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What the warning before a session names (`preview`) is what the
    /// monitor then ends, browsers included.
    #[test]
    fn a_session_ends_at_once_exactly_the_programs_the_warning_named() {
        const WAITS: &str = "monitor::tests::dummy_process_waits";
        let dir = testing::sandbox("warning-and-scan");
        let prefix = format!("zq-t618-unit-{}-", std::process::id());
        let game = format!("{prefix}game.exe");
        let mut blocklist = testing::blocking(&game);
        blocklist.targets.push(Target::Site {
            pattern: SitePattern::new("example.com"),
        });
        let browsers = ExtensionSettings::with_exe_prefix(&prefix);
        let engine = Arc::into_inner(testing::engine(&dir, &[blocklist]))
            .expect("not shared yet")
            .with_browsers(browsers.clone());
        let engine = Arc::new(engine);
        let mut closed =
            [&game, &format!("{prefix}firefox.exe")].map(|exe| Dummy::launch(&dir, exe, WAITS));
        let mut chrome = Dummy::launch(&dir, &format!("{prefix}chrome.exe"), WAITS);

        let named = engine.handle(Request::ListAppsToClose {
            blocklist_id: "work".to_owned(),
        });
        let Response::AppsToClose { mut names } = named else {
            panic!("not the names: {named:?}");
        };
        assert_eq!(names, [game.as_str(), "Mozilla Firefox"]);

        assert_eq!(engine.handle(start_request()), Response::Ok);
        let monitor = ProcessMonitor::start_with_extensions(
            Arc::clone(&engine),
            Owner::InteractiveUser,
            Arc::new(Extensions::new(
                browsers,
                Arc::new(crate::clock::SystemClock::new()),
                Arc::new(testing::NoEvents),
            )),
            SystemTools::default(),
        )
        .expect("starts");
        for dummy in &mut closed {
            assert!(dummy.exits_within(Duration::from_secs(5)), "it is ended");
        }
        assert!(
            !chrome.exits_within(Duration::from_millis(1200)),
            "a supported browser has its grace"
        );
        monitor.shutdown();
        let events = engine.handle(Request::GetBlockEvents {
            page: PageRequest::new(0, 100).expect("a valid page"),
        });
        let Response::BlockEvents { items, .. } = events else {
            panic!("not the block events: {events:?}");
        };
        let mut ended: Vec<String> = items.into_iter().map(|event| event.target).collect();
        ended.sort();
        names.sort();
        assert_eq!(ended, names);
        drop((closed, chrome));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A subscriber that panics on every record from the monitor's module: the one
    /// way to make starting the monitor panic once its threads run.
    struct PanicOnMonitorRecords;

    impl tracing::Subscriber for PanicOnMonitorRecords {
        fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

        fn event(&self, record: &tracing::Event<'_>) {
            if record.metadata().target() == "keitora_service::monitor" {
                panic!("a panic injected by the test");
            }
        }

        fn enter(&self, _span: &tracing::span::Id) {}

        fn exit(&self, _span: &tracing::span::Id) {}
    }

    #[test]
    fn a_panic_once_the_threads_run_stops_them_before_it_goes_on() {
        let dir = testing::sandbox("panic-once-started");
        let engine = testing::engine(&dir, &[]);
        let started = tracing::subscriber::with_default(PanicOnMonitorRecords, || {
            catch_unwind(AssertUnwindSafe(|| {
                ProcessMonitor::start(Arc::clone(&engine), Owner::InteractiveUser)
            }))
        });
        assert!(started.is_err(), "the panic goes on to the caller");
        // The scanning and recording threads each hold the engine until they
        // end: they were joined before the panic went on (#192).
        assert_eq!(Arc::strong_count(&engine), 1, "no thread of it runs");
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_current_process_owner_is_its_own_user_and_session() {
        let token = Token::of_current_process().expect("the token");
        assert_eq!(
            Owner::current_process().expect("reads"),
            Owner::User {
                sid: token.user_sid().expect("a SID"),
                session_id: token.session_id().expect("a session"),
            }
        );
    }

    #[test]
    fn a_stuck_scan_is_noticed_after_enough_checks_and_its_recovery_too() {
        let mut watch = Watch::default();
        assert_eq!(watch.observe(1), Progress::Normal);
        for _ in 0..STALL_CHECKS - 1 {
            assert_eq!(watch.observe(1), Progress::Normal);
        }
        assert_eq!(
            watch.observe(1),
            Progress::Stuck,
            "after STALL_CHECKS checks"
        );
        assert_eq!(watch.observe(1), Progress::Normal, "logged once");
        assert_eq!(watch.observe(2), Progress::Resumed);
        assert_eq!(watch.observe(3), Progress::Normal);
    }

    #[test]
    fn polls_every_half_second() {
        assert_eq!(POLL_INTERVAL, Duration::from_millis(500));
    }

    #[test]
    fn the_next_scan_starts_half_a_second_after_the_last_one_started() {
        assert_eq!(pause_after(Duration::ZERO), POLL_INTERVAL);
        assert_eq!(
            pause_after(Duration::from_millis(120)),
            Duration::from_millis(380)
        );
        assert_eq!(pause_after(Duration::from_millis(470)), MIN_PAUSE);
        assert_eq!(pause_after(Duration::from_secs(3)), MIN_PAUSE);
    }
}
