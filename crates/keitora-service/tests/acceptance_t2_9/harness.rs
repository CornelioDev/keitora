// SPDX-License-Identifier: MIT OR Apache-2.0

//! The end-to-end harness of T-2.9: it drives the real `keitora-service`
//! binary in `--console` mode as a black box, over the real pipe
//! `\\.\pipe\keitora`, the way a client does, and starts the dummy programs
//! its blocklists name.
//!
//! # Reuse
//!
//! It is written for later tasks too (T-3.x, F4, F5's checks). An
//! integration test of this package includes it with
//!
//! ```text
//! #[cfg(debug_assertions)]
//! #[path = "acceptance_t2_9/harness.rs"]
//! mod harness;
//! ```
//!
//! after `#![cfg(test)]`. `--console` exists only in builds with debug
//! assertions, hence the `cfg`. A file that doesn't use every item gets
//! `dead_code` warnings, which it silences on that declaration with
//! `#[expect(dead_code, reason = "…")]`. The dummy program is the ignored
//! test `dummy_process_waits` of this module, wherever the module is
//! declared: [`Dummy::launch`] finds its name with `module_path!`.
//!
//! This file is under `tests/acceptance_t2_9/`, so it is an acceptance test
//! (`**/tests/acceptance*`): only the QA engineer changes it, in a `test(`
//! commit of its own.
//!
//! # What it provides
//!
//! - [`Sandbox`]: one test's folders, under Cargo's temporary folder for
//!   integration tests: `data` (the service's `--data-dir`, with its `logs`),
//!   `bin` (the dummies) and a fake `ProgramData`.
//! - [`Dummy`]: a program on a blocklist. It is a hard link to the running
//!   test binary under a unique name (`zq-e2e-…-<process id>.exe`), so no
//!   real program is ever put on a blocklist or ended.
//! - [`ConsoleService`]: `keitora-service --console --data-dir <data>`,
//!   stopped cleanly (standard input closed) or killed, and killed when
//!   dropped. It takes the browsers to be programs no one else runs
//!   ([`browser_prefix`], T-4.6) unless a test starts it with
//!   [`ConsoleService::start_with_env`] and other development settings.
//! - [`Client`]: a client of protocol v1 over the pipe, opened like every
//!   client (`keitora_sys::named_pipe::open_client` with `CLIENT_ACCESS`),
//!   with requests, raw lines and event subscriptions.
//! - [`wait_for_engine`], [`wait_until_the_pipe_is_free`], [`block_on`],
//!   [`one_at_a_time`] and [`app_blocklist`].
//!
//! # Rules it keeps
//!
//! - **No elevation.** Everything runs as the user running the tests: CI's
//!   `windows-latest` runner (an administrator) and a developer's standard
//!   account alike. `--console` enforces its own user's processes in its
//!   own Windows session, which is where the dummies run.
//! - **No fixed sleep as an assertion.** Waits are bounded polls that end
//!   as soon as what they wait for happens. Only "left alone" needs a time
//!   window ([`OBSERVE`]), as an absence always does.
//! - **One service at a time.** The binary always serves `\\.\pipe\keitora`
//!   and has no option to change it, so a test holds [`one_at_a_time`] while
//!   a service runs, and Cargo runs test binaries one after another.
//!   [`ConsoleService::start`] first waits for that name to be free and
//!   fails with a clear message if something else serves it (an installed
//!   Keitora service, a forgotten `--console`), so a test never talks to
//!   another server.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{
    Envelope, Event, FrameReader, Message, MessageId, ProtocolError, Request, Response,
    SessionState, decode, encode,
};
use keitora_service::pipe::PIPE_NAME;
use keitora_sys::named_pipe::{CLIENT_ACCESS, open_client};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::NamedPipeClient;

use self::spawn::{Started, start};

#[path = "spawn.rs"]
mod spawn;

/// The roadmap's limit (T-2.6): a blocked app closes in under this.
pub(crate) const LIMIT: Duration = Duration::from_secs(1);

/// How long a program must keep running to count as left alone: four
/// polls of the process monitor's 500 ms.
pub(crate) const OBSERVE: Duration = Duration::from_secs(2);

/// How long the harness waits for something that should happen before
/// failing.
pub(crate) const WAIT: Duration = Duration::from_secs(20);

/// The longest a test run through [`block_on`] may take.
const TEST_LIMIT: Duration = Duration::from_secs(180);

/// The environment variable that makes `dummy_process_waits` wait.
const DUMMY_ENV: &str = "KEITORA_E2E_DUMMY";

/// How long a dummy runs unless something ends it.
const DUMMY_LIFETIME: Duration = Duration::from_secs(60);

/// What every development setting of the console service starts with.
const DEV_ENV_PREFIX: &str = "KEITORA_DEV_";

/// The development setting (T-4.6, debug builds only) that makes the console
/// service take the browsers to be the programs named `<prefix>chrome.exe`,
/// `<prefix>msedge.exe` and `<prefix>brave.exe`, and the unsupported
/// browsers `<prefix>firefox.exe` and the rest of T-4.7's list, wherever
/// they are, instead of the names without the prefix: for telling which
/// browser runs the extension's host, and for ending a browser whose
/// extension isn't active or that can't have one.
pub(crate) const BROWSER_PREFIX_ENV: &str = "KEITORA_DEV_BROWSER_EXE_PREFIX";

/// The prefix [`ConsoleService::start`] gives the browsers' file names:
/// `zq-e2e-<process id>-`. No real program has such a name.
pub(crate) fn browser_prefix() -> String {
    format!("zq-e2e-{}-", std::process::id())
}

/// `ERROR_FILE_NOT_FOUND`: no server serves the pipe's name.
const ERROR_FILE_NOT_FOUND: i32 = 2;

/// `ERROR_PIPE_BUSY`: the pipe exists, with no free instance right now.
const ERROR_PIPE_BUSY: i32 = 231;

// ---------------------------------------------------------------------------
// Sandboxes
// ---------------------------------------------------------------------------

/// One test's folders.
#[derive(Debug)]
pub(crate) struct Sandbox {
    root: PathBuf,
    /// How many services were started in it, to name their stderr files.
    runs: AtomicU32,
}

impl Sandbox {
    /// A fresh sandbox for the test `test_name` of the suite `suite` (the
    /// test file's name). A dummy still running from an earlier run keeps
    /// its folder, so each run uses a folder named after its process id.
    pub(crate) fn new(suite: &str, test_name: &str) -> Self {
        let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(suite)
            .join(test_name);
        let _ = fs::remove_dir_all(&test_root);
        let root = test_root.join(std::process::id().to_string());
        for folder in ["data", "bin", "ProgramData"] {
            fs::create_dir_all(root.join(folder)).unwrap_or_else(|error| {
                panic!("couldn't create the sandbox {}: {error}", root.display())
            });
        }
        Self {
            root,
            runs: AtomicU32::new(0),
        }
    }

    /// The service's data folder, given with `--data-dir`.
    pub(crate) fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    /// The service's log folder, inside its data folder (T-2.1).
    pub(crate) fn logs(&self) -> PathBuf {
        self.data().join("logs")
    }

    /// The fake `ProgramData` the service is started with, so that nothing
    /// it does reaches the real one.
    fn program_data(&self) -> PathBuf {
        self.root.join("ProgramData")
    }

    /// A dummy program named `file_name`, in the sandbox's `bin` folder: a
    /// hard link to this test binary.
    pub(crate) fn dummy(&self, file_name: &str) -> PathBuf {
        let path = self.root.join("bin").join(file_name);
        let exe = std::env::current_exe().expect("this test binary's path");
        fs::hard_link(&exe, &path).unwrap_or_else(|error| {
            panic!("couldn't create the dummy {}: {error}", path.display())
        });
        path
    }

    /// A new file for the standard error of the next service started here.
    fn next_stderr(&self) -> PathBuf {
        let run = self.runs.fetch_add(1, Ordering::SeqCst);
        self.root.join(format!("stderr-{run}.txt"))
    }
}

/// A unique file name for a dummy: `zq-e2e-<what>-<process id>.exe`. No real
/// program has such a name.
pub(crate) fn dummy_name(what: &str) -> String {
    format!("zq-e2e-{what}-{}.exe", std::process::id())
}

/// The file name of `path`, as text.
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a file name in UTF-8")
        .to_owned()
}

/// A blocklist `id` named `name` that blocks the apps whose executables are
/// named `exes` (each app is named after its executable), not during
/// breaks.
pub(crate) fn app_blocklist(id: &str, name: &str, exes: &[&str]) -> Blocklist {
    let blocklist = Blocklist {
        id: id.to_owned(),
        name: name.to_owned(),
        color: "#336699".to_owned(),
        targets: exes
            .iter()
            .map(|exe| Target::App {
                name: (*exe).to_owned(),
                ids: AppIdentifiers {
                    windows_exe: Some((*exe).to_owned()),
                    ..AppIdentifiers::default()
                },
            })
            .collect(),
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

// ---------------------------------------------------------------------------
// Dummy programs
// ---------------------------------------------------------------------------

/// What every dummy runs: this test binary, asked to run only this test.
/// It waits when started by [`Dummy::launch`], and does nothing when run
/// with `cargo test -- --ignored`.
#[test]
#[ignore = "run only as the dummy program of the end-to-end tests"]
fn dummy_process_waits() {
    if std::env::var_os(DUMMY_ENV).is_some() {
        thread::sleep(DUMMY_LIFETIME);
    }
}

/// The name the test harness knows `dummy_process_waits` by: its path
/// without the crate's name, wherever this module is declared.
fn dummy_test_name() -> String {
    match module_path!().split_once("::") {
        Some((_crate, module)) => format!("{module}::dummy_process_waits"),
        None => "dummy_process_waits".to_owned(),
    }
}

/// A running dummy, killed when dropped if it still runs.
#[derive(Debug)]
pub(crate) struct Dummy {
    /// Its process, or that the service ended it while Windows was still
    /// starting it (#202).
    process: Started,
    /// When its process existed: `spawn` had returned.
    launched: Instant,
    /// Its path, for messages.
    path: PathBuf,
}

impl Dummy {
    /// Starts the dummy program at `path` (made with [`Sandbox::dummy`]).
    pub(crate) fn launch(path: &Path) -> Self {
        let mut command = Command::new(path);
        command
            .arg(dummy_test_name())
            .args(["--exact", "--ignored", "--test-threads=1", "-q"])
            .env(DUMMY_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (process, launched) = start(&mut command, &format!("the dummy {}", path.display()));
        Self {
            process,
            launched,
            path: path.to_path_buf(),
        }
    }

    /// Whether the dummy has exited.
    fn exited(&mut self) -> bool {
        self.process.ended().is_some()
    }

    /// How long after `from` the dummy was seen to exit, or `None` if it
    /// still runs [`WAIT`] after `from`.
    fn exit_after(&mut self, from: Instant) -> Option<Duration> {
        loop {
            if self.exited() {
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
    pub(crate) fn assert_closed_in_time(&mut self, what: &str) {
        let launched = self.launched;
        self.assert_closed_within(launched, LIMIT, what);
    }

    /// Fails the test unless the dummy exits less than `limit` after
    /// `from`.
    pub(crate) fn assert_closed_within(&mut self, from: Instant, limit: Duration, what: &str) {
        match self.exit_after(from) {
            Some(after) => assert!(
                after < limit,
                "{what}: {} was closed, but only after {after:?}, not in under {limit:?}",
                self.path.display()
            ),
            None => panic!(
                "{what}: {} is still running {WAIT:?} later; it should have been closed",
                self.path.display()
            ),
        }
    }

    /// Fails the test if the dummy exits within [`OBSERVE`].
    pub(crate) fn assert_left_running(&mut self, what: &str) {
        let start = Instant::now();
        while start.elapsed() < OBSERVE {
            self.assert_running(what);
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Fails the test if the dummy has already exited.
    pub(crate) fn assert_running(&mut self, what: &str) {
        if let Some(how) = self.process.ended() {
            panic!(
                "{what}: {} exited ({how}) but should still be running",
                self.path.display()
            );
        }
    }

    /// Ends the dummy, as the test itself.
    pub(crate) fn end(&mut self) {
        self.process.end();
    }
}

// ---------------------------------------------------------------------------
// The console service
// ---------------------------------------------------------------------------

/// Only one test of a test binary runs a console service at a time: they
/// all serve the same pipe name.
pub(crate) fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits until nothing serves `\\.\pipe\keitora`, for at most [`WAIT`]:
/// before a test serves it itself, in-process, with
/// `keitora_service::runtime::run` (T-5.2).
pub(crate) async fn wait_until_the_pipe_is_free() {
    let start = Instant::now();
    loop {
        let taken = match open_client(PIPE_NAME, CLIENT_ACCESS) {
            Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND) => return,
            Ok(_client) => "a server answers on it".to_owned(),
            Err(error) => error.to_string(),
        };
        assert!(
            start.elapsed() < WAIT,
            "{PIPE_NAME} is still served {WAIT:?} later ({taken}): stop any installed Keitora \
             service or `keitora-service --console` before running these tests, or they would \
             talk to it instead of the service they start"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `keitora-service --console --data-dir <sandbox data>`, started by
/// [`ConsoleService::start`]; killed when dropped if it still runs.
#[derive(Debug)]
pub(crate) struct ConsoleService {
    child: Child,
    /// The file its standard error goes to.
    stderr: PathBuf,
}

impl Drop for ConsoleService {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ConsoleService {
    /// Starts the service on the data folder of `sandbox`, with a fake
    /// `ProgramData` and its standard error in a file of the sandbox, once
    /// nothing else serves the pipe's name. It doesn't wait for the service
    /// to serve it: [`Client::connect`] does.
    ///
    /// The service takes the browsers to be the programs named
    /// [`browser_prefix`] + `chrome.exe`, + `msedge.exe`, + `brave.exe`
    /// (T-4.6, T-4.7) and + each unsupported browser's file name (T-4.7),
    /// so that no test ever ends a real browser of whoever runs it.
    pub(crate) async fn start(sandbox: &Sandbox) -> Self {
        Self::start_with_env(sandbox, &[(BROWSER_PREFIX_ENV, browser_prefix())]).await
    }

    /// Like [`ConsoleService::start`], with exactly the development
    /// settings `env` (`KEITORA_DEV_…` variables, read only by debug
    /// builds): none of the caller's own `KEITORA_DEV_…` variables reach
    /// the service, and without [`BROWSER_PREFIX_ENV`] the browsers are the
    /// real `chrome.exe`, `msedge.exe`, `firefox.exe` and so on. A test
    /// that leaves the prefix out must not start a session that blocks a
    /// website.
    pub(crate) async fn start_with_env(sandbox: &Sandbox, env: &[(&str, String)]) -> Self {
        wait_until_the_pipe_is_free().await;
        let stderr = sandbox.next_stderr();
        let file = fs::File::create(&stderr).expect("creates the service's stderr file");
        let mut command = Command::new(env!("CARGO_BIN_EXE_keitora-service"));
        command
            .arg("--console")
            .arg("--data-dir")
            .arg(sandbox.data())
            .env("ProgramData", sandbox.program_data())
            .env("ALLUSERSPROFILE", sandbox.program_data())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::from(file));
        for (name, _) in std::env::vars_os() {
            if name
                .to_str()
                .is_some_and(|name| name.starts_with(DEV_ENV_PREFIX))
            {
                command.env_remove(&name);
            }
        }
        for (name, value) in env {
            command.env(name, value);
        }
        let child = command.spawn().expect("the service starts");
        Self { child, stderr }
    }

    /// What the service wrote to its standard error so far.
    pub(crate) fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap_or_default()
    }

    /// Fails the test if the service has exited.
    pub(crate) fn assert_running(&mut self, what: &str) {
        if let Some(status) = self.child.try_wait().expect("checks the service") {
            panic!("{what}: the service exited ({status}):\n{}", self.stderr());
        }
    }

    /// Closes the service's standard input, which stops console mode
    /// cleanly (T-2.1), and fails the test unless it exits with success
    /// within [`WAIT`]. Returns what it wrote to its standard error.
    pub(crate) fn stop(mut self) -> String {
        drop(self.child.stdin.take());
        let start = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("checks the service") {
                break status;
            }
            assert!(
                start.elapsed() < WAIT,
                "the service didn't stop within {WAIT:?} of its standard input closing"
            );
            thread::sleep(Duration::from_millis(50));
        };
        let stderr = self.stderr();
        assert!(status.success(), "the service failed: {status}\n{stderr}");
        stderr
    }

    /// Ends the service at once (`TerminateProcess`), as a crash or a kill
    /// from the Task Manager would, and waits for it to be gone. Nothing of
    /// its own stop runs: no last checkpoint, no last log records.
    pub(crate) fn kill(mut self) {
        self.child.kill().expect("the test kills the service");
        self.child.wait().expect("waits for the killed service");
    }
}

// ---------------------------------------------------------------------------
// The client
// ---------------------------------------------------------------------------

/// What [`Client::receive`] got.
enum Received {
    Message(Envelope),
    Closed,
    TimedOut,
}

/// A client of the service's protocol (v1), over `\\.\pipe\keitora`.
#[derive(Debug)]
pub(crate) struct Client {
    pipe: NamedPipeClient,
    reader: FrameReader,
    next_id: u32,
    /// Messages read but not handed out yet.
    inbox: VecDeque<Envelope>,
    /// Events that arrived while waiting for a response.
    events: VecDeque<Event>,
}

impl Client {
    /// Connects to the service's pipe, waiting up to [`WAIT`] while it
    /// doesn't exist yet or is busy.
    pub(crate) async fn connect() -> Self {
        Self::connect_to(PIPE_NAME).await
    }

    /// Like [`Client::connect`], to the pipe `name`: a `PipeServer` that
    /// the test runs in its own process, under a name of its own, so that it
    /// needs no service and not the real pipe's name (T-6.18).
    pub(crate) async fn connect_to(name: &str) -> Self {
        let start = Instant::now();
        loop {
            match open_client(name, CLIENT_ACCESS) {
                Ok(pipe) => {
                    return Self {
                        pipe,
                        reader: FrameReader::new(),
                        next_id: 0,
                        inbox: VecDeque::new(),
                        events: VecDeque::new(),
                    };
                }
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY)
                    ) && start.elapsed() < WAIT =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => panic!(
                    "couldn't connect to {name} within {WAIT:?}: {error}; the service \
                     must serve its pipe"
                ),
            }
        }
    }

    /// The next message from the service, waiting at most `limit` for a
    /// read.
    async fn receive(&mut self, limit: Duration) -> Received {
        if let Some(envelope) = self.inbox.pop_front() {
            return Received::Message(envelope);
        }
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let count = match tokio::time::timeout(limit, self.pipe.read(&mut buffer)).await {
                Err(_elapsed) => return Received::TimedOut,
                Ok(Ok(0) | Err(_)) => return Received::Closed,
                Ok(Ok(count)) => count,
            };
            for frame in self.reader.push(buffer.get(..count).expect("in range")) {
                let frame = frame.expect("the service sent a frame within the limit");
                self.inbox
                    .push_back(decode(&frame).expect("the service sent a valid message"));
            }
            if let Some(envelope) = self.inbox.pop_front() {
                return Received::Message(envelope);
            }
        }
    }

    /// Writes `frame`, then waits for a response: the one whose id is `id`,
    /// or with no `id` the next one. `None` if the connection closed or
    /// failed first. Events that arrive meanwhile are kept for
    /// [`Client::next_event`].
    async fn exchange(&mut self, frame: &[u8], id: Option<&str>) -> Option<Response> {
        if self.pipe.write_all(frame).await.is_err() {
            return None;
        }
        loop {
            match self.receive(WAIT).await {
                Received::Message(envelope) => match envelope.message() {
                    Message::Response(response)
                        if id.is_none_or(|id| envelope.id().as_str() == id) =>
                    {
                        return Some(response.clone());
                    }
                    Message::Event(event) => self.events.push_back(event.clone()),
                    _ => {}
                },
                Received::Closed => return None,
                Received::TimedOut => panic!("the service didn't answer within {WAIT:?}"),
            }
        }
    }

    /// Sends `request` and waits for its response; `None` if the connection
    /// closed or failed first.
    pub(crate) async fn try_call(&mut self, request: Request) -> Option<Response> {
        self.next_id = self.next_id.checked_add(1).expect("an id");
        let id = format!("e2e-{}", self.next_id);
        let envelope = Envelope::new(
            MessageId::new(&id).expect("a valid id"),
            Message::Request(request),
        );
        let frame = encode(&envelope).expect("the request encodes");
        self.exchange(&frame, Some(&id)).await
    }

    /// Sends `request` and waits for its response; fails the test if the
    /// connection closes first.
    pub(crate) async fn call(&mut self, request: Request) -> Response {
        let what = format!("{request:?}");
        self.try_call(request)
            .await
            .unwrap_or_else(|| panic!("the service closed the connection before answering {what}"))
    }

    /// Sends `line`, one frame of raw JSON without its line ending, as a
    /// client that doesn't use `keitora-ipc` could, and waits for the next
    /// response (the pipe answers a connection's frames in order, T-2.4).
    pub(crate) async fn call_raw(&mut self, line: &str) -> Response {
        let mut frame = line.as_bytes().to_vec();
        frame.push(b'\n');
        self.exchange(&frame, None)
            .await
            .unwrap_or_else(|| panic!("the service closed the connection before answering {line}"))
    }

    /// Subscribes this connection to the service's events.
    pub(crate) async fn subscribe(&mut self) {
        assert_eq!(
            self.call(Request::Subscribe).await,
            Response::Subscribed,
            "the service answers a subscription"
        );
    }

    /// The next event, waiting at most `limit`; `None` if none came.
    pub(crate) async fn next_event(&mut self, limit: Duration) -> Option<Event> {
        if let Some(event) = self.events.pop_front() {
            return Some(event);
        }
        let deadline = Instant::now().checked_add(limit).expect("a deadline");
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.receive(left).await {
                Received::Message(envelope) => {
                    if let Message::Event(event) = envelope.message() {
                        return Some(event.clone());
                    }
                }
                Received::Closed => panic!("the service closed a subscriber's connection"),
                Received::TimedOut => return None,
            }
        }
    }

    /// Every event, in order, up to and including the first for which
    /// `last` is true; fails the test if that one doesn't come within
    /// [`WAIT`].
    pub(crate) async fn events_until(
        &mut self,
        what: &str,
        mut last: impl FnMut(&Event) -> bool,
    ) -> Vec<Event> {
        let deadline = Instant::now().checked_add(WAIT).expect("a deadline");
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.next_event(left).await {
                Some(event) => {
                    let done = last(&event);
                    seen.push(event);
                    if done {
                        return seen;
                    }
                }
                None => panic!("{what}: it didn't come within {WAIT:?}; events seen: {seen:?}"),
            }
        }
    }
}

/// Asks `GetState` until the service's engine answers it, reconnecting
/// when a connection closes, for at most `limit`, and returns the first
/// state the engine reports. Every earlier answer must be `internal`, which
/// is all the service answers before its engine exists (T-2.7): a client
/// never sees another state first.
pub(crate) async fn wait_for_engine(limit: Duration) -> SessionState {
    let internal = Response::Error {
        error: ProtocolError::Internal,
    };
    let start = Instant::now();
    let mut client = Client::connect().await;
    loop {
        match client.try_call(Request::GetState).await {
            Some(Response::State { state }) => return state,
            Some(answer) if answer == internal => {}
            Some(other) => panic!("GetState answered {other:?}"),
            None => client = Client::connect().await,
        }
        assert!(
            start.elapsed() < limit,
            "the service's engine didn't answer within {limit:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Runs `future` on a fresh runtime, failing the test if it takes longer
/// than three minutes.
pub(crate) fn block_on<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        tokio::time::timeout(TEST_LIMIT, future)
            .await
            .unwrap_or_else(|_| panic!("the test took longer than {TEST_LIMIT:?}"))
    })
}
