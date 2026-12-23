// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.8, end to end: `ListInstalledApps` through the
//! service engine's request handler and through the pipe server, on this
//! machine's real Start Menu and processes. `acceptance_t2_8.rs` has the
//! decisions taken for the task and tests the pieces the endpoint is made
//! of; `crates/keitora-ipc/tests/acceptance_t2_8.rs` tests the protocol.
//!
//! # What these tests expect
//!
//! No new type: the engine (`keitora_service::engine::ServiceEngine`)
//! answers `Request::ListInstalledApps { page }` with
//! `Response::InstalledApps { items, next_offset }` built from the common
//! Start Menu, the requesting client's own Start Menu and the client's
//! running processes (see `acceptance_t2_8.rs`). The client is:
//!
//! - for `RequestHandler::handle`, the engine's own process, as for every
//!   other request handled without a pipe;
//! - for `RequestHandler::handle_from(client, …)`, `client`; `None` is a
//!   client the pipe couldn't identify, who gets the common Start Menu
//!   only, and no running process;
//! - through the pipe server, whoever opened the connection: the server
//!   now identifies the client of `ListInstalledApps` too, as it does for
//!   `StartSession` (ADR-0018), and passes it to `handle_from`.
//!
//! Keitora's own executables, found as the process monitor finds them
//! (the service's module path, which in a test is this test binary, and the
//! fixed names next to it), are never offered; nor is any other program
//! `keitora_core::app::ProtectedProcesses` protects.
//!
//! `ListInstalledApps` reads nothing the engine's lock guards, so it
//! neither holds nor waits for that lock: a store write that waits for
//! SQLite's busy timeout under the lock doesn't hold up the picker, and the
//! walk never holds up a request or a tick. It needn't observe the clock
//! first, as the requests that touch the session do (ADR-0017).
//!
//! Each page is built afresh, or from a snapshot, at the developer's
//! choice: these tests only expect each page to be consistent on its own,
//! since programs start and end between two pages on a real machine.
//!
//! # Criteria covered
//!
//! - **E1** a running program of the client is listed as running, in
//!   reasonable time, and listing doesn't touch it:
//!   `a_running_program_of_the_client_is_listed_as_running`.
//! - **E2** another user's, `SYSTEM`'s and services' processes are never
//!   listed; an unidentified client gets no process:
//!   `an_unidentified_client_gets_no_running_programs`,
//!   `a_client_gets_no_programs_of_other_accounts`,
//!   `only_the_clients_own_processes_are_listed_as_running`.
//! - **E3** Keitora's own and the other protected programs are never
//!   offered: `keitoras_own_programs_are_never_offered`,
//!   `protected_windows_programs_are_never_offered`.
//! - **E4** pages respect their limit, `next_offset` and the picker's
//!   order, and every entry makes a valid app target:
//!   `pages_from_the_service_respect_the_limit_and_the_order`,
//!   `every_entry_the_service_lists_makes_a_valid_app_target`.
//! - **E5** listing is allowed during a strict session, and never waits for
//!   the engine's lock: `apps_can_be_listed_during_a_strict_session`,
//!   `listing_apps_doesnt_wait_for_the_engines_lock`.
//! - **E6** the pipe identifies the client that lists apps:
//!   `the_pipe_passes_the_clients_identity_with_list_installed_apps`,
//!   `a_client_listing_through_the_pipe_sees_its_running_programs`.
//! - **E7** listing logs no program name or path:
//!   `listing_apps_logs_no_program_names_or_paths` (and
//!   `log_capture_sees_records_of_other_threads`, a harness check).
//!
//! # How the tests stay safe
//!
//! The only programs these tests start are dummies: hard links to this test
//! binary under unique names, run as the ignored test `dummy_process_waits`,
//! which sleeps and does nothing else; each is killed when its test ends.
//! Nothing is written to the real Start Menu. The one file written next to
//! this test binary (`keitora-nmh.exe`, a hard link to it) is removed when
//! its test ends.
//!
//! # Verified by review, not here
//!
//! - Listing reads no file of another user and never follows a reparse
//!   point on the way to the client's own Start Menu.
//! - Image paths come from `QueryFullProcessImageNameW` with flags 0, and
//!   the owner from the process token, as in T-2.6; a process whose token
//!   or path can't be read is left out.
//! - The time the walk may take is bounded (entries, depth, file size), and
//!   it doesn't run under the engine's lock.

#![cfg(test)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{
    Envelope, Event, FrameReader, InstalledApp, Message, MessageId, PageRequest, Request, Response,
    Settings, decode, encode,
};
use keitora_service::clock::SystemClock;
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::pipe::{ClientIdentity, PipeServer, RequestHandler};
use keitora_service::store::{DB_FILE_NAME, Store};
use keitora_sys::process::{ProcessAccess, ProcessHandle, process_ids};
use keitora_sys::security::Token;
use rusqlite::{Connection, OpenFlags};

/// The id of the blocklist the strict session uses.
const WORK: &str = "work";

/// The environment variable that makes `dummy_process_waits` sleep.
const DUMMY_ENV: &str = "KEITORA_T2_8_DUMMY";

/// How long a dummy runs unless something ends it.
const DUMMY_LIFETIME: Duration = Duration::from_secs(60);

/// How long a whole listing of this machine may take: "a reasonable time
/// bound", generous for a slow CI runner.
const LIST_LIMIT: Duration = Duration::from_secs(10);

/// How long one page may take while the engine's lock is held by a write
/// that waits for the store (SQLite's busy timeout is 5 s).
const UNLOCKED_LIMIT: Duration = Duration::from_millis(2500);

/// How long a test waits for something before failing.
const WAIT: Duration = Duration::from_secs(20);

/// The most pages a listing may have before the test gives up on it.
const MAX_PAGES: u32 = 10_000;

// ---------------------------------------------------------------------------
// The dummy program
// ---------------------------------------------------------------------------

/// What every dummy runs: this test binary, asked to run only this test.
#[test]
#[ignore = "run only as the dummy program of the other tests"]
fn dummy_process_waits() {
    if std::env::var_os(DUMMY_ENV).is_some() {
        thread::sleep(DUMMY_LIFETIME);
    }
}

/// A running dummy, killed when dropped.
struct Dummy {
    child: Child,
    path: PathBuf,
}

impl Drop for Dummy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Dummy {
    /// Fails the test unless the dummy still runs.
    fn assert_still_running(&mut self, what: &str) {
        let status = self.child.try_wait().expect("checks the dummy");
        assert!(
            status.is_none(),
            "{what}: {} exited ({status:?})",
            self.path.display()
        );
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
        path: path.to_path_buf(),
    }
}

/// A unique file name for a dummy: `000-zq-t28-<what>-<process id>.exe`.
/// No real program has such a name, and the leading zeros sort it before
/// the other running programs, so it is on the first page.
fn dummy_name(what: &str) -> String {
    format!("000-zq-t28-{what}-{}.exe", std::process::id())
}

// ---------------------------------------------------------------------------
// Sandboxes and the engine
// ---------------------------------------------------------------------------

/// One test's folders: `data` for the store and `bin` for the dummies.
struct Sandbox {
    root: PathBuf,
}

/// A fresh sandbox for `test_name`.
fn sandbox(test_name: &str) -> Sandbox {
    install_log_capture();
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_8_service")
        .join(test_name);
    let _ = fs::remove_dir_all(&test_root);
    let root = test_root.join(std::process::id().to_string());
    fs::create_dir_all(root.join("data")).expect("couldn't create the sandbox");
    fs::create_dir_all(root.join("bin")).expect("couldn't create the sandbox");
    Sandbox { root }
}

impl Sandbox {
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

/// Drops every event.
#[derive(Debug)]
struct NoEvents;

impl EventSink for NoEvents {
    fn publish(&self, _event: Event) {}
}

/// An engine with the service's clock on a fresh store in `sandbox`,
/// holding the blocklist `WORK`.
fn engine(sandbox: &Sandbox) -> Arc<ServiceEngine> {
    let mut store = Store::open(sandbox.root.join("data")).expect("test setup: the store opens");
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::App {
            name: "zq-never-runs.exe".to_owned(),
            ids: AppIdentifiers {
                windows_exe: Some("zq-never-runs.exe".to_owned()),
                ..AppIdentifiers::default()
            },
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    store
        .put_blocklist(&blocklist)
        .expect("test setup: stores a blocklist");
    Arc::new(
        ServiceEngine::new(store, Arc::new(SystemClock::new()), Arc::new(NoEvents))
            .expect("the engine starts"),
    )
}

/// This process's own identity.
fn own_identity() -> ClientIdentity {
    ClientIdentity::of_current_process().expect("reads this process's identity")
}

/// A page request.
fn page(offset: u32, limit: u32) -> PageRequest {
    PageRequest::new(offset, limit).expect("test setup: a valid page")
}

/// The items and `next_offset` of an answer that must be `InstalledApps`.
fn apps_of(response: Response) -> (Vec<InstalledApp>, Option<u32>) {
    match response {
        Response::InstalledApps { items, next_offset } => (items, next_offset),
        other => panic!("ListInstalledApps should answer InstalledApps, got {other:?}"),
    }
}

/// Every entry, read page by page with `list`, checking each page: at most
/// `limit` entries, `next_offset` right after them, the picker's order, and
/// no program twice. Each page is built afresh, so a program that starts or
/// ends between two pages may shift an entry onto both: only a page is one
/// snapshot, not the whole list.
fn all_apps_by(limit: u32, mut list: impl FnMut(PageRequest) -> Response) -> Vec<InstalledApp> {
    let mut all = Vec::new();
    let mut offset = 0_u32;
    for _ in 0..MAX_PAGES {
        let (items, next_offset) = apps_of(list(page(offset, limit)));
        let count = u32::try_from(items.len()).expect("a page's length fits");
        assert!(count <= limit, "a page of {limit} has {count} entries");
        assert_picker_order(&items);
        assert_once_each(&items);
        all.extend(items);
        match next_offset {
            None => return all,
            Some(next) => {
                assert!(count > 0, "a page with a next page is empty");
                assert_eq!(
                    Some(next),
                    offset.checked_add(count),
                    "next_offset follows the page"
                );
                offset = next;
            }
        }
    }
    panic!("more than {MAX_PAGES} pages");
}

/// Every entry, 100 at a time.
fn all_apps(list: impl FnMut(PageRequest) -> Response) -> Vec<InstalledApp> {
    all_apps_by(100, list)
}

/// Every entry the engine lists for its own process.
fn own_apps(engine: &ServiceEngine) -> Vec<InstalledApp> {
    all_apps(|page| engine.handle(Request::ListInstalledApps { page }))
}

/// Every entry the engine lists for `client`.
fn apps_for(engine: &ServiceEngine, client: Option<&ClientIdentity>) -> Vec<InstalledApp> {
    all_apps(|page| engine.handle_from(client, Request::ListInstalledApps { page }))
}

/// `path` as text, without `\\?\`.
fn path_text(path: &Path) -> String {
    let text = path.to_str().expect("a path in UTF-8");
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

/// The entry whose path is `path`, ignoring letter case, if any.
fn entry_at<'a>(apps: &'a [InstalledApp], path: &Path) -> Option<&'a InstalledApp> {
    let wanted = path_text(path);
    apps.iter().find(|entry| {
        entry
            .path
            .as_deref()
            .is_some_and(|candidate| candidate.eq_ignore_ascii_case(&wanted))
    })
}

/// Fails the test if two entries of `items` have the same path, ignoring
/// letter case.
fn assert_once_each(items: &[InstalledApp]) {
    let mut paths = BTreeSet::new();
    for entry in items {
        if let Some(path) = &entry.path {
            assert!(
                paths.insert(path.to_lowercase()),
                "{path} is listed twice on one page"
            );
        }
    }
}

/// Fails the test unless running entries come before the others, and each
/// group is sorted by name ignoring letter case.
fn assert_picker_order(items: &[InstalledApp]) {
    for pair in items.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        if first.running == second.running {
            assert!(
                first.name.to_lowercase() <= second.name.to_lowercase(),
                "out of order: {first:?} before {second:?}"
            );
        } else {
            assert!(
                first.running,
                "a running entry after one that doesn't run: {first:?} before {second:?}"
            );
        }
    }
}

/// Fails the test unless every entry makes a valid app target, with a
/// `.exe` file name that is the file name of its path.
fn assert_valid_targets(apps: &[InstalledApp]) {
    for entry in apps {
        let blocklist = Blocklist {
            id: "picked".to_owned(),
            name: "Picked".to_owned(),
            color: "#123456".to_owned(),
            targets: vec![Target::App {
                name: entry.name.clone(),
                ids: AppIdentifiers {
                    windows_exe: entry.windows_exe.clone(),
                    windows_path: entry.path.clone(),
                    ..AppIdentifiers::default()
                },
            }],
            exceptions: Vec::new(),
            block_during_breaks: false,
        };
        if let Err(error) = blocklist.validate() {
            panic!("{entry:?} doesn't make a valid app target: {error:?}");
        }
        let exe = entry
            .windows_exe
            .as_deref()
            .unwrap_or_else(|| panic!("{entry:?} has no file name"));
        assert!(exe.to_lowercase().ends_with(".exe"), "{entry:?}");
        if let Some(path) = &entry.path {
            assert_eq!(path.rsplit('\\').next(), Some(exe), "{entry:?}");
        }
    }
}

/// The lower-case image paths of the running processes whose token user
/// can be read, split into this user's and other accounts'. A process
/// whose token or path can't be read is in neither.
fn processes_by_owner() -> (BTreeSet<String>, BTreeSet<String>) {
    let own_sid = own_identity().sid;
    let mut own = BTreeSet::new();
    let mut others = BTreeSet::new();
    for id in process_ids().expect("lists the processes") {
        let Ok(process) = ProcessHandle::open(id, ProcessAccess::Inspect) else {
            continue;
        };
        let Ok(path) = process.image_path() else {
            continue;
        };
        let Some(path) = path.to_str().map(str::to_lowercase) else {
            continue;
        };
        let Ok(sid) = Token::of_process(&process).and_then(|token| token.user_sid()) else {
            continue;
        };
        if sid == own_sid {
            own.insert(path);
        } else {
            others.insert(path);
        }
    }
    (own, others)
}

// ---------------------------------------------------------------------------
// Logs (the pattern of T-2.5's and T-2.6's tests)
// ---------------------------------------------------------------------------

/// Where captured log lines are written.
#[derive(Debug, Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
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

/// The buffer capturing every thread's records, if any. Only tests holding
/// [`one_capture_at_a_time`] set it.
static CAPTURE_ALL: Mutex<Option<LogBuffer>> = Mutex::new(None);

/// Only one test of this binary captures every thread's logs at a time.
fn one_capture_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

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

/// Installs, once per test binary, one global subscriber at `TRACE` that
/// writes into [`Captures`] (PR #153). Every test calls it first.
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

/// Runs `action` with every record of every thread captured. Call it only
/// while holding [`one_capture_at_a_time`].
fn capture_all_logs<T>(action: impl FnOnce() -> T) -> (T, String) {
    install_log_capture();
    let buffer = LogBuffer::default();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = Some(buffer.clone());
    let result = action();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = None;
    (result, buffer.text())
}

/// The log test proves something only if the capture sees what another
/// thread logs.
#[test]
fn log_capture_sees_records_of_other_threads() {
    let _one = one_capture_at_a_time();
    install_log_capture();
    let ((), logs) = capture_all_logs(|| {
        thread::spawn(|| tracing::debug!("zq-capture-check-t28-service"))
            .join()
            .expect("the logging thread ends");
    });
    assert!(logs.contains("zq-capture-check-t28-service"), "{logs}");
}

// ---------------------------------------------------------------------------
// E1 — the client's running programs
// ---------------------------------------------------------------------------

#[test]
fn a_running_program_of_the_client_is_listed_as_running() {
    let s = sandbox("a_running_program_of_the_client_is_listed_as_running");
    let file_name = dummy_name("running");
    let path = s.dummy(&file_name);
    let mut dummy = launch(&path);
    let engine = engine(&s);

    let started = Instant::now();
    let apps = own_apps(&engine);
    let took = started.elapsed();
    assert!(took < LIST_LIMIT, "listing every app took {took:?}");

    let entry = entry_at(&apps, &path)
        .unwrap_or_else(|| panic!("{} isn't listed: {apps:?}", path.display()));
    assert!(entry.running, "{entry:?} runs");
    assert_eq!(entry.windows_exe.as_deref(), Some(file_name.as_str()));
    assert_eq!(
        Some(entry.name.as_str()),
        file_name.strip_suffix(".exe"),
        "a running program without a shortcut is named after its file"
    );
    // Its name sorts it first among running programs: on the first page,
    // once (`own_apps` checks that no page lists a program twice).
    let (first_page, _) = apps_of(engine.handle(Request::ListInstalledApps { page: page(0, 100) }));
    assert!(
        entry_at(&first_page, &path).is_some(),
        "a running program sorted first is on the first page"
    );
    dummy.assert_still_running("listing apps must not touch a program");

    // Stopped, it is no longer listed as running.
    dummy.child.kill().expect("ends the dummy");
    dummy.child.wait().expect("waits for the dummy");
    let after = own_apps(&engine);
    assert!(
        entry_at(&after, &path).is_none_or(|entry| !entry.running),
        "an ended program isn't listed as running"
    );
}

// ---------------------------------------------------------------------------
// E2 — never another account's processes
// ---------------------------------------------------------------------------

#[test]
fn an_unidentified_client_gets_no_running_programs() {
    let s = sandbox("an_unidentified_client_gets_no_running_programs");
    let path = s.dummy(&dummy_name("unidentified"));
    let _dummy = launch(&path);
    let engine = engine(&s);

    let apps = apps_for(&engine, None);
    assert!(
        apps.iter().all(|entry| !entry.running),
        "no running program for a client the pipe couldn't identify: {:?}",
        apps.iter()
            .filter(|entry| entry.running)
            .collect::<Vec<_>>()
    );
    assert!(entry_at(&apps, &path).is_none());
    assert_valid_targets(&apps);
}

#[test]
fn a_client_gets_no_programs_of_other_accounts() {
    let s = sandbox("a_client_gets_no_programs_of_other_accounts");
    let path = s.dummy(&dummy_name("other-account"));
    let _dummy = launch(&path);
    let engine = engine(&s);
    let own = own_identity();

    for sid in [
        // A user with no process on this machine.
        "S-1-5-21-1000000001-1000000002-1000000003-4242",
        // SYSTEM, LOCAL SERVICE and NETWORK SERVICE.
        "S-1-5-18",
        "S-1-5-19",
        "S-1-5-20",
    ] {
        let client = ClientIdentity {
            sid: sid.to_owned(),
            session_id: own.session_id,
        };
        let apps = apps_for(&engine, Some(&client));
        assert!(
            apps.iter().all(|entry| !entry.running),
            "{sid} is offered running programs: {:?}",
            apps.iter()
                .filter(|entry| entry.running)
                .collect::<Vec<_>>()
        );
        assert!(entry_at(&apps, &path).is_none(), "{sid}");
    }
}

#[test]
fn only_the_clients_own_processes_are_listed_as_running() {
    let s = sandbox("only_the_clients_own_processes_are_listed_as_running");
    let path = s.dummy(&dummy_name("own"));
    let _dummy = launch(&path);
    let engine = engine(&s);

    let (own_before, others_before) = processes_by_owner();
    let apps = own_apps(&engine);
    let (own_after, others_after) = processes_by_owner();
    assert!(
        own_before.contains(&path_text(&path).to_lowercase()),
        "test setup: the dummy is seen as this user's"
    );

    for entry in apps.iter().filter(|entry| entry.running) {
        let path = entry
            .path
            .as_deref()
            .map(str::to_lowercase)
            .unwrap_or_default();
        let only_others = (others_before.contains(&path) || others_after.contains(&path))
            && !own_before.contains(&path)
            && !own_after.contains(&path);
        assert!(
            !only_others,
            "{entry:?} runs only under other accounts, yet is listed as running"
        );
    }
    // The well-known `SYSTEM` processes are never offered.
    for system in [
        "services.exe",
        "lsass.exe",
        "wininit.exe",
        "smss.exe",
        "csrss.exe",
        "winlogon.exe",
    ] {
        assert!(
            apps.iter().all(|entry| !entry
                .windows_exe
                .as_deref()
                .is_some_and(|exe| exe.eq_ignore_ascii_case(system))),
            "{system} is offered"
        );
    }
}

// ---------------------------------------------------------------------------
// E3 — Keitora's own and other protected programs
// ---------------------------------------------------------------------------

/// A dummy named like one of Keitora's executables next to this test
/// binary, the service's module in a test; killed and removed when dropped.
struct BesideTheService {
    dummy: Option<Dummy>,
    path: PathBuf,
}

impl Drop for BesideTheService {
    fn drop(&mut self) {
        drop(self.dummy.take());
        let _ = fs::remove_file(&self.path);
    }
}

#[test]
fn keitoras_own_programs_are_never_offered() {
    let s = sandbox("keitoras_own_programs_are_never_offered");
    let own_exe = std::env::current_exe().expect("this test binary's path");
    let beside = own_exe
        .parent()
        .expect("the test binary's folder")
        .join("keitora-nmh.exe");
    let _ = fs::remove_file(&beside);
    fs::hard_link(&own_exe, &beside).expect("test setup: links keitora-nmh.exe");
    let guard = BesideTheService {
        dummy: Some(launch(&beside)),
        path: beside.clone(),
    };
    let control = s.dummy(&dummy_name("control"));
    let _control = launch(&control);
    let engine = engine(&s);

    let apps = own_apps(&engine);
    assert!(
        entry_at(&apps, &control).is_some_and(|entry| entry.running),
        "test setup: this user's programs are listed"
    );
    assert!(
        entry_at(&apps, &own_exe).is_none(),
        "the service's own module is offered"
    );
    assert!(
        entry_at(&apps, &beside).is_none(),
        "keitora-nmh.exe next to the service is offered"
    );
    drop(guard);
}

#[test]
fn protected_windows_programs_are_never_offered() {
    let s = sandbox("protected_windows_programs_are_never_offered");
    let engine = engine(&s);
    let windows = std::env::var_os("SystemRoot").expect("%SystemRoot% is set");
    let windows = PathBuf::from(windows);
    let mut protected = vec![windows.join("explorer.exe")];
    for name in [
        "csrss.exe",
        "winlogon.exe",
        "wininit.exe",
        "smss.exe",
        "services.exe",
        "lsass.exe",
        "svchost.exe",
        "dwm.exe",
        "sihost.exe",
        "ctfmon.exe",
        "fontdrvhost.exe",
        "LogonUI.exe",
        "userinit.exe",
        "taskhostw.exe",
        "conhost.exe",
        "RuntimeBroker.exe",
    ] {
        protected.push(windows.join("System32").join(name));
    }

    let apps = own_apps(&engine);
    for path in &protected {
        assert!(
            entry_at(&apps, path).is_none(),
            "{} is offered, but Keitora never blocks it",
            path.display()
        );
    }
}

// ---------------------------------------------------------------------------
// E4 — pages and entries
// ---------------------------------------------------------------------------

#[test]
fn pages_from_the_service_respect_the_limit_and_the_order() {
    let s = sandbox("pages_from_the_service_respect_the_limit_and_the_order");
    // `0-` sorts it before every other dummy of these tests, at the very
    // start of the list, so programs that start or end meanwhile can't
    // shift it from one page to another.
    let path = s.dummy(&dummy_name("0-paged"));
    let _dummy = launch(&path);
    let engine = engine(&s);

    // Small pages, each checked by `all_apps_by`.
    let small = all_apps_by(7, |page| engine.handle(Request::ListInstalledApps { page }));
    assert!(
        entry_at(&small, &path).is_some_and(|entry| entry.running),
        "the dummy is listed when paging 7 at a time"
    );

    // The first page of one entry.
    let (first, next) = apps_of(engine.handle(Request::ListInstalledApps { page: page(0, 1) }));
    assert_eq!(first.len(), 1, "this machine has at least the dummy");
    assert_eq!(next, (small.len() > 1).then_some(1));

    // Far past the end, an empty last page.
    assert_eq!(
        apps_of(engine.handle(Request::ListInstalledApps {
            page: page(u32::MAX, 100)
        })),
        (Vec::new(), None)
    );
}

#[test]
fn every_entry_the_service_lists_makes_a_valid_app_target() {
    let s = sandbox("every_entry_the_service_lists_makes_a_valid_app_target");
    let engine = engine(&s);
    // `own_apps` checks that no page lists a program twice.
    let apps = own_apps(&engine);
    assert_valid_targets(&apps);
}

// ---------------------------------------------------------------------------
// E5 — read-only, at any time, without the engine's lock
// ---------------------------------------------------------------------------

#[test]
fn apps_can_be_listed_during_a_strict_session() {
    let s = sandbox("apps_can_be_listed_during_a_strict_session");
    let path = s.dummy(&dummy_name("strict"));
    let _dummy = launch(&path);
    let engine = engine(&s);
    assert_eq!(
        engine.handle(Request::StartSession {
            blocklist_id: WORK.to_owned(),
            preset: PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset"),
            lock: LockKind::UntilTimerEnds,
        }),
        Response::Ok,
        "test setup: a strict session starts"
    );

    let apps = own_apps(&engine);
    assert!(entry_at(&apps, &path).is_some_and(|entry| entry.running));
    assert_eq!(
        engine.handle(Request::StopSession { text: None }),
        Response::Error {
            error: keitora_ipc::ProtocolError::StrictSessionLocked {
                reason: keitora_ipc::LockReason::UntilTimerEnds,
            },
        },
        "listing changed nothing: the session is still strict"
    );
}

/// Holds a read transaction on `keitora.db` in `dir`, as any reader of the
/// file can, so that the engine's writes wait for SQLite's busy timeout
/// while holding the engine's lock.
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
            .expect("reads, which takes SQLite's shared lock");
        Self(connection)
    }
}

impl Drop for ReadLock {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("ROLLBACK");
    }
}

#[test]
fn listing_apps_doesnt_wait_for_the_engines_lock() {
    let s = sandbox("listing_apps_doesnt_wait_for_the_engines_lock");
    let engine = engine(&s);
    // A first listing, so that nothing measured below is a first use.
    let _ = own_apps(&engine);

    let reader = ReadLock::hold(&s.root.join("data"));
    // Each settings write holds the engine's lock while it waits for the
    // reader; writing again and again keeps the lock busy.
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let engine = Arc::clone(&engine);
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            let mut writes: u32 = 0;
            while !stop.load(Ordering::SeqCst) {
                let _ = engine.handle(Request::UpdateSettings {
                    settings: Settings {
                        default_preset: PomodoroPreset::new(30, 5, 15, 4).expect("a valid preset"),
                        block_system_tools: false,
                    },
                });
                writes = writes.saturating_add(1);
            }
            writes
        })
    };
    // Lets the first write reach SQLite and start waiting.
    thread::sleep(Duration::from_millis(300));

    // On a thread of its own, so that a listing that waits for the lock
    // fails the test instead of hanging it.
    let (answered, answer) = mpsc::channel();
    let lister = {
        let engine = Arc::clone(&engine);
        thread::spawn(move || {
            let started = Instant::now();
            let response = engine.handle(Request::ListInstalledApps { page: page(0, 1) });
            let _ = answered.send((response, started.elapsed()));
        })
    };
    let outcome = answer.recv_timeout(UNLOCKED_LIMIT);

    drop(reader);
    stop.store(true, Ordering::SeqCst);
    let writes = writer.join().expect("the settings writer ends");
    lister.join().expect("the listing thread ends");
    assert!(writes >= 1, "test setup: the engine wrote to the store");
    let Ok((response, took)) = outcome else {
        panic!(
            "ListInstalledApps didn't answer within {UNLOCKED_LIMIT:?} while a store write held \
             the engine's lock"
        );
    };
    let (items, _) = apps_of(response);
    assert!(items.len() <= 1);
    assert!(
        took < UNLOCKED_LIMIT,
        "ListInstalledApps took {took:?} while a store write held the engine's lock"
    );
}

// ---------------------------------------------------------------------------
// E6 — the pipe identifies the client
// ---------------------------------------------------------------------------

/// A pipe name of this test only.
fn unique_pipe_name(test_name: &str) -> String {
    format!(r"\\.\pipe\keitora-t2-8-{}-{test_name}", std::process::id())
}

/// Runs `future` on a fresh runtime, failing the test if it takes too long.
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
struct Client {
    pipe: tokio::net::windows::named_pipe::NamedPipeClient,
    reader: FrameReader,
    next_id: u32,
}

impl Client {
    /// Connects to `name`, waiting while the pipe doesn't exist yet or is
    /// busy.
    async fn connect(name: &str) -> Self {
        use keitora_sys::named_pipe::{CLIENT_ACCESS, open_client};
        let deadline = Instant::now().checked_add(WAIT).expect("a deadline");
        loop {
            match open_client(name, CLIENT_ACCESS) {
                Ok(pipe) => {
                    return Self {
                        pipe,
                        reader: FrameReader::new(),
                        next_id: 0,
                    };
                }
                // ERROR_FILE_NOT_FOUND (not created yet), ERROR_PIPE_BUSY.
                Err(error)
                    if matches!(error.raw_os_error(), Some(2 | 231))
                        && Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(error) => panic!("couldn't connect to {name}: {error}"),
            }
        }
    }

    /// Sends `request` and waits for its response.
    async fn call(&mut self, request: Request) -> Response {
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

/// Records who asked for the list of apps.
#[derive(Debug, Default)]
struct WhoAsked {
    clients: Mutex<Vec<Option<ClientIdentity>>>,
}

impl RequestHandler for WhoAsked {
    fn handle(&self, request: Request) -> Response {
        self.handle_from(None, request)
    }

    fn handle_from(&self, client: Option<&ClientIdentity>, request: Request) -> Response {
        if matches!(request, Request::ListInstalledApps { .. }) {
            self.clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(client.cloned());
        }
        Response::InstalledApps {
            items: Vec::new(),
            next_offset: None,
        }
    }
}

#[test]
fn the_pipe_passes_the_clients_identity_with_list_installed_apps() {
    install_log_capture();
    let name = unique_pipe_name("identity");
    let handler = Arc::new(WhoAsked::default());
    let shared: Arc<dyn RequestHandler> = handler.clone();
    let server = PipeServer::start(&name, shared).expect("the pipe server starts");

    block_on(async {
        let mut client = Client::connect(&name).await;
        let _ = client
            .call(Request::ListInstalledApps { page: page(0, 10) })
            .await;
    });
    server.shutdown();

    let seen = handler
        .clients
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(
        seen,
        vec![Some(own_identity())],
        "the handler is told who opened the connection"
    );
}

#[test]
fn a_client_listing_through_the_pipe_sees_its_running_programs() {
    let s = sandbox("a_client_listing_through_the_pipe_sees_its_running_programs");
    let path = s.dummy(&dummy_name("pipe"));
    let _dummy = launch(&path);
    let engine = engine(&s);
    let name = unique_pipe_name("engine");
    let handler: Arc<dyn RequestHandler> = engine.clone();
    let server = PipeServer::start(&name, handler).expect("the pipe server starts");

    let first_page = block_on(async {
        let mut client = Client::connect(&name).await;
        client
            .call(Request::ListInstalledApps { page: page(0, 100) })
            .await
    });
    server.shutdown();

    let (items, _) = apps_of(first_page);
    assert!(
        entry_at(&items, &path).is_some_and(|entry| entry.running),
        "the client's running dummy is on the first page: {items:?}"
    );
}

// ---------------------------------------------------------------------------
// E7 — no user data in the logs
// ---------------------------------------------------------------------------

#[test]
fn listing_apps_logs_no_program_names_or_paths() {
    let _one = one_capture_at_a_time();
    let s = sandbox("listing_apps_logs_no_program_names_or_paths");
    let file_name = dummy_name("logged");
    let path = s.dummy(&file_name);
    let _dummy = launch(&path);
    let engine = engine(&s);

    let (apps, logs) = capture_all_logs(|| {
        let mine = own_apps(&engine);
        let _ = apps_for(&engine, None);
        mine
    });
    assert!(
        entry_at(&apps, &path).is_some(),
        "test setup: the dummy is listed"
    );
    let stem = file_name.strip_suffix(".exe").expect("an .exe");
    assert!(!logs.contains(stem), "the logs name a program:\n{logs}");
    assert!(
        !logs.contains(&path_text(&s.root)),
        "the logs hold a path:\n{logs}"
    );
}
