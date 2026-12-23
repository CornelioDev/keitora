// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.6: the process monitor, which detects new
//! processes, ends those the session's blocklist blocks during focus, and
//! records each block.
//!
//! The roadmap's criteria: "a blocked app closes in under 1 s during a
//! session; nothing is touched outside a session", plus its security
//! sub-bullet (the contract in `keitora_core::app`'s docs, "What the service
//! must do") and the carryovers from earlier reviews: ADR-0017's gate
//! (enforcement never waits on the engine's lock or SQLite) and finding L2
//! of the T-2.5 reviews. Caps and retention of block events and history
//! (finding L4 of the T-2.2 review) are in `acceptance_t2_6_retention.rs`.
//!
//! # The API these tests expect (module `keitora_service::monitor`)
//!
//! ```text
//! /// Whose processes the monitor may end (#10).
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub enum Owner {
//!     /// The user who started the running session, by the SID the pipe
//!     /// server read from the client's token (ADR-0018), in every
//!     /// Windows session of that user: what the installed service uses.
//!     /// Another user's processes never match.
//!     InteractiveUser,
//!     /// Only processes whose token user is `sid` (text form, as
//!     /// `keitora_sys::security::current_process_sid` returns it) and that
//!     /// run in Terminal Services session `session_id`, and only while the
//!     /// running session was started by that same user (the starter's
//!     /// SID is `sid`).
//!     User { sid: String, session_id: u32 },
//! }
//! impl Owner {
//!     /// The current process's own user and session: what `--console`
//!     /// uses, as the service then runs as the interactive user.
//!     pub fn current_process() -> Result<Owner, E>;   // E: Debug
//! }
//!
//! pub struct ProcessMonitor { .. }                     // Debug
//! impl ProcessMonitor {
//!     /// Starts watching processes, on a thread of its own, and enforcing
//!     /// what `engine` publishes, until `shutdown`.
//!     pub fn start(
//!         engine: Arc<keitora_service::engine::ServiceEngine>,
//!         owner: Owner,
//!     ) -> Result<ProcessMonitor, E>;                  // E: Debug
//!     /// Stops watching and waits for its thread; nothing is ended after
//!     /// it returns.
//!     pub fn shutdown(self);
//! }
//! ```
//!
//! - The monitor learns what to enforce from the `ServiceEngine` it is given
//!   (ADR-0017: a copy the engine publishes on every transition, never by
//!   waiting on the engine's lock). How the engine publishes it is the
//!   developer's. The engine observes time only in `tick` and in requests,
//!   so these tests call `tick` after moving the test clock, as the running
//!   service does every second.
//! - Each block is recorded in the engine's store as a block event and
//!   published on the engine's `EventSink` as `Event::TargetBlocked`, both
//!   with the time of the engine's clock (the service's one clock).
//! - The running service starts the monitor with `Owner::InteractiveUser`
//!   when it runs as a service, and with `Owner::current_process()` under
//!   `--console`.
//!
//! # Decisions taken for this task (standing authorization)
//!
//! - **When blocking applies** follows `docs/architecture.md`, "Session
//!   lifecycle": during focus the blocklist is enforced; during a break
//!   blocking is lifted unless the blocklist sets `block_during_breaks`;
//!   with no session (never started, stopped, or ran out) nothing is ended.
//!   A process already running when focus starts is ended too: "a blocked
//!   app closes in under 1 s during a session" covers any blocked app, and
//!   otherwise opening it a moment before starting would bypass blocking.
//! - **A paused `RandomText` session keeps blocking** (the maintainer's
//!   decision on L2): pausing must never be a way out of enforcement. A
//!   strict (`UntilTimerEnds`) session can't be paused at all.
//! - **"Under 1 s"** is measured from the moment the dummy program's
//!   process exists (its `spawn` returned) to the moment the test sees it
//!   exit, or, for a program already running, from the moment the change
//!   that makes it blocked (a start answered, a tick, a monitor started)
//!   returns.
//! - **"Logs each block"** is read as: each ended process is recorded once
//!   as a block event (`kind` app, `target` the app's name, never its path)
//!   and published as `TargetBlocked`. The logs themselves never hold a
//!   program's name or path, or a blocklist (`docs/architecture.md`,
//!   "Storage": logs hold no user data). In these tests an app target's
//!   display name always equals its executable's file name, so either is an
//!   acceptable `target`; a full path is not.
//! - **`Owner::User`** makes a process a candidate when both its token
//!   user's SID and its session match, whatever the session's number, and
//!   only while the running session was started by a client with that SID
//!   (ADR-0018). A session started with `ServiceEngine::handle`, without a
//!   pipe, is started by the test process itself.
//!
//! # Criteria covered
//!
//! - **PM1** — a blocked app closes in under 1 s during a session:
//!   `during_focus_only_the_blocked_app_is_closed_in_under_a_second`,
//!   `a_name_target_matches_whatever_the_letter_case`,
//!   `a_path_target_closes_the_program_at_that_path_only`,
//!   `nothing_is_ended_while_idle_and_a_running_app_closes_once_focus_starts`,
//!   `breaks_dont_block_unless_the_blocklist_says_so_and_the_next_focus_does`
//!   (the second focus).
//! - **PM2** — nothing is touched outside a session (no session, a break
//!   of a list that doesn't block during breaks, after a stop, after the
//!   end, programs not on the blocklist, after `shutdown`):
//!   `nothing_is_ended_while_idle_and_a_running_app_closes_once_focus_starts`,
//!   `during_focus_only_the_blocked_app_is_closed_in_under_a_second`,
//!   `a_path_target_closes_the_program_at_that_path_only`,
//!   `breaks_dont_block_unless_the_blocklist_says_so_and_the_next_focus_does`,
//!   `a_blocklist_that_blocks_during_breaks_closes_apps_in_a_break`,
//!   `a_stopped_session_no_longer_blocks`,
//!   `a_strict_session_that_ran_out_no_longer_blocks`,
//!   `nothing_is_ended_after_shutdown`.
//! - **PM3** — a paused `RandomText` session keeps blocking:
//!   `a_paused_random_text_session_keeps_blocking`.
//! - **PM4** — each block is recorded and published, and never logged with
//!   user data:
//!   `each_block_is_recorded_once_and_published_with_the_apps_name`,
//!   `blocking_logs_neither_the_apps_name_nor_its_path_nor_the_blocklist`.
//! - **PM5** (ADR-0017 gate) — enforcement never waits on the engine's lock
//!   or SQLite: while a read-only connection holds a read transaction on
//!   `keitora.db` and a thread keeps writing settings, so that each write
//!   holds the engine's lock for SQLite's busy timeout, two blocked apps
//!   launched one after the other are both closed in under 1 s (so neither
//!   the termination nor the recording of the first holds up the second),
//!   and their events are recorded once the store is free:
//!   `enforcement_doesnt_wait_for_a_store_a_reader_holds`.
//! - **PM6** (security, review M-1) — a program launched through 8.3 short
//!   names is matched on its long form too:
//!   `a_name_target_catches_a_program_launched_through_its_short_name`,
//!   `a_path_target_catches_a_program_launched_through_short_names`.
//! - **PM7** (security, #10) — only processes of the owner's SID in the
//!   owner's session are ended:
//!   `the_current_process_owner_is_its_own_user`,
//!   `a_process_of_another_user_is_never_ended`,
//!   `a_process_in_another_session_is_never_ended`.
//! - **PM8** — the running service runs the monitor:
//!   `the_console_service_closes_a_blocked_app_during_a_session` (compiled
//!   only with debug assertions, like T-2.1's `--console` tests).
//! - Harness checks, no criterion: `the_test_dummy_keeps_running_until_it_is_ended`
//!   shows that a dummy exits only when something ends it, so a dummy that
//!   exits proves the monitor ended it; `log_capture_sees_records_of_other_threads`
//!   shows that the log test can see what the monitor's thread logs.
//!
//! # How the tests stay safe
//!
//! Every program these tests block is a dummy they start themselves: a hard
//! link to this test binary (or a copy, for the 8.3 tests), under a unique
//! name in the test's own folder, run as the ignored test
//! `dummy_process_waits`, which sleeps for 30 s and does nothing else. No
//! real program's name or path is ever put on a blocklist. A dummy still
//! running when its test ends is killed. Tests that run a monitor take one
//! lock, so only one monitor runs at a time in this binary, which also keeps
//! the 1 s timings honest on a slow runner.
//!
//! # Verified by review, not here
//!
//! These can't be produced on a normal CI runner, or only by putting real
//! system programs at risk:
//!
//! - The image path comes from `QueryFullProcessImageNameW` with flags 0,
//!   never from the process's memory (its PEB), nor from `sysinfo`'s
//!   `exe()` unless that is what it calls; if the query fails, the process
//!   isn't ended.
//! - The Windows directory comes from `GetSystemWindowsDirectoryW`; if that
//!   fails, no block is applied at all.
//! - Keitora's own executables are protected, found from the service's own
//!   module path plus fixed file names, never from a client, `HKCU` or a
//!   manifest. Protected programs (`explorer.exe` and the `System32` list)
//!   are never ended, whatever the blocklist says; protected wins over
//!   blocked, also when only the long form of a short path is protected.
//! - Short names are expanded only on a local drive (`GetDriveTypeW`),
//!   never on a network drive or a UNC path, by opening the image's kernel
//!   path (`\Device\HarddiskVolumeN\…`) with `NtCreateFile` and
//!   `OBJ_DONT_REPARSE`, for its attributes only, and reading
//!   `GetFinalPathNameByHandleW`, so no link is ever followed (ADR-0018);
//!   if the expansion fails, only the short form is checked and the
//!   failure is logged (without the path), not on every poll.
//! - `SYSTEM`, `LOCAL SERVICE`, `NETWORK SERVICE` and protected (PPL)
//!   processes are never ended. A session is bound to the SID of the pipe
//!   client that started it, read from the client's token at the
//!   identification level, never from what the client sends; a start
//!   whose client can't be identified is refused. `Owner::InteractiveUser`
//!   ends that starter's processes in every Windows session of theirs, so
//!   signing out and in again doesn't escape a session (ADR-0018, review
//!   H3), and never another user's; with no session nothing is ended.
//! - Enforcement never waits on logs; the monitor's thread survives a panic
//!   in one scan or while looking at one process; polling is every 500 ms
//!   (`K32EnumProcesses`, not `sysinfo`; ADR-0018).
//! - The monitor never launches anything and takes nothing from a client
//!   but the blocklist's text.

#![cfg(test)]

use std::cell::RefCell;
use std::fs;
use std::io;
use std::os::windows::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{BlockEvent, Event, PageRequest, Request, Response, Settings, TargetKind};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::monitor::{Owner, ProcessMonitor};
use keitora_service::pipe::RequestHandler as _;
use keitora_service::store::{DB_FILE_NAME, Store};
use rusqlite::{Connection, OpenFlags};

use self::fake::TestClock;

/// The id of the blocklist the tests start sessions with.
const WORK: &str = "work";

/// The test clock's wall reading when a test starts, in seconds since the
/// Unix epoch (2027-01-15T08:00:00Z).
const WALL_START_SECS: u64 = 1_800_000_000;

/// The roadmap's limit: a blocked app closes in under this.
const LIMIT: Duration = Duration::from_secs(1);

/// How long a program must keep running to count as left alone: four
/// polls of the MVP's 500 ms.
const OBSERVE: Duration = Duration::from_secs(2);

/// How long a test waits for something that should happen before failing.
const WAIT: Duration = Duration::from_secs(20);

/// The environment variable that makes `dummy_process_waits` sleep.
const DUMMY_ENV: &str = "KEITORA_T2_6_DUMMY";

/// How long a dummy runs unless something ends it.
const DUMMY_LIFETIME: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// The test clock
// ---------------------------------------------------------------------------

/// The only place in this file that names `FakeClock`, which the crate's
/// `clippy.toml` bans outside tests.
#[expect(
    clippy::disallowed_types,
    reason = "a test needs a clock it moves by hand; production code never uses FakeClock"
)]
mod fake {
    use std::sync::Arc;
    use std::time::{Duration, SystemTime};

    use keitora_core::clock::{Clock, FakeClock};

    /// A clock the test moves by hand. Clones share the same time.
    #[derive(Debug, Clone)]
    pub(super) struct TestClock(FakeClock);

    impl TestClock {
        /// A clock whose wall reading is `wall`.
        pub(super) fn new(wall: SystemTime) -> Self {
            Self(FakeClock::new(wall))
        }

        /// Lets `by` pass, on both readings.
        pub(super) fn advance(&self, by: Duration) {
            self.0.advance(by).expect("the test clock advances");
        }

        /// A handle on this clock's time, for the engine.
        pub(super) fn shared(&self) -> Arc<dyn Clock + Send + Sync> {
            Arc::new(self.0.clone())
        }
    }
}

// ---------------------------------------------------------------------------
// The dummy program
// ---------------------------------------------------------------------------

/// What every dummy runs: this test binary, asked to run only this test.
/// It sleeps when started by [`launch`], and does nothing when run with
/// `cargo test -- --ignored`.
#[test]
#[ignore = "run only as the dummy program of the other tests"]
fn dummy_process_waits() {
    if std::env::var_os(DUMMY_ENV).is_some() {
        thread::sleep(DUMMY_LIFETIME);
    }
}

/// A running dummy, killed when dropped if it is still running.
struct Dummy {
    child: Child,
    /// When its process existed: `spawn` had returned.
    launched: Instant,
    /// Its path, for messages.
    path: PathBuf,
}

impl Drop for Dummy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts the dummy program at `path`.
fn launch(path: &Path) -> Dummy {
    let child = Command::new(path)
        .args([
            "dummy_process_waits",
            "--exact",
            "--ignored",
            "--test-threads=1",
            "-q",
        ])
        .env(DUMMY_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|error| panic!("couldn't start the dummy {}: {error}", path.display()));
    Dummy {
        child,
        launched: Instant::now(),
        path: path.to_path_buf(),
    }
}

impl Dummy {
    /// How long after `from` the dummy was seen to exit, or `None` if it
    /// still runs `WAIT` after `from`.
    fn exit_after(&mut self, from: Instant) -> Option<Duration> {
        loop {
            if self
                .child
                .try_wait()
                .expect("couldn't check the dummy")
                .is_some()
            {
                return Some(from.elapsed());
            }
            if from.elapsed() > WAIT {
                return None;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Fails the test unless the dummy exits less than [`LIMIT`] after it
    /// was launched.
    fn assert_closed_in_time(&mut self, what: &str) {
        let launched = self.launched;
        self.assert_closed_in_time_from(launched, what);
    }

    /// Fails the test unless the dummy exits less than [`LIMIT`] after
    /// `from`.
    fn assert_closed_in_time_from(&mut self, from: Instant, what: &str) {
        match self.exit_after(from) {
            Some(after) => assert!(
                after < LIMIT,
                "{what}: {} was closed, but only after {after:?}, not in under {LIMIT:?}",
                self.path.display()
            ),
            None => panic!(
                "{what}: {} is still running {WAIT:?} later; it should have been closed",
                self.path.display()
            ),
        }
    }

    /// Fails the test if the dummy exits within [`OBSERVE`].
    fn assert_left_running(&mut self, what: &str) {
        let start = Instant::now();
        while start.elapsed() < OBSERVE {
            if let Some(status) = self.child.try_wait().expect("couldn't check the dummy") {
                panic!(
                    "{what}: {} was ended ({status}) but should have been left alone",
                    self.path.display()
                );
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

// ---------------------------------------------------------------------------
// Sandboxes and blocklists
// ---------------------------------------------------------------------------

/// One test's folders, under Cargo's temporary folder for integration
/// tests: `data` for the store and `bin` for the dummies.
struct Sandbox {
    root: PathBuf,
}

/// A fresh sandbox for `test_name`. Leftovers of an earlier run of the test
/// are removed when possible; a dummy that still runs from one keeps its
/// folder, so each run uses a folder named after its process id.
fn sandbox(test_name: &str) -> Sandbox {
    // Before any code under test can log (see `install_log_capture`).
    install_log_capture();
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_6")
        .join(test_name);
    let _ = fs::remove_dir_all(&test_root);
    let root = test_root.join(std::process::id().to_string());
    fs::create_dir_all(root.join("data")).expect("couldn't create the sandbox");
    fs::create_dir_all(root.join("bin")).expect("couldn't create the sandbox");
    Sandbox { root }
}

impl Sandbox {
    /// The data folder.
    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// A dummy program named `file_name` in the folder `bin\<folder>`: a
    /// hard link to this test binary, so it takes no time or space.
    fn dummy_in(&self, folder: &str, file_name: &str) -> PathBuf {
        let dir = self.root.join("bin").join(folder);
        fs::create_dir_all(&dir).expect("couldn't create a folder for a dummy");
        let path = dir.join(file_name);
        let exe = std::env::current_exe().expect("this test binary's path");
        fs::hard_link(&exe, &path).unwrap_or_else(|error| {
            panic!("couldn't create the dummy {}: {error}", path.display())
        });
        path
    }

    /// A dummy program named `file_name`.
    fn dummy(&self, file_name: &str) -> PathBuf {
        self.dummy_in("main", file_name)
    }
}

/// A unique file name for a dummy: `zq-t26-<what>-<process id>.exe`. No real
/// program has such a name.
fn dummy_name(what: &str) -> String {
    format!("zq-t26-{what}-{}.exe", std::process::id())
}

/// The file name of `path`, as text.
fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a file name in UTF-8")
        .to_owned()
}

/// `path` as a blocklist holds it: a drive path, without `\\?\`.
fn path_text(path: &Path) -> String {
    let text = path.to_str().expect("a path in UTF-8");
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

/// An app target matched by its executable's file name; its display name is
/// that file name too.
fn by_name(exe: &str) -> Target {
    Target::App {
        name: exe.to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some(exe.to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// An app target matched by its full path; its display name is the path's
/// file name.
fn by_path(path: &str) -> Target {
    let name = path.rsplit('\\').next().expect("a file name").to_owned();
    Target::App {
        name,
        ids: AppIdentifiers {
            windows_path: Some(path.to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// The blocklist `WORK` with `targets`.
fn work_list(targets: Vec<Target>, block_during_breaks: bool) -> Blocklist {
    named_list(WORK, "Work", targets, block_during_breaks)
}

/// A valid blocklist.
fn named_list(id: &str, name: &str, targets: Vec<Target>, block_during_breaks: bool) -> Blocklist {
    let blocklist = Blocklist {
        id: id.to_owned(),
        name: name.to_owned(),
        color: "#336699".to_owned(),
        targets,
        exceptions: Vec::new(),
        block_during_breaks,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

/// A valid preset.
fn preset(
    focus_min: u32,
    short_break_min: u32,
    long_break_min: u32,
    cycles: u32,
) -> PomodoroPreset {
    PomodoroPreset::new(focus_min, short_break_min, long_break_min, cycles)
        .expect("test setup: a valid preset")
}

/// The wall time every test clock starts at.
fn wall_start() -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(WALL_START_SECS))
        .expect("a valid wall time")
}

/// A page request.
fn page(offset: u32, limit: u32) -> PageRequest {
    PageRequest::new(offset, limit).expect("test setup: a valid page")
}

// ---------------------------------------------------------------------------
// The engine and the monitor
// ---------------------------------------------------------------------------

/// Only one test of this binary runs a monitor at a time.
fn one_monitor_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Records every event the engine publishes.
#[derive(Debug, Default)]
struct Recorder {
    events: Mutex<Vec<Event>>,
}

impl Recorder {
    /// Every event published so far, in order.
    fn all(&self) -> Vec<Event> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl EventSink for Recorder {
    fn publish(&self, event: Event) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

/// An engine on a fresh store, with its clock and its published events.
struct Harness {
    dir: PathBuf,
    clock: TestClock,
    events: Arc<Recorder>,
    engine: Arc<ServiceEngine>,
}

/// An engine on a fresh store in `sandbox` holding `blocklists`.
fn harness(sandbox: &Sandbox, blocklists: &[Blocklist]) -> Harness {
    let dir = sandbox.data();
    let mut store = Store::open(&dir).expect("test setup: the store opens");
    for blocklist in blocklists {
        store
            .put_blocklist(blocklist)
            .expect("test setup: stores a blocklist");
    }
    let clock = TestClock::new(wall_start());
    let events = Arc::new(Recorder::default());
    let sink: Arc<dyn EventSink> = events.clone();
    let engine = ServiceEngine::new(store, clock.shared(), sink).expect("the engine starts");
    Harness {
        dir,
        clock,
        events,
        engine: Arc::new(engine),
    }
}

/// The current process's own user and session.
fn own_owner() -> Owner {
    Owner::current_process().expect("the current process's owner can be read")
}

/// A running monitor, shut down when dropped.
struct Monitor(Option<ProcessMonitor>);

impl Monitor {
    /// Shuts the monitor down now.
    fn shutdown(mut self) {
        if let Some(monitor) = self.0.take() {
            monitor.shutdown();
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(monitor) = self.0.take() {
            monitor.shutdown();
        }
    }
}

impl Harness {
    /// Starts a monitor on this engine for `owner`.
    fn monitor_for(&self, owner: Owner) -> Monitor {
        Monitor(Some(
            ProcessMonitor::start(Arc::clone(&self.engine), owner).expect("the monitor starts"),
        ))
    }

    /// Starts a monitor on this engine for the current process's owner.
    fn monitor(&self) -> Monitor {
        self.monitor_for(own_owner())
    }

    /// Fails the test unless `request` is answered `Ok`.
    fn ok(&self, request: Request) {
        let what = format!("{request:?}");
        assert_eq!(
            self.engine.handle(request),
            Response::Ok,
            "{what} should succeed"
        );
    }

    /// Starts a session on `WORK`.
    fn start(&self, preset: PomodoroPreset, lock: LockKind) {
        self.ok(Request::StartSession {
            blocklist_id: WORK.to_owned(),
            preset,
            lock,
        });
    }

    /// Lets `secs` seconds pass on the test clock, then ticks the engine,
    /// as the running service does every second.
    fn advance_and_tick(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
        self.engine.tick();
    }

    /// Every stored block event, newest first, as `GetBlockEvents` reports
    /// them.
    fn block_events(&self) -> Vec<BlockEvent> {
        match self
            .engine
            .handle(Request::GetBlockEvents { page: page(0, 100) })
        {
            Response::BlockEvents { items, .. } => items,
            other => panic!("GetBlockEvents should answer BlockEvents, got {other:?}"),
        }
    }

    /// Waits until at least `count` block events are stored, and returns
    /// them; fails the test after `WAIT`.
    fn wait_for_block_events(&self, count: usize) -> Vec<BlockEvent> {
        let start = Instant::now();
        loop {
            let events = self.block_events();
            if events.len() >= count {
                return events;
            }
            assert!(
                start.elapsed() < WAIT,
                "expected {count} block events, found {events:?}"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// The `TargetBlocked` events published so far, in order.
    fn published_blocks(&self) -> Vec<BlockEvent> {
        self.events
            .all()
            .into_iter()
            .filter_map(|event| match event {
                Event::TargetBlocked { event } => Some(event),
                _ => None,
            })
            .collect()
    }
}

/// The block event of the app named `target`, blocked at the test clock's
/// start.
fn app_blocked(target: &str) -> BlockEvent {
    BlockEvent {
        at_unix_ms: WALL_START_SECS.checked_mul(1000).expect("in range"),
        kind: TargetKind::App,
        target: target.to_owned(),
    }
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Where captured log lines are written.
#[derive(Debug, Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
    /// The text written so far.
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

thread_local! {
    /// The buffer capturing this thread's records, if any.
    static CAPTURE: RefCell<Option<LogBuffer>> = const { RefCell::new(None) };
}

/// The buffer capturing every thread's records, if any. The monitor logs
/// from a thread of its own, which a thread-local buffer can't see; only
/// tests holding [`one_monitor_at_a_time`] use it, so no other test's
/// monitor runs meanwhile.
static CAPTURE_ALL: Mutex<Option<LogBuffer>> = Mutex::new(None);

/// Writes each record to the capture buffer of the thread that logged it,
/// and to the buffer capturing every thread, when those are set.
#[derive(Debug)]
struct Captures;

impl io::Write for Captures {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(mut buffer) = CAPTURE.with_borrow(Clone::clone) {
            io::Write::write(&mut buffer, bytes)?;
        }
        let all = CAPTURE_ALL
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(mut buffer) = all {
            io::Write::write(&mut buffer, bytes)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Installs, once per test binary, one global subscriber that formats every
/// record, at every level, into [`Captures`] (the pattern of T-2.5's tests,
/// PR #153).
///
/// `tracing` caches whether each callsite is enabled globally, for every
/// thread. With a subscriber per test (`with_default`), a callsite first hit
/// while another test's subscriber was being registered could cache
/// "disabled", and a later capture would miss its records. With one global
/// subscriber at `TRACE`, installed before any test runs code that logs,
/// every callsite is always enabled; where a record goes is decided when it
/// is written.
fn install_log_capture() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| Captures)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber is set in this test binary");
    });
}

/// Runs `action` with every `tracing` record of every thread, at every
/// level, written to a buffer, and returns its result and the text logged.
/// Call it only while holding [`one_monitor_at_a_time`].
fn capture_all_logs<T>(action: impl FnOnce() -> T) -> (T, String) {
    install_log_capture();
    let buffer = LogBuffer::default();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = Some(buffer.clone());
    let result = action();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = None;
    (result, buffer.text())
}

// ---------------------------------------------------------------------------
// Harness checks
// ---------------------------------------------------------------------------

/// A dummy that exits proves something ended it only if dummies don't exit
/// on their own.
#[test]
fn the_test_dummy_keeps_running_until_it_is_ended() {
    let s = sandbox("the_test_dummy_keeps_running_until_it_is_ended");
    let path = s.dummy(&dummy_name("self-check"));
    let mut dummy = launch(&path);
    dummy.assert_left_running("a dummy with no monitor");
    dummy.child.kill().expect("the test ends its own dummy");
    assert!(
        dummy.exit_after(Instant::now()).is_some(),
        "the dummy should exit once killed"
    );
}

/// The log test proves something only if the capture sees what another
/// thread, such as the monitor's, logs.
#[test]
fn log_capture_sees_records_of_other_threads() {
    let _one = one_monitor_at_a_time();
    install_log_capture();
    let ((), logs) = capture_all_logs(|| {
        thread::spawn(|| tracing::debug!("zq-capture-check-t26"))
            .join()
            .expect("the logging thread ends");
    });
    assert!(logs.contains("zq-capture-check-t26"), "{logs}");
}

// ---------------------------------------------------------------------------
// PM1 and PM2 — focus blocks in under a second; nothing else is touched
// ---------------------------------------------------------------------------

#[test]
fn during_focus_only_the_blocked_app_is_closed_in_under_a_second() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("during_focus_only_the_blocked_app_is_closed_in_under_a_second");
    let blocked = s.dummy(&dummy_name("focus-blocked"));
    let allowed = s.dummy(&dummy_name("focus-allowed"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&blocked))], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);

    let mut allowed = launch(&allowed);
    let mut blocked = launch(&blocked);
    blocked.assert_closed_in_time("a blocked app started during focus");
    allowed.assert_left_running("an app that isn't on the blocklist");
}

#[test]
fn a_name_target_matches_whatever_the_letter_case() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_name_target_matches_whatever_the_letter_case");
    let path = s.dummy(&dummy_name("letter-case"));
    let target = file_name(&path).to_uppercase();
    let h = harness(&s, &[work_list(vec![by_name(&target)], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);

    launch(&path).assert_closed_in_time("a name target in other letter case");
}

#[test]
fn a_path_target_closes_the_program_at_that_path_only() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_path_target_closes_the_program_at_that_path_only");
    let name = dummy_name("by-path");
    let blocked = s.dummy_in("blocked-folder", &name);
    let elsewhere = s.dummy_in("other-folder", &name);
    let h = harness(&s, &[work_list(vec![by_path(&path_text(&blocked))], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);

    let mut elsewhere = launch(&elsewhere);
    launch(&blocked).assert_closed_in_time("the program at a blocked path");
    elsewhere.assert_left_running("the same file name in another folder");
}

#[test]
fn nothing_is_ended_while_idle_and_a_running_app_closes_once_focus_starts() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("nothing_is_ended_while_idle_and_a_running_app_closes_once_focus_starts");
    let path = s.dummy(&dummy_name("idle-then-focus"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let _monitor = h.monitor();

    let mut dummy = launch(&path);
    dummy.assert_left_running("a blocklisted app with no session");

    h.start(preset(25, 5, 15, 4), LockKind::None);
    let started = Instant::now();
    dummy.assert_closed_in_time_from(started, "an app already running when focus starts");
}

#[test]
fn breaks_dont_block_unless_the_blocklist_says_so_and_the_next_focus_does() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("breaks_dont_block_unless_the_blocklist_says_so_and_the_next_focus_does");
    let path = s.dummy(&dummy_name("break"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let _monitor = h.monitor();
    h.start(preset(1, 1, 1, 2), LockKind::None);

    // Into the first short break by a second.
    h.advance_and_tick(61);
    let mut dummy = launch(&path);
    dummy.assert_left_running("a blocklisted app during a break of a list that doesn't block then");

    // The second focus starts.
    h.advance_and_tick(60);
    let focus = Instant::now();
    dummy.assert_closed_in_time_from(focus, "a running app when the next focus starts");
}

#[test]
fn a_blocklist_that_blocks_during_breaks_closes_apps_in_a_break() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_blocklist_that_blocks_during_breaks_closes_apps_in_a_break");
    let path = s.dummy(&dummy_name("break-blocks"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], true)]);
    let _monitor = h.monitor();
    h.start(preset(1, 1, 1, 2), LockKind::None);

    h.advance_and_tick(61);
    launch(&path).assert_closed_in_time("a blocked app during a break of a list that blocks then");
}

#[test]
fn a_stopped_session_no_longer_blocks() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_stopped_session_no_longer_blocks");
    let path = s.dummy(&dummy_name("stopped"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);
    launch(&path).assert_closed_in_time("a blocked app during focus");

    h.ok(Request::StopSession { text: None });
    launch(&path).assert_left_running("a blocklisted app after the session was stopped");
}

#[test]
fn a_strict_session_that_ran_out_no_longer_blocks() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_strict_session_that_ran_out_no_longer_blocks");
    let path = s.dummy(&dummy_name("ran-out"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let _monitor = h.monitor();
    h.start(preset(1, 1, 1, 1), LockKind::UntilTimerEnds);
    launch(&path).assert_closed_in_time("a blocked app during a strict focus");

    // One focus and the long break: the session ends.
    h.advance_and_tick(121);
    launch(&path).assert_left_running("a blocklisted app after the session ran out");
}

#[test]
fn nothing_is_ended_after_shutdown() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("nothing_is_ended_after_shutdown");
    let path = s.dummy(&dummy_name("after-shutdown"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);
    launch(&path).assert_closed_in_time("a blocked app while the monitor runs");

    monitor.shutdown();
    launch(&path).assert_left_running("a blocked app after the monitor was shut down");
}

// ---------------------------------------------------------------------------
// PM3 — a paused RandomText session keeps blocking
// ---------------------------------------------------------------------------

#[test]
fn a_paused_random_text_session_keeps_blocking() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_paused_random_text_session_keeps_blocking");
    let path = s.dummy(&dummy_name("paused"));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::RandomText { len: 16 });
    h.ok(Request::PauseSession);

    launch(&path).assert_closed_in_time("a blocked app while a RandomText session is paused");
}

// ---------------------------------------------------------------------------
// PM4 — each block is recorded and published, never logged with user data
// ---------------------------------------------------------------------------

#[test]
fn each_block_is_recorded_once_and_published_with_the_apps_name() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("each_block_is_recorded_once_and_published_with_the_apps_name");
    let path = s.dummy(&dummy_name("recorded"));
    let name = file_name(&path);
    let h = harness(&s, &[work_list(vec![by_name(&name)], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);
    assert_eq!(h.block_events(), Vec::new(), "no block before any launch");

    launch(&path).assert_closed_in_time("the first launch");
    launch(&path).assert_closed_in_time("the second launch");

    let expected = vec![app_blocked(&name), app_blocked(&name)];
    assert_eq!(
        h.wait_for_block_events(2),
        expected,
        "each block is recorded with the app's name and the engine clock's time"
    );
    let start = Instant::now();
    while h.published_blocks().len() < 2 && start.elapsed() < WAIT {
        thread::sleep(Duration::from_millis(50));
    }
    // Late duplicates would show up by now.
    thread::sleep(Duration::from_secs(1));
    assert_eq!(h.block_events(), expected, "each block is recorded once");
    assert_eq!(
        h.published_blocks(),
        expected,
        "each block is published once as TargetBlocked"
    );
}

#[test]
fn blocking_logs_neither_the_apps_name_nor_its_path_nor_the_blocklist() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("blocking_logs_neither_the_apps_name_nor_its_path_nor_the_blocklist");
    let path = s.dummy_in("zq-secret-folder-7731", "zq-secret-app-7731.exe");
    let list_name = "Zq Secret Blocklist 7731";
    let h = harness(
        &s,
        &[named_list(
            WORK,
            list_name,
            vec![by_name("zq-secret-app-7731.exe")],
            false,
        )],
    );

    let ((), logs) = capture_all_logs(|| {
        let monitor = h.monitor();
        h.start(preset(25, 5, 15, 4), LockKind::None);
        launch(&path).assert_closed_in_time("a blocked app");
        let _ = h.wait_for_block_events(1);
        h.ok(Request::StopSession { text: None });
        monitor.shutdown();
    });
    let lower = logs.to_lowercase();
    for secret in [
        "zq-secret-app-7731",
        "zq-secret-folder-7731",
        "zq secret blocklist 7731",
    ] {
        assert!(
            !lower.contains(secret),
            "the logs hold `{secret}`, user data:\n{logs}"
        );
    }
}

// ---------------------------------------------------------------------------
// PM5 — enforcement never waits on the engine's lock or SQLite (ADR-0017)
// ---------------------------------------------------------------------------

/// Holds a read transaction on the database in `dir` until dropped, from a
/// connection that can only read it, as any user who can read `keitora.db`
/// can. In SQLite's rollback-journal mode, a write of another connection
/// can't commit while it is held, and waits for the busy timeout.
struct ReadLock(Connection);

impl ReadLock {
    fn hold(dir: &Path) -> Self {
        let connection =
            Connection::open_with_flags(dir.join(DB_FILE_NAME), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .expect("opens the database to read it");
        connection
            .execute_batch("BEGIN")
            .expect("starts a read transaction");
        let _: i64 = connection
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
            .expect("reads, which takes SQLite's shared lock until the transaction ends");
        Self(connection)
    }
}

impl Drop for ReadLock {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("ROLLBACK");
    }
}

#[test]
fn enforcement_doesnt_wait_for_a_store_a_reader_holds() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("enforcement_doesnt_wait_for_a_store_a_reader_holds");
    let first = s.dummy(&dummy_name("stall-first"));
    let second = s.dummy(&dummy_name("stall-second"));
    let first_name = file_name(&first);
    let second_name = file_name(&second);
    let h = harness(
        &s,
        &[work_list(
            vec![by_name(&first_name), by_name(&second_name)],
            false,
        )],
    );
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);

    let reader = ReadLock::hold(&h.dir);
    // Settings may change during a strict session. Each write waits for the
    // reader, up to SQLite's busy timeout (5 s when T-2.5 measured it),
    // while it holds the engine's lock; writing again and again keeps the
    // lock busy even if that timeout gets shorter.
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let engine = Arc::clone(&h.engine);
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            let mut writes: u32 = 0;
            while !stop.load(Ordering::SeqCst) {
                let _ = engine.handle(Request::UpdateSettings {
                    settings: Settings {
                        default_preset: preset(30, 5, 15, 4),
                        block_system_tools: false,
                    },
                });
                writes = writes.saturating_add(1);
            }
            writes
        })
    };
    // Lets the first write reach SQLite and start waiting.
    thread::sleep(Duration::from_millis(500));

    launch(&first).assert_closed_in_time("a blocked app while the engine waits for the store");
    launch(&second).assert_closed_in_time(
        "a second blocked app while the engine waits for the store, after the first was ended",
    );

    drop(reader);
    stop.store(true, Ordering::SeqCst);
    let writes = writer.join().expect("the settings writer ends");
    assert!(writes >= 1, "test setup: the engine wrote to the store");
    let mut recorded: Vec<String> = h
        .wait_for_block_events(2)
        .into_iter()
        .map(|event| event.target)
        .collect();
    recorded.sort();
    let mut expected = vec![first_name, second_name];
    expected.sort();
    assert_eq!(
        recorded, expected,
        "the blocks are recorded once the store is free"
    );
}

// ---------------------------------------------------------------------------
// PM6 — 8.3 short names (security, review M-1)
// ---------------------------------------------------------------------------

/// A copy of this test binary under a long file name in a fresh folder of
/// the system's temporary folder, on a local drive, which has 8.3 short
/// names; removed when dropped.
struct LongNamedDummy {
    dir: PathBuf,
    /// The long form of its full path, as `GetLongPathNameW` gives it.
    long: String,
    /// Its full path in 8.3 short form, folders and file name alike.
    short: String,
}

impl Drop for LongNamedDummy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A copy of this test binary named `file_name` (which must not fit 8.3),
/// with the long and short forms of its path.
fn long_named_dummy(test_name: &str, file_name: &str) -> LongNamedDummy {
    let dir = std::env::temp_dir().join(format!(
        "keitora-acceptance-t2-6-{test_name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("couldn't create a folder in the temporary folder");
    let path = dir.join(file_name);
    let exe = std::env::current_exe().expect("this test binary's path");
    fs::copy(&exe, &path).expect("couldn't copy the dummy");

    let canonical = fs::canonicalize(&path).expect("the copy's long path");
    let long = path_text(&canonical);
    // `%~sI` is the 8.3 form of the path, in every component that has one.
    let output = Command::new("cmd.exe")
        .raw_arg(format!("/d /c for %I in (\"{long}\") do @echo %~sI"))
        .output()
        .expect("cmd.exe runs");
    let short = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let short_name = short.rsplit('\\').next().unwrap_or_default();
    assert!(
        short_name.contains('~') && Path::new(&short).is_file(),
        "test environment: 8.3 short names must be enabled on the drive of the temporary \
         folder ({}); `cmd /c for %I in (…) do @echo %~sI` gave `{short}`",
        dir.display()
    );
    assert!(
        !long.contains('~'),
        "the long form has no short name: {long}"
    );
    LongNamedDummy { dir, long, short }
}

#[test]
fn a_name_target_catches_a_program_launched_through_its_short_name() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_name_target_catches_a_program_launched_through_its_short_name");
    let long_name = dummy_name("short-name-target-long-file-name");
    let dummy = long_named_dummy("name", &long_name);
    let h = harness(&s, &[work_list(vec![by_name(&long_name)], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);

    launch(Path::new(&dummy.short)).assert_closed_in_time(&format!(
        "a program named {long_name} launched as {}",
        dummy.short
    ));
}

#[test]
fn a_path_target_catches_a_program_launched_through_short_names() {
    let _one = one_monitor_at_a_time();
    let s = sandbox("a_path_target_catches_a_program_launched_through_short_names");
    let dummy = long_named_dummy("path", &dummy_name("short-path-target-long-file-name"));
    let h = harness(&s, &[work_list(vec![by_path(&dummy.long)], false)]);
    let _monitor = h.monitor();
    h.start(preset(25, 5, 15, 4), LockKind::None);

    launch(Path::new(&dummy.short)).assert_closed_in_time(&format!(
        "the program at {} launched as {}",
        dummy.long, dummy.short
    ));
}

// ---------------------------------------------------------------------------
// PM7 — only the owner's processes, in the owner's session (#10)
// ---------------------------------------------------------------------------

#[test]
fn the_current_process_owner_is_its_own_user() {
    let sid = keitora_sys::security::current_process_sid().expect("the test's own SID");
    match own_owner() {
        Owner::User { sid: owner_sid, .. } => assert_eq!(owner_sid, sid),
        other => panic!("Owner::current_process() should be Owner::User, got {other:?}"),
    }
}

/// Starts a session blocking `path`, with a monitor for `wrong`, and checks
/// that the dummy is left alone; then checks, with a monitor for the right
/// owner, that the same dummy is ended, so that the first monitor did see
/// it.
fn assert_only_the_owners_processes_are_ended(test_name: &str, wrong: Owner) {
    let s = sandbox(test_name);
    let path = s.dummy(&dummy_name(test_name));
    let h = harness(&s, &[work_list(vec![by_name(&file_name(&path))], false)]);
    h.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);

    let wrong_monitor = h.monitor_for(wrong.clone());
    let mut dummy = launch(&path);
    dummy.assert_left_running(&format!("a process that isn't {wrong:?}'s"));
    wrong_monitor.shutdown();

    let right = h.monitor();
    let started = Instant::now();
    dummy.assert_closed_in_time_from(started, "the same process, for its own owner");
    right.shutdown();
}

#[test]
fn a_process_of_another_user_is_never_ended() {
    let _one = one_monitor_at_a_time();
    let Owner::User { session_id, .. } = own_owner() else {
        panic!("Owner::current_process() should be Owner::User");
    };
    // `SYSTEM`'s SID: the test's dummy belongs to another user.
    assert_only_the_owners_processes_are_ended(
        "another-user",
        Owner::User {
            sid: "S-1-5-18".to_owned(),
            session_id,
        },
    );
}

#[test]
fn a_process_in_another_session_is_never_ended() {
    let _one = one_monitor_at_a_time();
    let Owner::User { sid, session_id } = own_owner() else {
        panic!("Owner::current_process() should be Owner::User");
    };
    let other_session = session_id.checked_add(1).expect("a session id");
    assert_only_the_owners_processes_are_ended(
        "another-session",
        Owner::User {
            sid,
            session_id: other_session,
        },
    );
}

// ---------------------------------------------------------------------------
// PM8 — the running service runs the monitor
// ---------------------------------------------------------------------------

/// Kills a child process if the test ends before it exits.
#[cfg(debug_assertions)]
struct ChildGuard(Child);

#[cfg(debug_assertions)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs `future` on a fresh runtime, failing the test if it takes too long.
#[cfg(debug_assertions)]
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(90), future)
            .await
            .expect("the test took longer than 90 s")
    })
}

/// A minimal client of the service's protocol.
#[cfg(debug_assertions)]
struct Client {
    pipe: tokio::net::windows::named_pipe::NamedPipeClient,
    reader: keitora_ipc::FrameReader,
    next_id: u32,
}

#[cfg(debug_assertions)]
impl Client {
    /// Connects to `name`, waiting while the pipe doesn't exist yet or is
    /// busy.
    async fn connect(name: &str) -> Self {
        use keitora_sys::named_pipe::{CLIENT_ACCESS, open_client};
        let start = Instant::now();
        loop {
            match open_client(name, CLIENT_ACCESS) {
                Ok(pipe) => {
                    return Self {
                        pipe,
                        reader: keitora_ipc::FrameReader::new(),
                        next_id: 0,
                    };
                }
                // ERROR_FILE_NOT_FOUND (not created yet), ERROR_PIPE_BUSY.
                Err(error)
                    if matches!(error.raw_os_error(), Some(2 | 231)) && start.elapsed() < WAIT =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => panic!("couldn't connect to {name}: {error}"),
            }
        }
    }

    /// Sends `request` and waits for its response.
    async fn call(&mut self, request: Request) -> Response {
        use keitora_ipc::{Envelope, Message, MessageId, decode, encode};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        self.next_id = self.next_id.checked_add(1).expect("an id");
        let id = format!("t-{}", self.next_id);
        let envelope = Envelope::new(
            MessageId::new(&id).expect("a valid id"),
            Message::Request(request),
        );
        self.pipe
            .write_all(&encode(&envelope).expect("encodes"))
            .await
            .expect("writes to the pipe");
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = tokio::time::timeout(WAIT, self.pipe.read(&mut buffer))
                .await
                .expect("the service answers in time")
                .expect("reads from the pipe");
            assert!(count > 0, "the service closed the connection");
            for frame in self.reader.push(buffer.get(..count).expect("in range")) {
                let frame = frame.expect("a frame within the limit");
                let envelope = decode(&frame).expect("a valid message");
                if envelope.id().as_str() == id
                    && let Message::Response(response) = envelope.message()
                {
                    return response.clone();
                }
            }
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_console_service_closes_a_blocked_app_during_a_session() {
    use keitora_ipc::ValidatedBlocklist;
    use keitora_service::pipe::PIPE_NAME;

    let _one = one_monitor_at_a_time();
    let s = sandbox("the_console_service_closes_a_blocked_app_during_a_session");
    let path = s.dummy(&dummy_name("console-service"));
    let name = file_name(&path);
    let program_data = s.root.join("ProgramData");
    fs::create_dir_all(&program_data).expect("creates a fake ProgramData");
    let stderr = fs::File::create(s.root.join("stderr.txt")).expect("creates a stderr file");

    let child = Command::new(env!("CARGO_BIN_EXE_keitora-service"))
        .arg("--console")
        .arg("--data-dir")
        .arg(s.data())
        .env("ProgramData", &program_data)
        .env("ALLUSERSPROFILE", &program_data)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("the service starts");
    let mut service = ChildGuard(child);

    block_on(async {
        let mut client = Client::connect(PIPE_NAME).await;
        let blocklist = work_list(vec![by_name(&name)], false);
        assert_eq!(
            client
                .call(Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(blocklist).expect("a valid blocklist"),
                })
                .await,
            Response::Ok
        );

        let mut before = launch(&path);
        before.assert_left_running("a blocklisted app before any session");

        assert_eq!(
            client
                .call(Request::StartSession {
                    blocklist_id: WORK.to_owned(),
                    preset: preset(25, 5, 15, 4),
                    lock: LockKind::None,
                })
                .await,
            Response::Ok
        );
        let started = Instant::now();
        before.assert_closed_in_time_from(started, "an app running when the session started");
        launch(&path).assert_closed_in_time("a blocked app started during the session");

        let start = Instant::now();
        let recorded = loop {
            let items = match client
                .call(Request::GetBlockEvents { page: page(0, 100) })
                .await
            {
                Response::BlockEvents { items, .. } => items,
                other => panic!("GetBlockEvents answered {other:?}"),
            };
            if items.len() >= 2 || start.elapsed() > WAIT {
                break items;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert_eq!(recorded.len(), 2, "{recorded:?}");
        for event in &recorded {
            assert_eq!(event.kind, TargetKind::App, "{event:?}");
            assert_eq!(event.target, name, "{event:?}");
        }

        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            Response::Ok
        );
        launch(&path).assert_left_running("a blocklisted app after the session was stopped");
    });

    // Closing standard input stops console mode cleanly (T-2.1).
    drop(service.0.stdin.take());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = service.0.try_wait().expect("checks the service") {
            break status;
        }
        assert!(
            start.elapsed() < WAIT,
            "the service didn't stop after its standard input closed"
        );
        thread::sleep(Duration::from_millis(100));
    };
    let errors = fs::read_to_string(s.root.join("stderr.txt")).unwrap_or_default();
    assert!(status.success(), "the service failed: {status}\n{errors}");
}
