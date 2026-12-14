// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.7: restore after reboot. The service reloads the
//! stored snapshot and resumes the session, strict ones included, with
//! correct timing, its blocklist and its starter; and it never turns a
//! snapshot it can't use into "no session".
//!
//! This file tests the service engine in the test process. What the running
//! service does with a store it can't open, and enforcement by the real
//! process monitor after a restart, are in `acceptance_t2_7_service.rs`.
//!
//! # The API these tests expect
//!
//! No new public item. They use what T-2.2, T-2.5 and T-2.6 defined:
//!
//! - `ServiceEngine::new(store, clock, events)` **restores** the snapshot
//!   stored in `store` (it no longer creates an idle engine over it), before
//!   it returns, so the first request any client can send already sees the
//!   restored session. A restart is simulated by dropping the engine and
//!   creating a new one on a new `Store::open` of the same folder, with a
//!   new test clock. `ServiceEngine::checkpoint` is what the service calls
//!   when it stops; a crash drops the engine without it.
//! - `RequestHandler::handle_from(Some(&ClientIdentity { sid, session_id }),
//!   StartSession { .. })` starts a session as the pipe server does, bound to
//!   that client (ADR-0018). The tests use made-up SIDs: no process monitor
//!   runs in this file.
//! - `ServiceEngine::enforcement().blocking_at(clock)` tells what the
//!   process monitor enforces: `Blocking::blocklist()` and
//!   `Blocking::owner().sid`.
//! - `Store::load_snapshot`, `Store::load_bound_snapshot` (its
//!   `blocklist_id` field), `Store::save_snapshot`, `Store::delete_blocklist`
//!   to prepare or read a store between two runs of the engine.
//!
//! # Decisions taken for this task (standing authorization)
//!
//! - **Timing (ADR-0010, ADR-0011).** A restored session continues from
//!   exactly the active time its snapshot holds: the phase, the cycle, the
//!   remaining time and whether it is paused are what they were at the last
//!   saved snapshot. Time while the service was stopped, asleep or the
//!   machine off is never credited, whatever the wall clock or the new
//!   clock's monotonic reading say. After a crash a session resumes from its
//!   last checkpoint: up to `CHECKPOINT_INTERVAL` longer, never shorter. A
//!   paused session stays paused. Every lock resumes: `UntilTimerEnds`,
//!   `RandomText` and unlocked.
//! - **The starter is persisted (ADR-0018 left it in memory).** The SID of
//!   the client that started the session is saved with every snapshot of
//!   the session, in the same row and write as the engine state and the
//!   blocklist id (ADR-0013's slot), as its text form, and a restored session
//!   is enforced for that SID. The Terminal Services session id needn't be
//!   kept (enforcement doesn't use it).
//! - **The blocklist is reloaded** from the store by the bound id, and
//!   enforced as stored.
//! - **A strict snapshot whose blocklist can't be used** (no id in the
//!   snapshot, an id with no stored blocklist, or a stored blocklist that
//!   fails validation) is restored as the strict session it is: it refuses
//!   stop, pause, skip, a new start and every blocklist edit until its timer
//!   ends, like any strict session. It never becomes idle and never "no
//!   blocklist". **What it enforces (fail closed):** every stored blocklist
//!   that passes validation, together, for the stored starter; with none
//!   left, nothing can be enforced, but it stays strict. The failure is
//!   logged at `WARN` or `ERROR`, without the blocklists' names or targets.
//!   A snapshot without a blocklist id was written by `Store::save_snapshot`
//!   or a build before T-2.5, and has no starter either: what it enforces is
//!   not tested (no SID can be guessed without ending another user's
//!   processes, #10); that it stays strict is.
//! - **`RandomText`.** The text is never stored. A restored `RandomText`
//!   session gets a new text from the secure random source, so the text
//!   before the restart no longer stops it, and two restores of the same
//!   snapshot get different texts. It still needs a text to stop.
//! - **A snapshot that can't be read** (`StoreError` from
//!   `Store::load_snapshot`/`load_bound_snapshot`: damaged JSON, too long)
//!   never gives an engine: `ServiceEngine::new` fails, as in T-2.5, and the
//!   stored value is left as it is. The running service then keeps the pipe
//!   and answers `internal` (`acceptance_t2_7_service.rs`).
//! - **A snapshot that reads but fails `Engine::restore`** (`RestoreError`:
//!   a paused strict session, a strict session counting from a cycle after
//!   the first, a first cycle out of range, an invalid lock, a session that
//!   had already ended) can only come from a changed or damaged file, and
//!   whoever can write the file could as well write an idle snapshot. So the
//!   error is logged at `WARN` or `ERROR`, without user data, and the engine
//!   starts idle; creating it and its idle ticks and checkpoints never
//!   overwrite the stored value (as in T-2.5), which a new session replaces.
//! - **A store that can't be written** (a full disk at boot, #48) still
//!   restores its session; saves fail, are logged and retried (T-2.5).
//!
//! # How tests reach states the service never writes
//!
//! As in T-2.2, by editing the stored text with SQL `replace` on every
//! column of every table, keeping each value's length (the snapshot's slot
//! is padded to a fixed length). The snapshot's JSON is ADR-0011's contract,
//! written compactly by `serde_json`: `"first_cycle":1,`, `"paused":false`,
//! `"active":{"secs":100,…}`, `"len":8}`.
//!
//! # Criteria covered
//!
//! - **RS1** — a running session resumes with correct timing; time while the
//!   service was down doesn't count; the schedule goes on to its end:
//!   `a_strict_session_resumes_after_a_restart_with_the_active_time_it_had`,
//!   `after_a_crash_a_session_resumes_from_its_last_checkpoint_never_shorter`,
//!   `a_restored_session_in_a_break_continues_its_schedule`,
//!   `an_unlocked_session_that_skipped_a_break_resumes_in_its_cycle`,
//!   `a_restored_session_runs_to_its_end_and_is_recorded_once`,
//!   `a_restored_session_is_checkpointed_again_bound_to_its_blocklist`.
//! - **RS2** — a paused session stays paused:
//!   `a_paused_session_stays_paused_after_a_restart`.
//! - **RS3** — the blocklist and the starter's SID are restored and
//!   enforced; the SID is saved in the snapshot's row, and survives later
//!   restarts:
//!   `a_restored_session_enforces_its_blocklist_for_its_starter`,
//!   `the_snapshot_row_holds_the_starters_sid`,
//!   `the_starter_survives_a_second_restart`,
//!   `the_bound_snapshot_with_the_longest_sid_fits_its_slot_and_restores`.
//! - **RS4** (#49) — a strict snapshot whose blocklist can't be used stays
//!   strict and fails closed:
//!   `a_strict_snapshot_whose_blocklist_was_deleted_stays_strict_and_blocks_every_stored_list`,
//!   `a_strict_snapshot_whose_blocklist_fails_validation_stays_strict_and_blocks_every_valid_list`,
//!   `a_strict_snapshot_whose_blocklist_is_gone_with_no_other_list_stays_strict`,
//!   `a_strict_snapshot_without_a_blocklist_id_stays_strict`.
//! - **RS5** — a restored `RandomText` session gets a new text:
//!   `a_restored_random_text_session_still_needs_its_text_to_stop`,
//!   `a_restored_random_text_session_gets_a_new_text_and_the_old_one_no_longer_stops_it`,
//!   `the_random_text_is_never_stored`.
//! - **RS6** — a snapshot that can't be read fails closed; each
//!   `RestoreError` is logged without user data:
//!   `a_snapshot_that_cant_be_read_never_gives_an_idle_engine`,
//!   `each_restore_error_is_logged_without_user_data_and_the_engine_starts_idle`.
//! - **RS7** (#48, the restart side) — with writes failing after the start,
//!   the session goes on and a restart restores it from the first snapshot;
//!   a store that can't be written at boot still restores its session:
//!   `with_writes_failing_after_the_start_a_restart_restores_the_first_snapshot`,
//!   `a_strict_session_is_restored_from_a_store_that_cant_be_written`.
//! - Harness check, no criterion: `log_capture_sees_this_threads_events`.
//!
//! # Verified by review, not here
//!
//! - `ServiceEngine::new` restores with `Engine::restore`, the only way from
//!   stored data to an engine (ADR-0011); the core engine is never built by
//!   other means.
//! - The service creates the engine, restored, before it serves the pipe
//!   (tested end to end in `acceptance_t2_7_service.rs` as far as a client
//!   can see).
//! - An ADR (or an addendum to ADR-0011/ADR-0017) records what a restore
//!   does with each failure, as decided above, and the threat model's row
//!   "Restart the service to drop the session's owner" is updated.
//! - Logs never hold the `RandomText` text, the SID beyond what an error
//!   needs, or blocklists.

#![cfg(test)]

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use keitora_core::clock::Clock;
use keitora_core::engine::{Engine, EngineState, LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, SitePattern, Target};
use keitora_ipc::{
    Event, HistoryRange, LockReason, Outcome, PageRequest, Phase, ProtocolError, Request, Response,
    SessionState, ValidatedBlocklist, ValidationKind,
};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::pipe::{ClientIdentity, RequestHandler as _};
use keitora_service::store::{DB_FILE_NAME, MAX_SNAPSHOT_BYTES, Store};
use rusqlite::{Connection, OpenFlags};

use self::fake::TestClock;

/// The id of the blocklist most tests start a session with.
const WORK: &str = "work";

/// Text only a snapshot with a session contains (as in T-2.2 and T-2.5).
const SNAPSHOT_MARKER: &str = "\"first_cycle\"";

/// The made-up SID of the client that starts most sessions here.
const STARTER_SID: &str = "S-1-5-21-7001-7002-7003-1007";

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

    use keitora_core::clock::{Clock, FakeClock, MonotonicInstant};

    /// A clock the test moves by hand. Clones share the same time.
    #[derive(Debug, Clone)]
    pub(super) struct TestClock(FakeClock);

    impl TestClock {
        /// A clock whose wall reading is `wall` and whose monotonic reading
        /// is at its origin.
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

    impl Clock for TestClock {
        fn monotonic(&self) -> MonotonicInstant {
            self.0.monotonic()
        }

        fn wall(&self) -> SystemTime {
            self.0.wall()
        }
    }
}

// ---------------------------------------------------------------------------
// Folders and the raw database
// ---------------------------------------------------------------------------

/// A fresh, empty data folder for one test, named after it, under Cargo's
/// temporary folder for integration tests.
fn data_dir(test_name: &str) -> PathBuf {
    // Before any code under test can log (see `install_log_capture`).
    install_log_capture();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_7")
        .join(test_name);
    let dir = root.join("data");
    // A run that failed may have left the file read-only.
    let _ = clear_read_only(&dir.join(DB_FILE_NAME));
    match fs::remove_dir_all(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("couldn't clear the sandbox {}: {error}", root.display()),
    }
    fs::create_dir_all(&dir).expect("couldn't create the sandbox");
    dir
}

/// A copy of every file directly in `from`, in a new folder `to`.
fn copy_dir(from: &Path, to: &Path) {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to).expect("creates the copy's folder");
    for entry in fs::read_dir(from).expect("lists the data folder") {
        let entry = entry.expect("reads a folder entry");
        if entry.file_type().expect("reads a file type").is_file() {
            fs::copy(entry.path(), to.join(entry.file_name())).expect("copies a file");
        }
    }
}

/// The database file in `dir`.
fn db_path(dir: &Path) -> PathBuf {
    dir.join(DB_FILE_NAME)
}

/// Clears the read-only attribute of `path`.
#[expect(
    clippy::permissions_set_readonly_false,
    reason = "Windows only: this clears the read-only attribute, it doesn't make the file world-writable"
)]
fn clear_read_only(path: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

/// Keeps a file read-only until dropped.
struct ReadOnly(PathBuf);

impl ReadOnly {
    fn set(path: PathBuf) -> Self {
        let mut permissions = fs::metadata(&path)
            .expect("reads the file's attributes")
            .permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).expect("makes the file read-only");
        Self(path)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        // Never panic in `drop`: the sandbox is cleared on the next run.
        let _ = clear_read_only(&self.0);
    }
}

/// Holds SQLite's write lock on the database in `dir` until dropped, so that
/// every write of another connection fails with `SQLITE_BUSY` once its busy
/// timeout runs out. Reads still work.
struct WriteLock(Connection);

impl WriteLock {
    fn hold(dir: &Path) -> Self {
        let connection =
            Connection::open_with_flags(db_path(dir), OpenFlags::SQLITE_OPEN_READ_WRITE)
                .expect("opens the database directly");
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .expect("takes the write lock");
        Self(connection)
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = self.0.execute_batch("ROLLBACK");
    }
}

/// An SQL identifier, quoted.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Every `(table, column)` of the tables in the database.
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

/// Every row, as the text of each of its columns, of any table in which
/// some column contains `marker`.
fn rows_containing(dir: &Path, marker: &str) -> Vec<Vec<String>> {
    let connection = Connection::open_with_flags(db_path(dir), OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("opens the database directly");
    let mut found = Vec::new();
    for (table, column) in columns(&connection) {
        let sql = format!(
            "SELECT * FROM {table} WHERE instr(CAST({column} AS BLOB), CAST(?1 AS BLOB)) > 0",
            column = quoted(&column),
            table = quoted(&table),
        );
        let mut query = connection
            .prepare(&sql)
            .expect("couldn't search the database");
        let width = query.column_count();
        let rows: Vec<Vec<String>> = query
            .query_map([marker], |row| {
                let mut values = Vec::new();
                for index in 0..width {
                    let value: rusqlite::types::Value = row.get(index)?;
                    values.push(match value {
                        rusqlite::types::Value::Text(text) => text,
                        rusqlite::types::Value::Blob(bytes) => {
                            String::from_utf8_lossy(&bytes).into_owned()
                        }
                        rusqlite::types::Value::Integer(number) => number.to_string(),
                        rusqlite::types::Value::Real(number) => number.to_string(),
                        rusqlite::types::Value::Null => String::new(),
                    });
                }
                Ok(values)
            })
            .expect("couldn't search the database")
            .collect::<Result<_, _>>()
            .expect("couldn't read a row");
        found.extend(rows);
    }
    found
}

/// The one row that holds the snapshot of a session. Fails the test unless
/// exactly one row does.
fn snapshot_row(dir: &Path) -> Vec<String> {
    let mut rows = rows_containing(dir, SNAPSHOT_MARKER);
    assert_eq!(
        rows.len(),
        1,
        "expected one stored row with a session's snapshot, found {rows:?}"
    );
    rows.pop().expect("one row")
}

/// The one stored value that holds the snapshot of a session, padding
/// included.
fn snapshot_slot(dir: &Path) -> String {
    let row = snapshot_row(dir);
    let values: Vec<&String> = row
        .iter()
        .filter(|value| value.contains(SNAPSHOT_MARKER))
        .collect();
    assert_eq!(values.len(), 1, "one value holds the snapshot: {row:?}");
    values.first().map(|value| (*value).clone()).expect("one")
}

/// The raw stored value of the snapshot, whatever it holds, or `None` if
/// none was ever saved: the value of the only row of the table whose rows
/// contain `"session"`.
fn raw_snapshot(dir: &Path) -> Option<String> {
    let rows = rows_containing(dir, "\"session\"");
    assert!(rows.len() <= 1, "more than one snapshot row: {rows:?}");
    rows.first().map(|row| row.join("\u{1f}"))
}

/// Replaces `from` with `to` inside every stored value that contains it, in
/// every column of every table, keeping each value's type. Fails the test if
/// no value contained `from`.
fn replace_stored_text(dir: &Path, from: &str, to: &str) {
    let connection = Connection::open_with_flags(db_path(dir), OpenFlags::SQLITE_OPEN_READ_WRITE)
        .expect("couldn't open the database file directly");
    connection
        .execute_batch("PRAGMA ignore_check_constraints = ON;")
        .expect("couldn't turn off CHECK constraints");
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
    assert!(
        changed > 0,
        "test setup: no stored value contains {from:?}; the snapshot must be ADR-0011's compact JSON"
    );
}

// ---------------------------------------------------------------------------
// Sample data
// ---------------------------------------------------------------------------

/// The wall time the first run's clock starts at (2027-01-15T08:00:00Z).
fn wall_start() -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(1_800_000_000))
        .expect("a valid wall time")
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

/// An app target matched by its executable's name.
fn app(exe: &str) -> Target {
    Target::App {
        name: exe.to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some(exe.to_owned()),
            ..AppIdentifiers::default()
        },
    }
}

/// A site target.
fn site(pattern: &str) -> Target {
    Target::Site {
        pattern: SitePattern::new(pattern),
    }
}

/// A valid blocklist.
fn list(id: &str, name: &str, color: &str, targets: Vec<Target>) -> Blocklist {
    let blocklist = Blocklist {
        id: id.to_owned(),
        name: name.to_owned(),
        color: color.to_owned(),
        targets,
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

/// The blocklist `WORK`: a site and an app, with names no log may hold.
fn work_list() -> Blocklist {
    list(
        WORK,
        "Zq Work Name 2727",
        "#13579b",
        vec![
            site("zq-work-site-2727.example"),
            app("zq-work-app-2727.exe"),
        ],
    )
}

/// A second blocklist.
fn other_a() -> Blocklist {
    list(
        "other-a",
        "Zq Other A 2727",
        "#336699",
        vec![site("zq-other-a-2727.example")],
    )
}

/// A third blocklist.
fn other_b() -> Blocklist {
    list(
        "other-b",
        "Zq Other B 2727",
        "#336699",
        vec![app("zq-other-b-2727.exe")],
    )
}

/// Text that names or targets of `lists` contain, which no log may hold.
fn private_texts(lists: &[Blocklist]) -> Vec<String> {
    let mut texts = Vec::new();
    for blocklist in lists {
        texts.push(blocklist.name.clone());
        for target in &blocklist.targets {
            match target {
                Target::Site { pattern } => texts.push(pattern.as_str().to_owned()),
                Target::App { name, ids } => {
                    texts.push(name.clone());
                    texts.extend(ids.windows_exe.clone());
                }
            }
        }
    }
    texts
}

/// The client most sessions here are started by.
fn starter() -> ClientIdentity {
    ClientIdentity {
        sid: STARTER_SID.to_owned(),
        session_id: 4,
    }
}

/// What `GetState` reports for a session.
fn running(
    phase: Phase,
    cycle: u32,
    remaining_secs: u64,
    paused: bool,
    lock: LockKind,
) -> SessionState {
    SessionState {
        phase,
        cycle,
        remaining_ms: remaining_secs.checked_mul(1000).expect("in range"),
        paused,
        lock: Some(lock),
        blocklist_id: Some(WORK.to_owned()),
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
    }
}

/// `state` with the fields T-3.4a added (the session's preset, start time
/// and remaining session time) cleared, so that this file's comparisons keep
/// checking what T-2.7 specifies; `acceptance_t3_4a.rs` checks those fields,
/// restored sessions included.
fn without_t3_4a_fields(state: SessionState) -> SessionState {
    SessionState {
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
        ..state
    }
}

/// The snapshot `keitora-core`'s own engine takes after `steps`.
fn expected(steps: impl FnOnce(&mut Engine, &TestClock)) -> EngineState {
    let clock = TestClock::new(wall_start());
    let mut engine = Engine::new();
    steps(&mut engine, &clock);
    engine.snapshot(&clock)
}

/// The refusal of a strict session.
fn strict_locked() -> Response {
    Response::Error {
        error: ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        },
    }
}

/// A page request.
fn page(offset: u32, limit: u32) -> PageRequest {
    PageRequest::new(offset, limit).expect("test setup: a valid page")
}

// ---------------------------------------------------------------------------
// The service engine across restarts
// ---------------------------------------------------------------------------

/// Records every event the engine publishes.
#[derive(Debug, Default)]
struct Recorder {
    events: Mutex<Vec<Event>>,
}

impl Recorder {
    /// The events published since the last call, in order, their states
    /// without the fields T-3.4a added (see [`without_t3_4a_fields`]).
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
            .into_iter()
            .map(|event| match event {
                Event::StateChanged { state } => Event::StateChanged {
                    state: without_t3_4a_fields(state),
                },
                other => other,
            })
            .collect()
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

/// One run of the service engine on the store in `dir`.
struct Run {
    dir: PathBuf,
    clock: TestClock,
    events: Arc<Recorder>,
    engine: ServiceEngine,
}

/// Puts `WORK` and `extra` in a fresh store for `test_name`, and returns
/// its folder.
fn fresh_store(test_name: &str, extra: &[Blocklist]) -> PathBuf {
    let dir = data_dir(test_name);
    let mut store = Store::open(&dir).expect("test setup: the store opens");
    store
        .put_blocklist(&work_list())
        .expect("test setup: stores a blocklist");
    for blocklist in extra {
        store
            .put_blocklist(blocklist)
            .expect("test setup: stores a blocklist");
    }
    dir
}

/// The engine on the store in `dir`, on `clock`.
fn try_boot(dir: &Path, clock: TestClock) -> Result<Run, String> {
    let store = Store::open(dir).expect("the store opens");
    let events = Arc::new(Recorder::default());
    let sink: Arc<dyn EventSink> = events.clone();
    match ServiceEngine::new(store, clock.shared(), sink) {
        Ok(engine) => Ok(Run {
            dir: dir.to_path_buf(),
            clock,
            events,
            engine,
        }),
        Err(error) => Err(format!("{error:?}")),
    }
}

/// The first run of the engine on a fresh store holding `WORK` and `extra`.
fn first_run(test_name: &str, extra: &[Blocklist]) -> Run {
    let dir = fresh_store(test_name, extra);
    try_boot(&dir, TestClock::new(wall_start())).expect("the engine starts")
}

/// A clock for a later run: its wall reading is five hours after the first
/// run's, and its monotonic reading two hours past its own origin, so that
/// neither has anything to do with the first run's readings.
fn later_clock() -> TestClock {
    let clock = TestClock::new(
        wall_start()
            .checked_add(Duration::from_secs(5 * 60 * MIN))
            .expect("a valid wall time"),
    );
    clock.advance(Duration::from_secs(2 * 60 * MIN));
    clock
}

/// The engine started again on the store in `dir`, as after a reboot.
fn reboot(dir: &Path) -> Run {
    try_boot(dir, later_clock()).expect("the engine starts again on its store")
}

impl Run {
    /// Stops this run as the service does: one last checkpoint, then the
    /// engine is dropped. Returns the data folder.
    fn shut_down(self) -> PathBuf {
        self.engine.checkpoint();
        self.dir
    }

    /// Drops this run without a last checkpoint, as a crash or a power cut
    /// would. Returns the data folder.
    fn crash(self) -> PathBuf {
        self.dir
    }

    /// The engine's answer to `request`, sent by the process itself.
    fn call(&self, request: Request) -> Response {
        self.engine.handle(request)
    }

    /// Fails the test unless `request` is answered `Ok`.
    fn ok(&self, request: Request) {
        let what = format!("{request:?}");
        assert_eq!(self.call(request), Response::Ok, "{what} should succeed");
    }

    /// Starts a session on `WORK` as [`starter`], through the pipe's path.
    fn start(&self, preset: PomodoroPreset, lock: LockKind) {
        self.start_as(&starter(), WORK, preset, lock);
    }

    /// Starts a session on `blocklist_id` as `client`.
    fn start_as(
        &self,
        client: &ClientIdentity,
        blocklist_id: &str,
        preset: PomodoroPreset,
        lock: LockKind,
    ) {
        assert_eq!(
            self.engine.handle_from(
                Some(client),
                Request::StartSession {
                    blocklist_id: blocklist_id.to_owned(),
                    preset,
                    lock,
                }
            ),
            Response::Ok,
            "test setup: the session starts"
        );
    }

    /// The state `GetState` reports, without the fields T-3.4a added (see
    /// [`without_t3_4a_fields`]).
    fn state(&self) -> SessionState {
        match self.call(Request::GetState) {
            Response::State { state } => without_t3_4a_fields(state),
            other => panic!("GetState should answer State, got {other:?}"),
        }
    }

    /// Lets `secs` seconds pass on this run's clock.
    fn advance_secs(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
    }

    /// What the process monitor would enforce now: the blocklist and the
    /// owner's SID.
    fn enforced(&self) -> Option<(Blocklist, String)> {
        let enforcement = self.engine.enforcement();
        let clock: &(dyn Clock + Send + Sync) = &self.clock;
        enforcement.blocking_at(clock).map(|blocking| {
            (
                blocking.blocklist().as_ref().clone(),
                blocking.owner().sid.clone(),
            )
        })
    }

    /// The engine state the store on disk holds, read by a second store.
    fn stored(&self) -> Option<EngineState> {
        stored_state(&self.dir)
    }

    /// The history, as `GetHistory` reports it.
    fn history(&self) -> Vec<keitora_ipc::HistoryEntry> {
        match self.call(Request::GetHistory {
            range: HistoryRange::All,
            page: page(0, 100),
        }) {
            Response::History { items, .. } => items,
            other => panic!("GetHistory should answer History, got {other:?}"),
        }
    }
}

/// The engine state stored in `dir`, read by a new store.
fn stored_state(dir: &Path) -> Option<EngineState> {
    Store::open(dir)
        .expect("the store opens a second time")
        .load_snapshot()
        .expect("the stored snapshot reads")
}

/// The blocklist id stored with the snapshot in `dir`.
fn stored_binding(dir: &Path) -> Option<String> {
    Store::open(dir)
        .expect("the store opens a second time")
        .load_bound_snapshot()
        .expect("the stored snapshot reads")
        .and_then(|bound| bound.blocklist_id)
}

/// Fails the test unless `run` refuses, as a strict session, everything
/// that would stop, shorten or replace it or edit any blocklist, and leaves
/// it as it was.
fn assert_refuses_as_strict(run: &Run, what: &str) {
    let before = run.state();
    let new_list = list(
        "zq-new-2727",
        "Zq New 2727",
        "#336699",
        vec![site("zq-new-2727.example")],
    );
    let mut edited_work = work_list();
    edited_work.targets.clear();
    edited_work.targets.push(site("zq-edited-2727.example"));
    for request in [
        Request::StopSession { text: None },
        Request::StopSession {
            text: Some("anything".to_owned()),
        },
        Request::PauseSession,
        Request::StartSession {
            blocklist_id: "other-a".to_owned(),
            preset: preset(1, 1, 1, 1),
            lock: LockKind::None,
        },
        Request::StartSession {
            blocklist_id: WORK.to_owned(),
            preset: preset(1, 1, 1, 1),
            lock: LockKind::None,
        },
        Request::UpsertBlocklist {
            blocklist: ValidatedBlocklist::new(new_list.clone()).expect("valid"),
        },
        Request::UpsertBlocklist {
            blocklist: ValidatedBlocklist::new(edited_work.clone()).expect("valid"),
        },
        Request::DeleteBlocklist {
            id: WORK.to_owned(),
        },
        Request::DeleteBlocklist {
            id: "other-a".to_owned(),
        },
    ] {
        let request_text = format!("{request:?}");
        assert_eq!(
            run.call(request),
            strict_locked(),
            "{what}: {request_text} must be refused as strict"
        );
    }
    assert_eq!(run.state(), before, "{what}: a refusal changed the session");
}

// ---------------------------------------------------------------------------
// Logs
// ---------------------------------------------------------------------------

/// Where captured log lines are written.
#[derive(Debug, Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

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
    /// The buffer [`capture_logs`] is filling on this thread, if any.
    static CAPTURE: RefCell<Option<LogBuffer>> = const { RefCell::new(None) };
}

/// Writes each record to the capture buffer of the thread that logged it,
/// or nowhere if that thread isn't capturing.
#[derive(Debug)]
struct ThisThreadsCapture;

impl io::Write for ThisThreadsCapture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match CAPTURE.with_borrow(Clone::clone) {
            Some(mut buffer) => io::Write::write(&mut buffer, bytes),
            None => Ok(bytes.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Installs, once per test binary, one global subscriber that formats every
/// record, at every level, into [`ThisThreadsCapture`] (the pattern of
/// T-2.5, PR #153: a subscriber per test, with `with_default`, races with
/// `tracing`'s per-callsite interest cache).
fn install_log_capture() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| ThisThreadsCapture)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber is set in this test binary");
    });
}

/// Runs `action` with every `tracing` event of this thread written to a
/// buffer, and returns its result and the text logged.
fn capture_logs<T>(action: impl FnOnce() -> T) -> (T, String) {
    install_log_capture();
    let buffer = LogBuffer::default();
    let previous = CAPTURE.replace(Some(buffer.clone()));
    let result = action();
    CAPTURE.set(previous);
    let bytes = buffer
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    (result, String::from_utf8_lossy(&bytes).into_owned())
}

/// Fails the test unless `logs` hold a warning or an error, and none of
/// `private`.
fn assert_logged_without(logs: &str, private: &[String], what: &str) {
    assert!(
        logs.contains("WARN") || logs.contains("ERROR"),
        "{what} must be logged as a warning or an error:\n{logs}"
    );
    for text in private {
        assert!(
            !logs.contains(text.as_str()),
            "{what}: the logs hold user data ({text:?}):\n{logs}"
        );
    }
}

// ---------------------------------------------------------------------------
// RS1 — a running session resumes with correct timing
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_resumes_after_a_restart_with_the_active_time_it_had() {
    let first = first_run(
        "a_strict_session_resumes_after_a_restart_with_the_active_time_it_had",
        &[other_a()],
    );
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(10 * MIN);
    first.engine.tick();
    let dir = first.shut_down();

    // Five hours later by the wall clock, on a clock whose monotonic reading
    // has nothing to do with the first run's: none of that time counts.
    let second = reboot(&dir);
    assert_eq!(
        second.state(),
        running(Phase::Focus, 1, 15 * MIN, false, LockKind::UntilTimerEnds),
        "the session resumes where it was, with 15 minutes of focus left"
    );

    second.advance_secs(5 * MIN);
    second.engine.tick();
    assert_eq!(
        second.state(),
        running(Phase::Focus, 1, 10 * MIN, false, LockKind::UntilTimerEnds),
        "the restored session's time runs on the new clock"
    );
    assert_refuses_as_strict(&second, "a restored strict session");
}

#[test]
fn after_a_crash_a_session_resumes_from_its_last_checkpoint_never_shorter() {
    let first = first_run(
        "after_a_crash_a_session_resumes_from_its_last_checkpoint_never_shorter",
        &[],
    );
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(10 * MIN);
    first.engine.tick();
    // 14 more seconds run, less than a checkpoint interval, then the power
    // goes: no last checkpoint.
    first.advance_secs(14);
    first.engine.tick();
    let dir = first.crash();

    let second = reboot(&dir);
    let state = second.state();
    assert_eq!(state.phase, Phase::Focus, "{state:?}");
    assert_eq!(state.lock, Some(LockKind::UntilTimerEnds), "{state:?}");
    let ran = (15 * MIN - 14) * 1000;
    let at_checkpoint = 15 * MIN * 1000;
    assert!(
        (ran..=at_checkpoint).contains(&state.remaining_ms),
        "the session resumes from its last checkpoint, up to 14 s longer and never \
         shorter than it ran: {} ms left, expected {ran} to {at_checkpoint}",
        state.remaining_ms
    );
}

#[test]
fn a_restored_session_in_a_break_continues_its_schedule() {
    let first = first_run("a_restored_session_in_a_break_continues_its_schedule", &[]);
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(27 * MIN);
    first.engine.tick();
    let dir = first.shut_down();

    let second = reboot(&dir);
    assert_eq!(
        second.state(),
        running(
            Phase::ShortBreak,
            1,
            3 * MIN,
            false,
            LockKind::UntilTimerEnds
        )
    );
    assert_eq!(
        second.call(Request::SkipBreak),
        strict_locked(),
        "a restored strict session can't skip its break"
    );
    second.events.take();

    second.advance_secs(3 * MIN);
    second.engine.tick();
    let focus = running(Phase::Focus, 2, 25 * MIN, false, LockKind::UntilTimerEnds);
    assert_eq!(
        second.events.take(),
        vec![Event::StateChanged {
            state: focus.clone()
        }],
        "the tick that sees the next focus publishes it"
    );
    assert_eq!(second.state(), focus);
}

#[test]
fn an_unlocked_session_that_skipped_a_break_resumes_in_its_cycle() {
    let first = first_run(
        "an_unlocked_session_that_skipped_a_break_resumes_in_its_cycle",
        &[],
    );
    first.start(preset(25, 5, 15, 4), LockKind::None);
    first.advance_secs(26 * MIN);
    first.ok(Request::SkipBreak);
    first.advance_secs(3 * MIN);
    let dir = first.shut_down();

    let second = reboot(&dir);
    assert_eq!(
        second.state(),
        running(Phase::Focus, 2, 22 * MIN, false, LockKind::None)
    );
    second.ok(Request::StopSession { text: None });
    assert_eq!(
        second.state().phase,
        Phase::Idle,
        "an unlocked session stops"
    );
}

#[test]
fn a_restored_session_runs_to_its_end_and_is_recorded_once() {
    let first = first_run(
        "a_restored_session_runs_to_its_end_and_is_recorded_once",
        &[],
    );
    // 2 minutes of focus, then a 1-minute long break.
    first.start(preset(2, 1, 1, 1), LockKind::UntilTimerEnds);
    first.advance_secs(MIN);
    let dir = first.shut_down();

    let second = reboot(&dir);
    second.advance_secs(MIN);
    second.engine.tick();
    assert_eq!(
        second.state(),
        running(Phase::LongBreak, 1, MIN, false, LockKind::UntilTimerEnds)
    );
    second.events.take();

    second.advance_secs(MIN);
    second.engine.tick();
    let events = second.events.take();
    assert!(
        events.contains(&Event::SessionEnded {
            outcome: Outcome::Completed
        }),
        "the restored session's end is published: {events:?}"
    );
    assert_eq!(second.state().phase, Phase::Idle);
    second.engine.tick();
    assert!(second.events.take().is_empty(), "the end is published once");

    let history = second.history();
    assert_eq!(history.len(), 1, "one entry: {history:?}");
    let entry = history.first().expect("one entry");
    assert_eq!(entry.outcome, Outcome::Completed, "{entry:?}");
    assert_eq!(entry.blocklist_id, WORK, "{entry:?}");
    assert_eq!(entry.lock, LockKind::UntilTimerEnds, "{entry:?}");
    assert_eq!(entry.preset, preset(2, 1, 1, 1), "{entry:?}");
    assert_eq!(entry.focus_ms, 2 * MIN * 1000, "{entry:?}");
    assert_eq!(
        second.stored().map(|state| state.is_idle()),
        Some(true),
        "the end is saved as the idle snapshot"
    );

    // Once it ended, everything is allowed again.
    second.ok(Request::DeleteBlocklist {
        id: WORK.to_owned(),
    });
}

#[test]
fn a_restored_session_is_checkpointed_again_bound_to_its_blocklist() {
    let first = first_run(
        "a_restored_session_is_checkpointed_again_bound_to_its_blocklist",
        &[],
    );
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(10 * MIN);
    let dir = first.shut_down();

    let second = reboot(&dir);
    second.advance_secs(MIN);
    second.engine.tick();
    assert_eq!(
        second.stored(),
        Some(expected(|engine, clock| {
            engine
                .start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds, clock)
                .expect("starts");
            clock.advance(Duration::from_secs(11 * MIN));
        })),
        "the first tick after a restore saves the restored session's active time"
    );
    assert_eq!(
        stored_binding(&dir).as_deref(),
        Some(WORK),
        "the new snapshot is still bound to the session's blocklist"
    );
}

// ---------------------------------------------------------------------------
// RS2 — a paused session stays paused
// ---------------------------------------------------------------------------

#[test]
fn a_paused_session_stays_paused_after_a_restart() {
    for (n, lock) in [LockKind::None, LockKind::RandomText { len: 8 }]
        .into_iter()
        .enumerate()
    {
        let first = first_run(&format!("a_paused_session_stays_paused_{n}"), &[]);
        first.start(preset(25, 5, 15, 4), lock);
        first.advance_secs(5 * MIN);
        first.ok(Request::PauseSession);
        first.advance_secs(MIN);
        let dir = first.shut_down();

        let second = reboot(&dir);
        let paused = running(Phase::Focus, 1, 20 * MIN, true, lock);
        assert_eq!(second.state(), paused, "{lock:?}: restored paused");
        second.advance_secs(10 * MIN);
        second.engine.tick();
        assert_eq!(second.state(), paused, "{lock:?}: time doesn't run");

        second.ok(Request::ResumeSession);
        second.advance_secs(MIN);
        assert_eq!(
            second.state(),
            running(Phase::Focus, 1, 19 * MIN, false, lock),
            "{lock:?}: resumed"
        );
    }
}

// ---------------------------------------------------------------------------
// RS3 — the blocklist and the starter are restored and enforced
// ---------------------------------------------------------------------------

#[test]
fn a_restored_session_enforces_its_blocklist_for_its_starter() {
    let locks = [
        LockKind::None,
        LockKind::UntilTimerEnds,
        LockKind::RandomText { len: 8 },
    ];
    for (n, lock) in locks.into_iter().enumerate() {
        let first = first_run(
            &format!("a_restored_session_enforces_its_blocklist_{n}"),
            &[other_a()],
        );
        first.start(preset(25, 5, 15, 4), lock);
        assert_eq!(
            first.enforced(),
            Some((work_list(), STARTER_SID.to_owned())),
            "test setup: {lock:?} enforced before the restart"
        );
        first.advance_secs(5 * MIN);
        let dir = first.shut_down();

        let second = reboot(&dir);
        assert_eq!(
            second.enforced(),
            Some((work_list(), STARTER_SID.to_owned())),
            "{lock:?}: a restored session enforces its stored blocklist for the user who \
             started it, never nothing"
        );
    }
}

#[test]
fn the_snapshot_row_holds_the_starters_sid() {
    let first = first_run("the_snapshot_row_holds_the_starters_sid", &[]);
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    let row = snapshot_row(&first.dir);
    assert!(
        row.iter().any(|value| value.contains(STARTER_SID)),
        "the starter's SID is saved in the same row, and so the same write, as the \
         engine state: {row:?}"
    );

    first.advance_secs(MIN);
    first.engine.tick();
    let row = snapshot_row(&first.dir);
    assert!(
        row.iter().any(|value| value.contains(STARTER_SID)),
        "every checkpoint keeps the SID: {row:?}"
    );
}

#[test]
fn the_starter_survives_a_second_restart() {
    let first = first_run("the_starter_survives_a_second_restart", &[]);
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(5 * MIN);
    let dir = first.shut_down();

    let second = reboot(&dir);
    second.advance_secs(MIN);
    second.engine.tick();
    second.advance_secs(MIN);
    let dir = second.shut_down();

    let third = reboot(&dir);
    assert_eq!(
        third.state(),
        running(Phase::Focus, 1, 18 * MIN, false, LockKind::UntilTimerEnds)
    );
    assert_eq!(
        third.enforced(),
        Some((work_list(), STARTER_SID.to_owned())),
        "the checkpoints of a restored session keep its starter and its blocklist"
    );
}

#[test]
fn the_bound_snapshot_with_the_longest_sid_fits_its_slot_and_restores() {
    // A SID with the most sub-authorities Windows allows (15), each at its
    // largest; the longest blocklist id; the longest preset and text lock.
    let mut sid = String::from("S-1-5");
    for _ in 0..15 {
        sid.push_str("-4294967295");
    }
    let longest_starter = ClientIdentity {
        sid: sid.clone(),
        session_id: u32::MAX,
    };
    let id = "a".repeat(keitora_core::model::MAX_ID_LEN);
    let mut longest_list = list(&id, "Longest", "#336699", vec![app("zq-longest-2727.exe")]);
    longest_list.block_during_breaks = true;
    let first = first_run(
        "the_bound_snapshot_with_the_longest_sid_fits_its_slot_and_restores",
        &[longest_list.clone()],
    );
    let longest = preset(120, 30, 60, 8);
    let lock = LockKind::RandomText { len: 256 };
    first.start_as(&longest_starter, &id, longest, lock);
    // 8 × 120 + 7 × 30 + 60 = 1230 minutes in all: just before the end,
    // with every digit of the nanoseconds.
    first
        .clock
        .advance(Duration::new(1_230 * MIN - 1, 999_999_999));
    first.engine.tick();

    let slot = snapshot_slot(&first.dir);
    assert!(
        slot.len() <= MAX_SNAPSHOT_BYTES,
        "the slot is {} bytes long, more than {MAX_SNAPSHOT_BYTES}",
        slot.len()
    );
    let dir = first.shut_down();

    let second = reboot(&dir);
    let state = second.state();
    assert_eq!(state.phase, Phase::LongBreak, "{state:?}");
    assert_eq!(state.lock, Some(lock), "{state:?}");
    assert_eq!(
        second.enforced(),
        Some((longest_list, sid)),
        "the longest SID is restored whole"
    );
}

// ---------------------------------------------------------------------------
// RS4 — #49: a strict snapshot whose blocklist can't be used stays strict
// ---------------------------------------------------------------------------

/// Starts a strict session on `WORK`, runs it 10 minutes and shuts the
/// engine down; returns the data folder.
fn stored_strict_session(test_name: &str, extra: &[Blocklist]) -> PathBuf {
    let first = first_run(test_name, extra);
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(10 * MIN);
    first.shut_down()
}

/// Fails the test unless `run` holds a strict session in its first focus
/// with 15 minutes left, whatever blocklist it names.
fn assert_strict_focus(run: &Run, what: &str) {
    let state = run.state();
    assert_eq!(state.phase, Phase::Focus, "{what}: {state:?}");
    assert_eq!(state.cycle, 1, "{what}: {state:?}");
    assert_eq!(state.remaining_ms, 15 * MIN * 1000, "{what}: {state:?}");
    assert!(!state.paused, "{what}: {state:?}");
    assert_eq!(
        state.lock,
        Some(LockKind::UntilTimerEnds),
        "{what}: still strict: {state:?}"
    );
}

/// Fails the test unless the run enforces, for [`STARTER_SID`], at least
/// every target of each of `lists`.
fn assert_enforces_every_target_of(run: &Run, lists: &[Blocklist], what: &str) {
    let Some((enforced, owner)) = run.enforced() else {
        panic!("{what}: a restored strict session must enforce something, never nothing");
    };
    assert_eq!(owner, STARTER_SID, "{what}: enforced for its starter");
    for blocklist in lists {
        for target in &blocklist.targets {
            assert!(
                enforced.targets.contains(target),
                "{what}: fail closed: every target of every valid stored blocklist is \
                 enforced, and {target:?} of {} isn't",
                blocklist.id
            );
        }
    }
}

#[test]
fn a_strict_snapshot_whose_blocklist_was_deleted_stays_strict_and_blocks_every_stored_list() {
    let dir = stored_strict_session(
        "a_strict_snapshot_whose_blocklist_was_deleted_stays_strict",
        &[other_a(), other_b()],
    );
    // The bound blocklist disappears while the service is stopped.
    let mut store = Store::open(&dir).expect("opens");
    assert!(store.delete_blocklist(WORK).expect("deletes"), "test setup");
    drop(store);

    let (second, logs) = capture_logs(|| reboot(&dir));
    assert_logged_without(
        &logs,
        &private_texts(&[work_list(), other_a(), other_b()]),
        "a strict session whose blocklist is gone",
    );
    assert_strict_focus(&second, "a strict session whose blocklist is gone");
    assert_enforces_every_target_of(
        &second,
        &[other_a(), other_b()],
        "a strict session whose blocklist is gone",
    );
    assert_refuses_as_strict(&second, "a strict session whose blocklist is gone");
}

#[test]
fn a_strict_snapshot_whose_blocklist_fails_validation_stays_strict_and_blocks_every_valid_list() {
    let dir = stored_strict_session(
        "a_strict_snapshot_whose_blocklist_fails_validation_stays_strict",
        &[other_a(), other_b()],
    );
    // Still valid JSON, but not a color: only `Blocklist::validate` sees it.
    replace_stored_text(&dir, "#13579b", "#13579g");
    assert!(
        Store::open(&dir).expect("opens").blocklist(WORK).is_err(),
        "test setup: the stored blocklist fails validation when read"
    );

    let (second, logs) = capture_logs(|| reboot(&dir));
    assert_logged_without(
        &logs,
        &private_texts(&[work_list(), other_a(), other_b()]),
        "a strict session whose blocklist fails validation",
    );
    assert_strict_focus(&second, "a strict session whose blocklist fails validation");
    assert_enforces_every_target_of(
        &second,
        &[other_a(), other_b()],
        "a strict session whose blocklist fails validation",
    );
    assert_refuses_as_strict(&second, "a strict session whose blocklist fails validation");
}

#[test]
fn a_strict_snapshot_whose_blocklist_is_gone_with_no_other_list_stays_strict() {
    let dir = stored_strict_session(
        "a_strict_snapshot_whose_blocklist_is_gone_with_no_other_list_stays_strict",
        &[],
    );
    let mut store = Store::open(&dir).expect("opens");
    assert!(store.delete_blocklist(WORK).expect("deletes"), "test setup");
    drop(store);

    let second = reboot(&dir);
    assert_strict_focus(&second, "a strict session with no blocklist left");
    assert_refuses_as_strict(&second, "a strict session with no blocklist left");
    second.advance_secs(5 * MIN);
    second.engine.tick();
    let state = second.state();
    assert_eq!(
        state.remaining_ms,
        10 * MIN * 1000,
        "its time runs: {state:?}"
    );
}

#[test]
fn a_strict_snapshot_without_a_blocklist_id_stays_strict() {
    let dir = stored_strict_session(
        "a_strict_snapshot_without_a_blocklist_id_stays_strict",
        &[other_a()],
    );
    // Rewritten as `Store::save_snapshot` writes it, and as a build before
    // T-2.5 did: no blocklist id, no starter.
    let mut store = Store::open(&dir).expect("opens");
    let state = store
        .load_snapshot()
        .expect("reads")
        .expect("test setup: a snapshot is stored");
    store.save_snapshot(&state).expect("test setup: saves");
    drop(store);
    assert_eq!(stored_binding(&dir), None, "test setup: no blocklist id");

    let second = reboot(&dir);
    assert_strict_focus(&second, "a strict snapshot without a blocklist id");
    assert_refuses_as_strict(&second, "a strict snapshot without a blocklist id");
}

// ---------------------------------------------------------------------------
// RS5 — a restored RandomText session gets a new text
// ---------------------------------------------------------------------------

/// What a stop with a missing or wrong text answers.
fn text_refused(kind: ValidationKind) -> Response {
    Response::Error {
        error: ProtocolError::Validation {
            field: "text".to_owned(),
            kind,
        },
    }
}

/// The characters a text is searched among: ASCII lowercase letters and
/// digits, which every text a user is asked to type is made of.
const TEXT_CHARACTERS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";

/// The text that stops `run`'s `RandomText` session of `len` characters,
/// found by trying every text of [`TEXT_CHARACTERS`]; the session is stopped
/// then. Fails the test if none stops it.
fn find_stop_text(run: &Run, len: usize) -> String {
    let mut indices = vec![0_usize; len];
    loop {
        let candidate: String = indices
            .iter()
            .map(|&index| char::from(TEXT_CHARACTERS[index]))
            .collect();
        match run.call(Request::StopSession {
            text: Some(candidate.clone()),
        }) {
            Response::Ok => return candidate,
            refused if refused == text_refused(ValidationKind::Invalid) => {}
            other => panic!("a wrong text should be refused as invalid, got {other:?}"),
        }
        let mut position = 0_usize;
        loop {
            let Some(index) = indices.get_mut(position) else {
                panic!(
                    "no text of {len} lowercase letters and digits stops the restored \
                     RandomText session"
                );
            };
            *index = index.checked_add(1).expect("in range");
            if *index < TEXT_CHARACTERS.len() {
                break;
            }
            *index = 0;
            position = position.checked_add(1).expect("in range");
        }
    }
}

#[test]
fn a_restored_random_text_session_still_needs_its_text_to_stop() {
    let lock = LockKind::RandomText { len: 12 };
    let first = first_run(
        "a_restored_random_text_session_still_needs_its_text_to_stop",
        &[],
    );
    first.start(preset(25, 5, 15, 4), lock);
    first.advance_secs(5 * MIN);
    let dir = first.shut_down();

    let second = reboot(&dir);
    let resumed = running(Phase::Focus, 1, 20 * MIN, false, lock);
    assert_eq!(
        second.state(),
        resumed,
        "a RandomText session resumes running"
    );
    assert_eq!(
        second.call(Request::StopSession { text: None }),
        text_refused(ValidationKind::Empty),
        "a restored RandomText session has a text, and a stop without it is refused"
    );
    assert_eq!(
        second.call(Request::StopSession {
            text: Some(String::new())
        }),
        text_refused(ValidationKind::Empty)
    );
    assert_eq!(
        second.call(Request::StopSession {
            text: Some("zzzzzzzzzzzz".to_owned())
        }),
        text_refused(ValidationKind::Invalid)
    );
    assert_eq!(second.state(), resumed, "the refusals changed nothing");
    // Friction, not a lock: it pauses without the text, as before.
    second.ok(Request::PauseSession);
}

/// Restores the session stored in `dir` in a copy of it named `copy`, and
/// fails the test if `old` stops it; then returns the copy's own text.
fn restored_text_differs_from(dir: &Path, copy: &str, old: &str, len: usize) -> String {
    let copy_dir_path = dir.parent().expect("the sandbox").join(copy);
    copy_dir(dir, &copy_dir_path);
    let restored = reboot(&copy_dir_path);
    assert_eq!(
        restored.call(Request::StopSession {
            text: Some(old.to_owned())
        }),
        text_refused(ValidationKind::Invalid),
        "the text from before the restart (or from another restore) must not stop the \
         restored session: the text is never stored, and each restore makes a new one"
    );
    assert_eq!(restored.state().phase, Phase::Focus, "the session goes on");
    find_stop_text(&restored, len)
}

#[test]
fn a_restored_random_text_session_gets_a_new_text_and_the_old_one_no_longer_stops_it() {
    // Three characters, so that the test can find a text by trying them all.
    // A random text of 3 of 32 characters equals another one time in 32,768:
    // that is how often this test fails by chance.
    const LEN: u32 = 3;
    let len = usize::try_from(LEN).expect("small");
    let first = first_run(
        "a_restored_random_text_session_gets_a_new_text_and_the_old_one_no_longer_stops_it",
        &[],
    );
    first.start(preset(25, 5, 15, 4), LockKind::RandomText { len: LEN });
    first.advance_secs(MIN);
    first.engine.checkpoint();
    // The store as a reboot would find it, kept before the text is searched,
    // which stops the session.
    let saved = first.dir.parent().expect("the sandbox").join("saved");
    copy_dir(&first.dir, &saved);
    let before = find_stop_text(&first, len);
    drop(first);

    let after_first_restore = restored_text_differs_from(&saved, "restore-1", &before, len);
    let _ = restored_text_differs_from(&saved, "restore-2", &after_first_restore, len);
}

#[test]
fn the_random_text_is_never_stored() {
    // A text this long can't appear in the files by chance.
    const LEN: usize = 64;
    let first = first_run("the_random_text_is_never_stored", &[]);
    first.start(
        preset(25, 5, 15, 4),
        LockKind::RandomText {
            len: u32::try_from(LEN).expect("small"),
        },
    );
    first.advance_secs(MIN);
    let dir = first.shut_down();
    let second = reboot(&dir);
    second.advance_secs(MIN);
    second.engine.tick();
    let dir = second.shut_down();

    for entry in fs::read_dir(&dir).expect("lists the data folder") {
        let entry = entry.expect("reads a folder entry");
        if !entry.file_type().expect("reads a file type").is_file() {
            continue;
        }
        let bytes = fs::read(entry.path()).expect("reads a file of the store");
        let mut run: usize = 0;
        for byte in bytes {
            if byte.is_ascii_alphanumeric() {
                run += 1;
                assert!(
                    run < LEN,
                    "{} holds {LEN} letters and digits in a row: a RandomText text must never \
                     be stored, before or after a restore",
                    entry.path().display()
                );
            } else {
                run = 0;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// RS6 — a snapshot that can't be read, or restored
// ---------------------------------------------------------------------------

#[test]
fn a_snapshot_that_cant_be_read_never_gives_an_idle_engine() {
    // A field every session needs, renamed: the JSON no longer decodes.
    // Then a value longer than the slot, refused before it is parsed.
    let damages: [(&str, &str, String); 2] = [
        ("damaged", "\"first_cycle\"", "\"first_cyclX\"".to_owned()),
        (
            "too_long",
            "\"paused\":",
            format!("\"paused\":{}", " ".repeat(MAX_SNAPSHOT_BYTES)),
        ),
    ];
    for (name, from, to) in damages {
        let dir = stored_strict_session(
            &format!("a_snapshot_that_cant_be_read_never_gives_an_idle_engine_{name}"),
            &[],
        );
        replace_stored_text(&dir, from, &to);
        let damaged = raw_snapshot(&dir);

        let outcome = try_boot(&dir, later_clock());
        assert!(
            outcome.is_err(),
            "{name}: a snapshot that can't be read must never give an engine, idle or not"
        );
        assert_eq!(
            raw_snapshot(&dir),
            damaged,
            "{name}: the stored value is left as it was"
        );
    }
}

#[test]
fn each_restore_error_is_logged_without_user_data_and_the_engine_starts_idle() {
    // (name, preset, lock, seconds run, from, to): each edit keeps the
    // value's length and makes `Engine::restore` refuse the snapshot.
    let cases: [(&str, PomodoroPreset, LockKind, u64, &str, &str); 5] = [
        (
            "paused_strict",
            preset(25, 5, 15, 4),
            LockKind::UntilTimerEnds,
            600,
            "\"paused\":false",
            "\"paused\":true ",
        ),
        (
            "strict_skipped_cycles",
            preset(25, 5, 15, 4),
            LockKind::UntilTimerEnds,
            600,
            "\"first_cycle\":1,",
            "\"first_cycle\":2,",
        ),
        (
            "first_cycle_out_of_range",
            preset(25, 5, 15, 4),
            LockKind::None,
            600,
            "\"first_cycle\":1,",
            "\"first_cycle\":9,",
        ),
        (
            "invalid_lock",
            preset(25, 5, 15, 4),
            LockKind::RandomText { len: 8 },
            600,
            "\"len\":8}",
            "\"len\":0}",
        ),
        (
            "session_ended",
            preset(1, 1, 1, 1),
            LockKind::UntilTimerEnds,
            100,
            "\"secs\":100,",
            "\"secs\":999,",
        ),
    ];
    for (name, preset, lock, secs, from, to) in cases {
        let first = first_run(
            &format!("each_restore_error_is_logged_{name}"),
            &[other_a()],
        );
        first.start(preset, lock);
        first.advance_secs(secs);
        let dir = first.shut_down();
        replace_stored_text(&dir, from, to);
        let edited = raw_snapshot(&dir);
        let readable = Store::open(&dir)
            .expect("opens")
            .load_snapshot()
            .unwrap_or_else(|error| {
                panic!("test setup: {name}: the edited snapshot must still read, got {error:?}")
            })
            .expect("test setup: a snapshot is stored");
        assert!(
            Engine::restore(readable, &later_clock()).is_err(),
            "test setup: {name}: `Engine::restore` refuses the edited snapshot"
        );

        let (second, logs) = capture_logs(|| try_boot(&dir, later_clock()));
        let second = second.unwrap_or_else(|error| {
            panic!("{name}: a snapshot that reads but can't be restored starts an idle engine, got {error}")
        });
        assert_logged_without(
            &logs,
            &private_texts(&[work_list(), other_a()]),
            &format!("{name}: a snapshot that can't be restored"),
        );
        assert_eq!(second.state().phase, Phase::Idle, "{name}");
        assert_eq!(second.enforced(), None, "{name}: nothing is enforced");

        second.advance_secs(MIN);
        second.engine.tick();
        second.engine.checkpoint();
        assert_eq!(
            raw_snapshot(&dir),
            edited,
            "{name}: neither creating the engine nor an idle tick or checkpoint overwrites \
             the stored value"
        );

        // A new session replaces it.
        second.start(PomodoroPreset::default(), LockKind::None);
        assert_ne!(raw_snapshot(&dir), edited, "{name}: a new session is saved");
    }
}

// ---------------------------------------------------------------------------
// RS7 — #48, the restart side
// ---------------------------------------------------------------------------

#[test]
fn with_writes_failing_after_the_start_a_restart_restores_the_first_snapshot() {
    let first = first_run(
        "with_writes_failing_after_the_start_a_restart_restores_the_first_snapshot",
        &[],
    );
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);

    // Writes start failing: every checkpoint fails, the session goes on.
    let lock = WriteLock::hold(&first.dir);
    first.advance_secs(5 * MIN);
    first.engine.tick();
    assert_eq!(
        first.state(),
        running(Phase::Focus, 1, 20 * MIN, false, LockKind::UntilTimerEnds),
        "test setup: the session goes on in memory"
    );
    first.engine.checkpoint();
    // The machine goes down while writes still fail.
    let dir = first.crash();
    drop(lock);

    let second = reboot(&dir);
    assert_eq!(
        second.state(),
        running(Phase::Focus, 1, 25 * MIN, false, LockKind::UntilTimerEnds),
        "the restart restores the strict session from its first snapshot"
    );
    assert_eq!(
        second.enforced(),
        Some((work_list(), STARTER_SID.to_owned())),
        "with its blocklist and starter"
    );
    assert_refuses_as_strict(&second, "a strict session restored from its first snapshot");
}

#[test]
fn a_strict_session_is_restored_from_a_store_that_cant_be_written() {
    let first = first_run(
        "a_strict_session_is_restored_from_a_store_that_cant_be_written",
        &[other_a()],
    );
    first.start(preset(25, 5, 15, 4), LockKind::UntilTimerEnds);
    first.advance_secs(10 * MIN);
    let dir = first.shut_down();

    // A full disk at boot: nothing can be written.
    let _read_only = ReadOnly::set(db_path(&dir));
    let second = reboot(&dir);
    assert_eq!(
        second.state(),
        running(Phase::Focus, 1, 15 * MIN, false, LockKind::UntilTimerEnds),
        "the session is restored from a store that can't be written"
    );
    assert_eq!(
        second.enforced(),
        Some((work_list(), STARTER_SID.to_owned()))
    );
    second.advance_secs(MIN);
    second.engine.tick();
    assert_eq!(
        second.state(),
        running(Phase::Focus, 1, 14 * MIN, false, LockKind::UntilTimerEnds),
        "failed checkpoints don't stop it"
    );
    assert_refuses_as_strict(&second, "a strict session on a store that can't be written");
}

// ---------------------------------------------------------------------------
// A check of the harness itself
// ---------------------------------------------------------------------------

/// The log tests above prove something only if the capture sees what the
/// code under test logs on the calling thread.
#[test]
fn log_capture_sees_this_threads_events() {
    let ((), logs) = capture_logs(|| tracing::warn!("zq-capture-check"));
    assert!(logs.contains("zq-capture-check"), "{logs}");
    assert!(logs.contains("WARN"), "{logs}");
}
