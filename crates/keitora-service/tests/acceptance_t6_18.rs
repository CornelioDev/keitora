// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.18, service part: before a session starts, the
//! desktop app asks which open programs it would close at once, to warn the
//! user. Test depth: critical. Everything here runs in the test's process,
//! with no `\\.\pipe\keitora`; the unsupported browsers, which need the real
//! service, are in `acceptance_t6_18_service.rs`.
//!
//! # What these tests expect
//!
//! `ServiceEngine::handle_from` answers `Request::ListAppsToClose {
//! blocklist_id }` with `Response::AppsToClose { names }`: the targets of the
//! stored blocklist that the process monitor would end a running program for
//! at the start of a session, by the monitor's own rules, for the client's
//! own processes only. The pipe server identifies the client of this request,
//! as it does for `StartSession` and `ListInstalledApps`.
//!
//! # Criteria covered
//!
//! - **S1** each running blocked program, by its target's display name as the
//!   user wrote it, once however many processes, in the blocklist's order; by
//!   file name in any letter case or by full path; nothing that isn't running
//!   or isn't blocked:
//!   `running_blocked_programs_are_listed_once_by_name_in_the_blocklists_order`.
//! - **S2** the monitor's rules: a program started through 8.3 short names is
//!   found by its long form, and a protected program is never listed:
//!   `a_program_started_through_short_names_is_listed`,
//!   `a_protected_program_is_never_listed`.
//! - **S3** only the asker's own programs, in any Windows session; an
//!   unidentified client gets `internal`:
//!   `only_the_askers_own_programs_are_listed`,
//!   `the_pipe_identifies_the_client_that_asks`.
//! - **S4** an unknown blocklist is `not_found`:
//!   `an_unknown_blocklist_is_not_found`.
//! - **S5** asking ends nothing, records nothing, publishes nothing and
//!   changes no state, at rest or in a strict session:
//!   `asking_ends_nothing_records_nothing_and_changes_no_state`.
//! - **S6** no program's name or path is logged:
//!   `asking_logs_no_program_name_or_path`.
//!
//! # Verified by review, not here
//!
//! - The rules are the monitor's, not a second copy; service accounts' and
//!   PPL processes are left out by them.
//! - The scan runs outside the engine's lock (ADR-0020); the lock is held
//!   only to read the blocklist.
//! - `internal` when the processes or the Windows directory can't be read.
//!
//! # How the tests stay safe
//!
//! No monitor runs, so nothing is ever ended. The programs are T-2.9's
//! dummies: links to this test binary, which only wait. No blocklist here has
//! a website, so no real browser of whoever runs the tests is looked for.

#![cfg(test)]
// The harness is for builds with debug assertions (T-2.9).
#![cfg(debug_assertions)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;
#[path = "acceptance_fixtures/short_names.rs"]
mod short_names;
#[path = "acceptance_fixtures/test_clock.rs"]
#[expect(dead_code, reason = "this file doesn't move the clock")]
mod test_clock;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{Event, HistoryRange, PageRequest, ProtocolError, Request, Response};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::pipe::{ClientIdentity, PipeServer, RequestHandler};
use keitora_service::store::Store;

use self::harness::{Client, Dummy, Sandbox, block_on, dummy_name, file_name};
use self::short_names::long_named_dummy;
use self::test_clock::TestClock;

/// The name of this suite's folder under Cargo's temporary folder.
const SUITE: &str = "acceptance_t6_18";

/// The id of the blocklist the tests ask about.
const WORK: &str = "work";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Everything this test binary logged, at every level, by any thread. The
/// tests look only for names of their own, so they can share it.
static LOGS: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Writes to [`LOGS`].
struct LogWriter;

impl io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        LOGS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sends every record of this binary to [`LOGS`], from before the first
/// engine exists.
fn keep_logs() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| LogWriter)
            .init();
    });
}

/// Keeps the events the engine publishes.
#[derive(Debug, Default)]
struct Published(Mutex<Vec<Event>>);

impl Published {
    fn count(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

impl EventSink for Published {
    fn publish(&self, event: Event) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

/// An engine on a fresh store in `sandbox` whose blocklist `WORK` has
/// `targets`, and the events it publishes.
fn engine(sandbox: &Sandbox, targets: Vec<Target>) -> (Arc<ServiceEngine>, Arc<Published>) {
    keep_logs();
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets,
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    let mut store = Store::open(sandbox.data()).expect("test setup: the store opens");
    store
        .put_blocklist(&blocklist)
        .expect("test setup: stores the blocklist");
    let now = UNIX_EPOCH
        .checked_add(Duration::from_secs(1_800_000_000))
        .expect("a valid time");
    let published = Arc::new(Published::default());
    let sink: Arc<dyn EventSink> = published.clone();
    let engine =
        ServiceEngine::new(store, TestClock::new(now).shared(), sink).expect("the engine starts");
    (Arc::new(engine), published)
}

/// An app target named `name`, matched by the file name `exe`.
fn by_name(name: &str, exe: &str) -> Target {
    Target::App {
        name: name.to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some(exe.to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// An app target named `name`, matched by the full path `path`.
fn by_path(name: &str, path: &str) -> Target {
    Target::App {
        name: name.to_owned(),
        ids: AppIdentifiers {
            windows_path: Some(path.to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// `path` as a blocklist holds it.
fn text(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

/// The dummy `folder\<exe>` in `sandbox`.
fn dummy_in(sandbox: &Sandbox, folder: &str, exe: &str) -> PathBuf {
    let bin = sandbox.data().with_file_name("bin");
    std::fs::create_dir_all(bin.join(folder)).expect("creates a folder");
    sandbox.dummy(&format!("{folder}\\{exe}"))
}

/// Who runs this test.
fn own_identity() -> ClientIdentity {
    ClientIdentity::of_current_process().expect("the test's own identity")
}

fn list_apps_to_close() -> Request {
    Request::ListAppsToClose {
        blocklist_id: WORK.to_owned(),
    }
}

/// What `client` is answered about `WORK`.
fn ask_as(engine: &ServiceEngine, client: Option<&ClientIdentity>) -> Response {
    engine.handle_from(client, list_apps_to_close())
}

/// The answer that lists `names`.
fn apps(names: &[&str]) -> Response {
    Response::AppsToClose {
        names: names.iter().map(|&name| name.to_owned()).collect(),
    }
}

fn error(error: ProtocolError) -> Response {
    Response::Error { error }
}

// ---------------------------------------------------------------------------
// S1 and S2: which programs
// ---------------------------------------------------------------------------

#[test]
fn running_blocked_programs_are_listed_once_by_name_in_the_blocklists_order() {
    let sandbox = Sandbox::new(SUITE, "listed_once_in_order");
    let game = sandbox.dummy(&dummy_name("t618-game"));
    let game_helper = sandbox.dummy(&dummy_name("t618-helper"));
    let editor_exe = dummy_name("t618-editor");
    let editor = dummy_in(&sandbox, "editor", &editor_exe);
    let other_editor = dummy_in(&sandbox, "other", &editor_exe);
    let allowed = sandbox.dummy(&dummy_name("t618-allowed"));
    let (engine, _) = engine(
        &sandbox,
        vec![
            by_name("Zeta: el juego", &file_name(&game).to_uppercase()),
            by_name("Never started", &dummy_name("t618-never")),
            by_name("Zeta: el juego", &file_name(&game_helper)),
            // The same file name as the running editor, in another folder.
            by_path("Other editor", text(&other_editor)),
            by_path("A text editor", text(&editor)),
        ],
    );
    let asker = own_identity();
    assert_eq!(
        ask_as(&engine, Some(&asker)),
        apps(&[]),
        "nothing on the blocklist is open yet"
    );

    // Started in another order than the blocklist's, one of them twice.
    let _running = [&editor, &allowed, &game_helper, &game, &game].map(|path| Dummy::launch(path));

    assert_eq!(
        ask_as(&engine, Some(&asker)),
        apps(&["Zeta: el juego", "A text editor"])
    );
}

#[test]
fn a_program_started_through_short_names_is_listed() {
    let sandbox = Sandbox::new(SUITE, "short_names");
    let by_file_name = dummy_name("t618-short-names-by-file-name");
    let named = long_named_dummy("t6-18-name", &by_file_name);
    let placed = long_named_dummy("t6-18-path", &dummy_name("t618-short-names-by-path"));
    let (engine, _) = engine(
        &sandbox,
        vec![
            by_name("By file name", &by_file_name),
            by_path("By path", &placed.long),
        ],
    );

    let _running = [&named.short, &placed.short].map(|short| Dummy::launch(Path::new(short)));

    assert_eq!(
        ask_as(&engine, Some(&own_identity())),
        apps(&["By file name", "By path"])
    );
}

#[test]
fn a_protected_program_is_never_listed() {
    // In this process the service's own program, which is protected by its
    // path, is this test binary, and it is running.
    let own = std::env::current_exe().expect("this test binary's path");
    let sandbox = Sandbox::new(SUITE, "protected");
    let (engine, _) = engine(
        &sandbox,
        vec![
            by_name("Explorer", "explorer.exe"),
            by_name("Keitora", &file_name(&own)),
        ],
    );
    let asker = own_identity();
    assert_eq!(ask_as(&engine, Some(&asker)), apps(&[]));

    // The same file name elsewhere isn't protected, so the target works.
    let _elsewhere = Dummy::launch(&sandbox.dummy(&file_name(&own)));
    assert_eq!(ask_as(&engine, Some(&asker)), apps(&["Keitora"]));
}

// ---------------------------------------------------------------------------
// S3: whose programs
// ---------------------------------------------------------------------------

#[test]
fn only_the_askers_own_programs_are_listed() {
    let sandbox = Sandbox::new(SUITE, "own_programs");
    let game = sandbox.dummy(&dummy_name("t618-own"));
    let (engine, _) = engine(&sandbox, vec![by_name("Game", &file_name(&game))]);
    let _running = Dummy::launch(&game);
    let asker = own_identity();

    let another_user = ClientIdentity {
        sid: "S-1-5-21-618-618-618-1001".to_owned(),
        ..asker.clone()
    };
    assert_eq!(
        ask_as(&engine, Some(&another_user)),
        apps(&[]),
        "another user never learns what this one has open"
    );
    let elsewhere = ClientIdentity {
        session_id: asker.session_id.checked_add(1).expect("a session id"),
        ..asker.clone()
    };
    assert_eq!(
        ask_as(&engine, Some(&elsewhere)),
        apps(&["Game"]),
        "a session ends its starter's programs in every Windows session"
    );
    assert_eq!(
        ask_as(&engine, None),
        error(ProtocolError::Internal),
        "a client that couldn't be identified gets no one's programs"
    );
}

#[test]
fn the_pipe_identifies_the_client_that_asks() {
    let sandbox = Sandbox::new(SUITE, "pipe_identity");
    let game = sandbox.dummy(&dummy_name("t618-pipe"));
    let (engine, _) = engine(&sandbox, vec![by_name("Game", &file_name(&game))]);
    let _running = Dummy::launch(&game);
    let name = format!(r"\\.\pipe\keitora-t6-18-{}", std::process::id());
    let server = PipeServer::start(&name, engine).expect("the pipe server starts");

    let answer = block_on(async {
        let mut client = Client::connect_to(&name).await;
        client.call(list_apps_to_close()).await
    });
    server.shutdown();

    assert_eq!(answer, apps(&["Game"]));
}

// ---------------------------------------------------------------------------
// S4: errors
// ---------------------------------------------------------------------------

#[test]
fn an_unknown_blocklist_is_not_found() {
    let sandbox = Sandbox::new(SUITE, "unknown");
    let (engine, _) = engine(&sandbox, Vec::new());
    assert_eq!(
        engine.handle_from(
            Some(&own_identity()),
            Request::ListAppsToClose {
                blocklist_id: "gone".to_owned(),
            },
        ),
        error(ProtocolError::NotFound)
    );
    assert_eq!(
        ask_as(&engine, Some(&own_identity())),
        apps(&[]),
        "a blocklist with no targets closes nothing"
    );
}

// ---------------------------------------------------------------------------
// S5 and S6: no side effect
// ---------------------------------------------------------------------------

#[test]
fn asking_ends_nothing_records_nothing_and_changes_no_state() {
    let sandbox = Sandbox::new(SUITE, "no_side_effect");
    let game = sandbox.dummy(&dummy_name("t618-untouched"));
    let (engine, published) = engine(&sandbox, vec![by_name("Game", &file_name(&game))]);
    let mut running = Dummy::launch(&game);
    let asker = own_identity();
    let page = PageRequest::new(0, 100).expect("a valid page");
    let everything = || {
        [
            Request::GetState,
            Request::GetBlockEvents { page },
            Request::GetHistory {
                range: HistoryRange::Month,
                page,
            },
        ]
        .map(|request| engine.handle_from(Some(&asker), request))
    };

    // The test's clock doesn't move, so an unchanged state is equal.
    for strict in [false, true] {
        if strict {
            assert_eq!(
                engine.handle_from(
                    Some(&asker),
                    Request::StartSession {
                        blocklist_id: WORK.to_owned(),
                        preset: PomodoroPreset::default(),
                        lock: LockKind::UntilTimerEnds,
                    },
                ),
                Response::Ok
            );
        }
        let before = (everything(), published.count());
        assert_eq!(ask_as(&engine, Some(&asker)), apps(&["Game"]));
        assert_eq!(
            (everything(), published.count()),
            before,
            "in a strict session: {strict}"
        );
    }
    running.assert_left_running("a program the service was only asked about");
}

#[test]
fn asking_logs_no_program_name_or_path() {
    let sandbox = Sandbox::new(SUITE, "logs");
    let game = sandbox.dummy(&dummy_name("t618-unlogged"));
    let (engine, _) = engine(
        &sandbox,
        vec![by_name("zq-t618-display-name", &file_name(&game))],
    );
    let _running = Dummy::launch(&game);

    assert_eq!(
        ask_as(&engine, Some(&own_identity())),
        apps(&["zq-t618-display-name"])
    );
    assert_eq!(ask_as(&engine, None), error(ProtocolError::Internal));

    tracing::trace!("zq-t618-capture-check");
    let logs = {
        let logs = LOGS.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&logs).into_owned()
    };
    assert!(
        logs.contains("zq-t618-capture-check"),
        "the logs are captured"
    );
    for private in ["zq-t618-display-name", "t618-unlogged"] {
        assert!(!logs.contains(private), "{private} is in the logs");
    }
}
