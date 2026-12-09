// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.7, the running service: after a restart the
//! process monitor enforces the restored session for its starter, and the
//! service never runs as "no session" when its store can't be opened or its
//! snapshot can't be read.
//!
//! How the engine restores a snapshot is tested in `acceptance_t2_7.rs`,
//! which also lists the decisions taken for this task.
//!
//! # The API these tests expect
//!
//! No new public item. In the test process: `ServiceEngine::new` (which
//! restores), `ServiceEngine::checkpoint`, `RequestHandler::handle` and
//! `handle_from`, `ProcessMonitor::start` with `Owner::current_process()`
//! (T-2.6), `PipeServer::start` and `PIPE_NAME` (T-2.4). The running service
//! is the `keitora-service --console --data-dir <DIR>` binary (T-2.1), which
//! serves `PIPE_NAME`; those tests are compiled only with debug assertions,
//! like every `--console` test.
//!
//! # Decisions taken for this task (standing authorization)
//!
//! - **Restore before serving.** The first answer a client gets that isn't
//!   `internal` already reports the restored session; a client never sees
//!   the engine idle before it.
//! - **A store that can't be opened** (any `StoreError` from `Store::open`):
//!   the service doesn't create an engine, idle or not. It claims the pipe's
//!   name anyway, with a handler that answers every request with the
//!   `internal` error, so that no other process can serve it (security
//!   review M4), and tries to open the store again with a growing delay
//!   (backoff) that never exceeds 30 seconds. Once the store opens, the
//!   service restores the snapshot and serves the engine on the pipe, never
//!   leaving the name free in between, and the process monitor enforces the
//!   restored session.
//! - **A snapshot that can't be read** (any `StoreError` from loading it) is
//!   the same: no engine, the pipe answers `internal` to every request, and
//!   nothing overwrites the stored value. Retrying is the developer's
//!   choice; a damaged value keeps failing until a person repairs it.
//! - **Enforcement after a restart** follows T-2.6: only the processes of
//!   the user who started the session, whose SID is restored with it; a
//!   restored session never ends another user's processes, nor falls back
//!   to the service's own user.
//!
//! # How failures are simulated
//!
//! - **A store that can't be opened:** the test holds an exclusive SQLite
//!   lock on `keitora.db` (`BEGIN EXCLUSIVE`), so every read of another
//!   connection, and so `Store::open`, fails with `SQLITE_BUSY` after its
//!   busy timeout. Releasing the lock lets the next attempt succeed.
//! - **A snapshot that can't be read:** as in T-2.2, a field of the stored
//!   JSON is renamed with SQL `replace`, so the snapshot no longer decodes.
//!
//! # Criteria covered
//!
//! - **SV1** (RS3 of `acceptance_t2_7.rs`, with the real monitor) — after a
//!   restart, the process monitor ends the restored session's blocked apps,
//!   for its starter only:
//!   `a_monitor_on_a_restored_engine_closes_the_restored_sessions_blocked_apps`,
//!   `a_restored_session_never_ends_the_processes_of_anyone_but_its_starter`.
//! - **SV2** — the running service restores a strict session before it
//!   serves it, and enforces it:
//!   `the_console_service_restores_a_strict_session_before_serving_it_and_enforces_it`.
//! - **SV3** — a store that can't be opened fails closed: the pipe is
//!   claimed and answers `internal`, the store is retried, and the stored
//!   strict session is then restored and enforced:
//!   `while_its_store_cant_be_opened_the_console_service_holds_the_pipe_and_then_restores`.
//! - **SV4** — a snapshot that can't be read fails closed and is never
//!   overwritten:
//!   `a_snapshot_that_cant_be_read_keeps_the_console_service_closed_and_unwritten`.
//! - Harness check, no criterion: `the_test_dummy_keeps_running_until_it_is_ended`
//!   shows that a dummy exits only when something ends it.
//!
//! # How the tests stay safe
//!
//! As in T-2.6: every program these tests block is a dummy they start
//! themselves, a hard link to this test binary under a unique name in the
//! test's own folder, run as the ignored test `dummy_process_waits`, which
//! sleeps for 30 s. No real program is ever put on a blocklist. One lock
//! keeps a single monitor or console service running at a time in this
//! binary, so the 1 s timings stay honest and the pipe's name has one
//! server.
//!
//! # Verified by review, not here
//!
//! - The delay between attempts to open the store grows and is capped at
//!   30 s, and each failure is logged without SQLite's text (T-2.5's
//!   `describe`), at `WARN` or `ERROR` when failures start, not on every
//!   retry.
//! - The service never runs two engines, and the process monitor starts on
//!   the engine once it exists.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{Event, Phase, Request, Response};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::monitor::{Owner, ProcessMonitor};
use keitora_service::pipe::{ClientIdentity, RequestHandler as _};
#[cfg(debug_assertions)]
use keitora_service::store::DB_FILE_NAME;
use keitora_service::store::Store;
#[cfg(debug_assertions)]
use rusqlite::{Connection, OpenFlags};

use self::fake::TestClock;

/// The id of the blocklist the tests start sessions with.
const WORK: &str = "work";

/// The roadmap's limit (T-2.6): a blocked app closes in under this.
const LIMIT: Duration = Duration::from_secs(1);

/// How long a program must keep running to count as left alone: four
/// polls of the MVP's 500 ms.
const OBSERVE: Duration = Duration::from_secs(2);

/// How long a test waits for something that should happen before failing.
const WAIT: Duration = Duration::from_secs(20);

/// The environment variable that makes `dummy_process_waits` sleep.
const DUMMY_ENV: &str = "KEITORA_T2_7_DUMMY";

/// How long a dummy runs unless something ends it.
const DUMMY_LIFETIME: Duration = Duration::from_secs(30);

/// One minute, in seconds.
const MIN: u64 = 60;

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
// Sandboxes, blocklists and the engine
// ---------------------------------------------------------------------------

/// One test's folders, under Cargo's temporary folder for integration
/// tests: `data` for the store and `bin` for the dummies.
struct Sandbox {
    root: PathBuf,
}

/// A fresh sandbox for `test_name`. A dummy that still runs from an earlier
/// run keeps its folder, so each run uses a folder named after its process
/// id.
fn sandbox(test_name: &str) -> Sandbox {
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_7_service")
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

    /// A dummy program named `file_name`: a hard link to this test binary.
    fn dummy(&self, file_name: &str) -> PathBuf {
        let path = self.root.join("bin").join(file_name);
        let exe = std::env::current_exe().expect("this test binary's path");
        fs::hard_link(&exe, &path).unwrap_or_else(|error| {
            panic!("couldn't create the dummy {}: {error}", path.display())
        });
        path
    }
}

/// A unique file name for a dummy: `zq-t27-<what>-<process id>.exe`. No real
/// program has such a name.
fn dummy_name(what: &str) -> String {
    format!("zq-t27-{what}-{}.exe", std::process::id())
}

/// The file name of `path`, as text.
fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a file name in UTF-8")
        .to_owned()
}

/// The blocklist `WORK`, blocking the app whose executable is named `exe`.
fn work_list(exe: &str) -> Blocklist {
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::App {
            name: exe.to_owned(),
            ids: AppIdentifiers {
                windows_exe: Some(exe.to_owned()),
                ..AppIdentifiers::default()
            },
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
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

/// The wall time the first run's clock starts at (2027-01-15T08:00:00Z).
fn wall_start() -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(1_800_000_000))
        .expect("a valid wall time")
}

/// Only one test of this binary runs a monitor or a console service at a
/// time.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Publishes events nowhere.
#[derive(Debug)]
struct NoEvents;

impl EventSink for NoEvents {
    fn publish(&self, _event: Event) {}
}

/// An engine on the store in `dir`, on `clock`.
fn engine_on(dir: &Path, clock: &TestClock) -> ServiceEngine {
    let store = Store::open(dir).expect("the store opens");
    ServiceEngine::new(store, clock.shared(), Arc::new(NoEvents)).expect("the engine starts")
}

/// Stores `blocklist` in `dir`, then runs a strict session on it started by
/// `client` (or by this process, with `None`) for `ran` minutes of its
/// `focus_min`-minute focus, and stops the engine as the service does.
fn store_a_strict_session(
    dir: &Path,
    blocklist: &Blocklist,
    client: Option<&ClientIdentity>,
    focus_min: u32,
    ran: u64,
) {
    let mut store = Store::open(dir).expect("test setup: the store opens");
    store
        .put_blocklist(blocklist)
        .expect("test setup: stores a blocklist");
    drop(store);

    let clock = TestClock::new(wall_start());
    let engine = engine_on(dir, &clock);
    let start = Request::StartSession {
        blocklist_id: WORK.to_owned(),
        preset: preset(focus_min, 5, 5, 1),
        lock: LockKind::UntilTimerEnds,
    };
    let answer = match client {
        Some(client) => engine.handle_from(Some(client), start),
        None => engine.handle(start),
    };
    assert_eq!(
        answer,
        Response::Ok,
        "test setup: the strict session starts"
    );
    clock.advance(Duration::from_secs(ran.checked_mul(MIN).expect("in range")));
    engine.tick();
    engine.checkpoint();
}

/// A clock for a later run, five hours after the first by the wall clock.
fn later_clock() -> TestClock {
    let clock = TestClock::new(
        wall_start()
            .checked_add(Duration::from_secs(5 * 60 * MIN))
            .expect("a valid wall time"),
    );
    clock.advance(Duration::from_secs(2 * 60 * MIN));
    clock
}

/// A running monitor, shut down when dropped.
struct Monitor(Option<ProcessMonitor>);

impl Drop for Monitor {
    fn drop(&mut self) {
        if let Some(monitor) = self.0.take() {
            monitor.shutdown();
        }
    }
}

/// Starts a monitor on `engine` for the current process's own user and
/// session, as `--console` does.
fn monitor_on(engine: &Arc<ServiceEngine>) -> Monitor {
    let owner = Owner::current_process().expect("the current process's owner can be read");
    Monitor(Some(
        ProcessMonitor::start(Arc::clone(engine), owner).expect("the monitor starts"),
    ))
}

// ---------------------------------------------------------------------------
// SV1 — the monitor enforces the restored session, for its starter only
// ---------------------------------------------------------------------------

#[test]
fn a_monitor_on_a_restored_engine_closes_the_restored_sessions_blocked_apps() {
    let _one = one_at_a_time();
    let s = sandbox("a_monitor_on_a_restored_engine_closes_the_restored_sessions_blocked_apps");
    let path = s.dummy(&dummy_name("restored"));
    // Started by this process, whose user the monitor enforces.
    store_a_strict_session(&s.data(), &work_list(&file_name(&path)), None, 25, 5);

    // A blocked program already runs when the service comes back.
    let mut running_before = launch(&path);
    let engine = Arc::new(engine_on(&s.data(), &later_clock()));
    match engine.handle(Request::GetState) {
        Response::State { state } => assert_eq!(state.phase, Phase::Focus, "{state:?}"),
        other => panic!("GetState answered {other:?}"),
    }
    let started = Instant::now();
    let _monitor = monitor_on(&engine);
    running_before.assert_closed_in_time_from(
        started,
        "a blocked app running when the restored session's monitor started",
    );
    launch(&path).assert_closed_in_time("a blocked app started during the restored session");
}

#[test]
fn a_restored_session_never_ends_the_processes_of_anyone_but_its_starter() {
    let _one = one_at_a_time();
    let s = sandbox("a_restored_session_never_ends_the_processes_of_anyone_but_its_starter");
    let path = s.dummy(&dummy_name("other-starter"));
    let own = ClientIdentity::of_current_process().expect("reads this process's identity");
    // Another user (a made-up SID) started the session, in this Windows
    // session.
    let someone_else = ClientIdentity {
        sid: "S-1-5-21-7001-7002-7003-4242".to_owned(),
        session_id: own.session_id,
    };
    assert_ne!(someone_else.sid, own.sid, "test setup");
    store_a_strict_session(
        &s.data(),
        &work_list(&file_name(&path)),
        Some(&someone_else),
        25,
        5,
    );

    let engine = Arc::new(engine_on(&s.data(), &later_clock()));
    match engine.handle(Request::GetState) {
        Response::State { state } => assert_eq!(
            state.phase,
            Phase::Focus,
            "the stored session is restored first: {state:?}"
        ),
        other => panic!("GetState answered {other:?}"),
    }
    let _monitor = monitor_on(&engine);
    launch(&path).assert_left_running(
        "a restored session started by another user must not end this user's programs: its \
         starter is restored, never replaced by the service's own user",
    );
}

// ---------------------------------------------------------------------------
// The running service
// ---------------------------------------------------------------------------

/// A child process, killed when dropped if it is still running.
#[cfg(debug_assertions)]
struct ChildGuard(Child);

#[cfg(debug_assertions)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `keitora-service --console` on the data folder of `s`, with a fake
/// `ProgramData` and its standard error in a file of the sandbox.
#[cfg(debug_assertions)]
fn start_console(s: &Sandbox) -> ChildGuard {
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
    ChildGuard(child)
}

/// Closes the service's standard input, which stops console mode cleanly
/// (T-2.1), and fails the test unless it exits with success in time.
#[cfg(debug_assertions)]
fn stop_console(s: &Sandbox, mut service: ChildGuard) {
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

/// Runs `future` on a fresh runtime, failing the test if it takes too long.
#[cfg(debug_assertions)]
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(180), future)
            .await
            .expect("the test took longer than 180 s")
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
    /// Connects to `name`, waiting up to `WAIT` while the pipe doesn't exist
    /// or is busy.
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
                // ERROR_FILE_NOT_FOUND (no server), ERROR_PIPE_BUSY.
                Err(error)
                    if matches!(error.raw_os_error(), Some(2 | 231)) && start.elapsed() < WAIT =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => panic!(
                    "couldn't connect to {name} within {WAIT:?}: {error}; the service must \
                     serve its pipe, even while its engine is down"
                ),
            }
        }
    }

    /// Sends `request` and waits for its response; `None` if the connection
    /// closed or failed first.
    async fn try_call(&mut self, request: Request) -> Option<Response> {
        use keitora_ipc::{Envelope, Message, MessageId, decode, encode};
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        self.next_id = self.next_id.checked_add(1).expect("an id");
        let id = format!("t-{}", self.next_id);
        let envelope = Envelope::new(
            MessageId::new(&id).expect("a valid id"),
            Message::Request(request),
        );
        if self
            .pipe
            .write_all(&encode(&envelope).expect("encodes"))
            .await
            .is_err()
        {
            return None;
        }
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = match tokio::time::timeout(WAIT, self.pipe.read(&mut buffer))
                .await
                .expect("the service answers in time")
            {
                Ok(0) | Err(_) => return None,
                Ok(count) => count,
            };
            for frame in self.reader.push(buffer.get(..count).expect("in range")) {
                let frame = frame.expect("a frame within the limit");
                let envelope = decode(&frame).expect("a valid message");
                if envelope.id().as_str() == id
                    && let Message::Response(response) = envelope.message()
                {
                    return Some(response.clone());
                }
            }
        }
    }

    /// Sends `request` and waits for its response; fails the test if the
    /// connection closes first.
    async fn call(&mut self, request: Request) -> Response {
        let what = format!("{request:?}");
        self.try_call(request)
            .await
            .unwrap_or_else(|| panic!("the service closed the connection before answering {what}"))
    }
}

/// The `internal` error.
#[cfg(debug_assertions)]
fn internal() -> Response {
    Response::Error {
        error: keitora_ipc::ProtocolError::Internal,
    }
}

/// The refusal of a strict session.
#[cfg(debug_assertions)]
fn strict_locked() -> Response {
    Response::Error {
        error: keitora_ipc::ProtocolError::StrictSessionLocked {
            reason: keitora_ipc::LockReason::UntilTimerEnds,
        },
    }
}

/// Asks `GetState` until the service's engine answers it, reconnecting when
/// a connection closes, for at most `limit`. Every earlier answer must be
/// `internal`: a client never sees an idle engine before the restored one.
/// Returns the first state the engine reports.
#[cfg(debug_assertions)]
async fn first_state_from_the_engine(limit: Duration) -> keitora_ipc::SessionState {
    use keitora_service::pipe::PIPE_NAME;
    let start = Instant::now();
    let mut client = Client::connect(PIPE_NAME).await;
    loop {
        match client.try_call(Request::GetState).await {
            Some(Response::State { state }) => return state,
            Some(answer) if answer == internal() => {}
            Some(other) => panic!("GetState answered {other:?}"),
            None => client = Client::connect(PIPE_NAME).await,
        }
        assert!(
            start.elapsed() < limit,
            "the service's engine didn't answer within {limit:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Fails the test unless `state` is the stored strict session in its first
/// focus, with at most `at_most_min` minutes left and at most `slack` less.
#[cfg(debug_assertions)]
fn assert_restored_strict_focus(
    state: &keitora_ipc::SessionState,
    at_most_min: u64,
    slack: Duration,
    what: &str,
) {
    assert_eq!(state.phase, Phase::Focus, "{what}: {state:?}");
    assert_eq!(state.cycle, 1, "{what}: {state:?}");
    assert_eq!(
        state.lock,
        Some(LockKind::UntilTimerEnds),
        "{what}: {state:?}"
    );
    assert_eq!(
        state.blocklist_id.as_deref(),
        Some(WORK),
        "{what}: {state:?}"
    );
    assert!(!state.paused, "{what}: {state:?}");
    let most = at_most_min
        .checked_mul(MIN)
        .and_then(|secs| secs.checked_mul(1000))
        .expect("in range");
    let slack_ms = u64::try_from(slack.as_millis()).expect("small");
    let least = most.checked_sub(slack_ms).expect("in range");
    assert!(
        (least..=most).contains(&state.remaining_ms),
        "{what}: the restored session keeps its active time: {} ms left, expected {least} \
         to {most}",
        state.remaining_ms
    );
}

/// Answers every request as a server that took the pipe's name would.
#[cfg(debug_assertions)]
#[derive(Debug)]
struct Impostor;

#[cfg(debug_assertions)]
impl keitora_service::pipe::RequestHandler for Impostor {
    fn handle(&self, _request: Request) -> Response {
        Response::Ok
    }
}

/// Fails the test if this process can serve the pipe's name: the service
/// must hold it.
#[cfg(debug_assertions)]
fn assert_the_pipe_name_is_taken(what: &str) {
    use keitora_service::pipe::{PIPE_NAME, PipeServer};
    if let Ok(server) = PipeServer::start(PIPE_NAME, Arc::new(Impostor)) {
        server.shutdown();
        panic!("{what}: another process could serve the service's pipe");
    }
}

/// Tries to serve the pipe's name from this process every few milliseconds,
/// on a thread of its own, until dropped; counts the times it could.
#[cfg(debug_assertions)]
struct ImpostorAttempts {
    stop: Arc<std::sync::atomic::AtomicBool>,
    served: Arc<std::sync::atomic::AtomicUsize>,
    thread: Option<thread::JoinHandle<()>>,
}

#[cfg(debug_assertions)]
impl ImpostorAttempts {
    fn start() -> Self {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        use keitora_service::pipe::{PIPE_NAME, PipeServer};
        let stop = Arc::new(AtomicBool::new(false));
        let served = Arc::new(AtomicUsize::new(0));
        let thread = {
            let stop = Arc::clone(&stop);
            let served = Arc::clone(&served);
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    if let Ok(server) = PipeServer::start(PIPE_NAME, Arc::new(Impostor)) {
                        served.fetch_add(1, Ordering::SeqCst);
                        server.shutdown();
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            })
        };
        Self {
            stop,
            served,
            thread: Some(thread),
        }
    }

    /// Stops trying, and returns how many times this process could serve
    /// the name.
    fn finish(mut self) -> usize {
        self.halt();
        self.served.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn halt(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(debug_assertions)]
impl Drop for ImpostorAttempts {
    fn drop(&mut self) {
        self.halt();
    }
}

/// Holds an exclusive SQLite lock on the database in `dir` until dropped:
/// every other connection's reads and writes fail with `SQLITE_BUSY` after
/// their busy timeout, so `Store::open` fails.
#[cfg(debug_assertions)]
struct ExclusiveLock(Connection);

#[cfg(debug_assertions)]
impl ExclusiveLock {
    fn hold(dir: &Path) -> Self {
        let connection =
            Connection::open_with_flags(dir.join(DB_FILE_NAME), OpenFlags::SQLITE_OPEN_READ_WRITE)
                .expect("opens the database directly");
        connection
            .execute_batch("BEGIN EXCLUSIVE")
            .expect("takes the exclusive lock");
        Self(connection)
    }
}

#[cfg(debug_assertions)]
impl Drop for ExclusiveLock {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("ROLLBACK");
    }
}

/// An SQL identifier, quoted.
#[cfg(debug_assertions)]
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Every `(table, column)` of the tables in the database in `dir`.
#[cfg(debug_assertions)]
fn columns(connection: &Connection) -> Vec<(String, String)> {
    let mut tables_query = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite%'")
        .expect("couldn't list the tables");
    let tables: Vec<String> = tables_query
        .query_map([], |row| row.get(0))
        .expect("couldn't list the tables")
        .collect::<Result<_, _>>()
        .expect("couldn't read a table name");
    let mut found = Vec::new();
    for table in tables {
        let mut columns_query = connection
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .expect("couldn't list the columns");
        let names: Vec<String> = columns_query
            .query_map([table.as_str()], |row| row.get(0))
            .expect("couldn't list the columns")
            .collect::<Result<_, _>>()
            .expect("couldn't read a column name");
        for name in names {
            found.push((table.clone(), name));
        }
    }
    found
}

/// Every stored text value that contains `marker`, in every column of every
/// table.
#[cfg(debug_assertions)]
fn values_containing(dir: &Path, marker: &str) -> Vec<String> {
    let connection =
        Connection::open_with_flags(dir.join(DB_FILE_NAME), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("opens the database directly");
    let mut found = Vec::new();
    for (table, column) in columns(&connection) {
        let sql = format!(
            "SELECT CAST({column} AS TEXT) FROM {table} \
             WHERE instr(CAST({column} AS BLOB), CAST(?1 AS BLOB)) > 0",
            column = quoted(&column),
            table = quoted(&table),
        );
        let mut query = connection
            .prepare(&sql)
            .expect("couldn't search the database");
        let values: Vec<String> = query
            .query_map([marker], |row| row.get(0))
            .expect("couldn't search the database")
            .collect::<Result<_, _>>()
            .expect("couldn't read a value");
        found.extend(values);
    }
    found
}

/// Replaces `from` with `to` inside every stored value that contains it.
/// Fails the test if no value contained `from`.
#[cfg(debug_assertions)]
fn replace_stored_text(dir: &Path, from: &str, to: &str) {
    let connection =
        Connection::open_with_flags(dir.join(DB_FILE_NAME), OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("couldn't open the database file directly");
    let mut changed: usize = 0;
    for (table, column) in columns(&connection) {
        let table = quoted(&table);
        let column = quoted(&column);
        let sql = format!(
            "UPDATE {table} SET {column} = CASE typeof({column}) \
               WHEN 'blob' THEN CAST(replace(CAST({column} AS TEXT), ?1, ?2) AS BLOB) \
               ELSE replace({column}, ?1, ?2) END \
             WHERE instr(CAST({column} AS BLOB), CAST(?1 AS BLOB)) > 0"
        );
        let rows = connection
            .execute(&sql, [from, to])
            .expect("couldn't tamper with the database");
        changed = changed.checked_add(rows).expect("too many rows");
    }
    assert!(changed > 0, "test setup: no stored value contains {from:?}");
}

// ---------------------------------------------------------------------------
// SV2 — the running service restores before it serves, and enforces
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn the_console_service_restores_a_strict_session_before_serving_it_and_enforces_it() {
    let _one = one_at_a_time();
    let s = sandbox("the_console_service_restores_a_strict_session_before_serving_it");
    let path = s.dummy(&dummy_name("console-restore"));
    // Started by this process, whose user `--console` enforces: 2 of its 10
    // minutes of focus ran before the service stopped.
    store_a_strict_session(&s.data(), &work_list(&file_name(&path)), None, 10, 2);

    let service = start_console(&s);
    block_on(async {
        let state = first_state_from_the_engine(WAIT).await;
        assert_restored_strict_focus(
            &state,
            8,
            Duration::from_secs(90),
            "the first state the running service reports",
        );

        let mut client = Client::connect(keitora_service::pipe::PIPE_NAME).await;
        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            strict_locked(),
            "the restored session is still strict"
        );
        launch(&path).assert_closed_in_time("a blocked app during the restored strict session");
    });
    stop_console(&s, service);

    let bound = Store::open(s.data())
        .expect("the service's store opens")
        .load_bound_snapshot()
        .expect("the snapshot reads")
        .expect("a snapshot is stored");
    assert!(!bound.state.is_idle(), "the session is still stored");
    assert_eq!(bound.blocklist_id.as_deref(), Some(WORK));
}

// ---------------------------------------------------------------------------
// SV3 — a store that can't be opened fails closed, then restores
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn while_its_store_cant_be_opened_the_console_service_holds_the_pipe_and_then_restores() {
    use keitora_ipc::ValidatedBlocklist;
    use keitora_service::pipe::PIPE_NAME;

    let _one = one_at_a_time();
    let s = sandbox("while_its_store_cant_be_opened_the_console_service_holds_the_pipe");
    let path = s.dummy(&dummy_name("console-retry"));
    store_a_strict_session(&s.data(), &work_list(&file_name(&path)), None, 10, 2);

    let lock = ExclusiveLock::hold(&s.data());
    assert!(
        Store::open(s.data()).is_err(),
        "test setup: the store can't be opened while the lock is held"
    );
    let service = start_console(&s);
    block_on(async {
        // The engine is down: the pipe is served, and every request answered
        // `internal`, for a few seconds and several attempts to open.
        let mut client = Client::connect(PIPE_NAME).await;
        let down_since = Instant::now();
        while down_since.elapsed() < Duration::from_secs(4) {
            for request in [
                Request::GetState,
                Request::StartSession {
                    blocklist_id: WORK.to_owned(),
                    preset: preset(1, 1, 1, 1),
                    lock: LockKind::None,
                },
                Request::StopSession { text: None },
                Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(work_list("zq-t27-other.exe"))
                        .expect("valid"),
                },
            ] {
                let what = format!("{request:?}");
                assert_eq!(
                    client.call(request).await,
                    internal(),
                    "{what} while the store can't be opened"
                );
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert_the_pipe_name_is_taken("while the store can't be opened");

        // The store becomes available: from now on, the name must never be
        // free, and the first state the engine reports is the restored one.
        let impostor = ImpostorAttempts::start();
        drop(lock);
        let state = first_state_from_the_engine(Duration::from_secs(60)).await;
        let served = impostor.finish();
        assert_eq!(
            served, 0,
            "the pipe's name was free while the service switched to its engine"
        );
        assert_restored_strict_focus(
            &state,
            8,
            Duration::from_secs(90),
            "the state once the store opens",
        );

        let mut client = Client::connect(PIPE_NAME).await;
        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            strict_locked(),
            "the restored session is strict"
        );
        launch(&path).assert_closed_in_time(
            "a blocked app during a strict session restored once the store opened",
        );
    });
    stop_console(&s, service);
}

// ---------------------------------------------------------------------------
// SV4 — a snapshot that can't be read fails closed and is never overwritten
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn a_snapshot_that_cant_be_read_keeps_the_console_service_closed_and_unwritten() {
    use keitora_ipc::ValidatedBlocklist;
    use keitora_service::pipe::PIPE_NAME;

    let _one = one_at_a_time();
    let s = sandbox("a_snapshot_that_cant_be_read_keeps_the_console_service_closed");
    let exe = dummy_name("console-damaged");
    store_a_strict_session(&s.data(), &work_list(&exe), None, 10, 2);
    // A field every session needs, renamed: the snapshot no longer decodes.
    replace_stored_text(&s.data(), "\"first_cycle\"", "\"first_cyclX\"");
    let damaged = values_containing(&s.data(), "\"first_cyclX\"");
    assert_eq!(damaged.len(), 1, "test setup: {damaged:?}");
    assert!(
        Store::open(s.data())
            .expect("test setup: the store opens")
            .load_bound_snapshot()
            .is_err(),
        "test setup: the snapshot can't be read"
    );

    let service = start_console(&s);
    block_on(async {
        let mut client = Client::connect(PIPE_NAME).await;
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(6) {
            for request in [
                Request::GetState,
                Request::StartSession {
                    blocklist_id: WORK.to_owned(),
                    preset: preset(1, 1, 1, 1),
                    lock: LockKind::None,
                },
                Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(work_list("zq-t27-replaced.exe"))
                        .expect("valid"),
                },
                Request::DeleteBlocklist {
                    id: WORK.to_owned(),
                },
            ] {
                let what = format!("{request:?}");
                assert_eq!(
                    client.call(request).await,
                    internal(),
                    "{what} with a snapshot that can't be read: never an idle engine"
                );
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert_the_pipe_name_is_taken("with a snapshot that can't be read");
    });
    stop_console(&s, service);

    assert_eq!(
        values_containing(&s.data(), "\"first_cyclX\""),
        damaged,
        "the stored snapshot is left exactly as it was"
    );
    assert_eq!(
        Store::open(s.data())
            .expect("the store opens")
            .blocklist(WORK)
            .expect("reads"),
        Some(work_list(&exe)),
        "no request changed the stored data"
    );
}

// ---------------------------------------------------------------------------
// A check of the harness itself
// ---------------------------------------------------------------------------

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
