// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.6: what the process monitor's records may cost
//! the store. Finding L4 of the T-2.2 security review: one block event per
//! launch of a blocked app must not grow the database without bound when a
//! user, or a script, relaunches it in a loop; nor may the history, which a
//! client can grow by starting and stopping unlocked sessions; and a block
//! event's `target` has a capped length. The monitor's behavior is in
//! `acceptance_t2_6.rs`.
//!
//! # The API these tests expect (module `keitora_service::store`)
//!
//! ```text
//! /// The longest `target` a block event is stored with, in bytes.
//! pub const MAX_BLOCK_EVENT_TARGET_LEN: usize;
//! /// The most block events the store keeps; recording one more drops the
//! /// oldest.
//! pub const MAX_BLOCK_EVENTS: usize;
//! /// The most history entries (ended sessions) the store keeps; recording
//! /// one more drops the oldest.
//! pub const MAX_HISTORY_ENTRIES: usize;
//! ```
//!
//! # Decisions taken for this task (standing authorization)
//!
//! - **Retention, not a rate limit.** The roadmap asks the monitor to log
//!   each block, and the History page counts attempts (T-3.10), so every
//!   block is recorded and the store bounds the total instead: at most
//!   `MAX_BLOCK_EVENTS` events and `MAX_HISTORY_ENTRIES` sessions, the
//!   oldest dropped first, enforced whenever one is recorded, not only when
//!   the store opens. The docs give no numbers; the developer picks them
//!   within the bounds these tests check: from 1,000 (enough for the
//!   statistics screens) to 1,000,000 (which also keeps `quick_check` at
//!   open, which reads the whole file, affordable), and documents the
//!   choice.
//! - **Target cap.** A target longer than `MAX_BLOCK_EVENT_TARGET_LEN` is
//!   either refused with an error or stored cut to a prefix of at most that
//!   many bytes, on a character boundary; either way the store never holds
//!   a longer one, and never panics. The cap is at least the longest valid
//!   app name or site pattern (`MAX_NAME_LEN`, `MAX_PATTERN_LEN`), so every
//!   real target is stored whole, and at most `MAX_APP_ID_LEN`, the longest
//!   identifier a blocklist holds.
//! - **Who records.** The caps live in the store, so they hold for every
//!   writer: the monitor now, and the extension's site blocks in F4.
//!
//! # How the tests fill the store
//!
//! Recording up to a million rows one flushed commit at a time would take
//! minutes, so each test writes the old rows itself, in one transaction on
//! a second connection, with the columns schema version 1 (T-2.2) gives the
//! `block_event` and `session_history` tables; it then opens the store
//! again, so that anything the store learns when it opens sees them, and
//! records the new rows through the store's API. Every check reads through
//! the store's API. If a later migration changes those columns, these tests
//! must change with it, with the maintainer's approval.
//!
//! # Criteria covered
//!
//! - **RT1** — a block event's target has a capped length:
//!   `a_block_event_target_is_never_stored_longer_than_the_cap`.
//! - **RT2** — block events are bounded, the newest kept:
//!   `block_events_are_kept_up_to_the_maximum_dropping_the_oldest`.
//! - **RT3** — the history is bounded, the newest kept:
//!   `history_is_kept_up_to_the_maximum_dropping_the_oldest`.

#![cfg(test)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{MAX_APP_ID_LEN, MAX_NAME_LEN, MAX_PATTERN_LEN};
use keitora_service::store::{
    BlockEvent, DB_FILE_NAME, MAX_BLOCK_EVENT_TARGET_LEN, MAX_BLOCK_EVENTS, MAX_HISTORY_ENTRIES,
    SessionOutcome, SessionRecord, Store, TargetKind,
};
use rusqlite::{Connection, params};

/// When the rows the tests write themselves start, in milliseconds since
/// the Unix epoch (2001-09-09); every row recorded through the API is later.
const OLD_START_MS: i64 = 1_000_000_000_000;

/// When the rows recorded through the API start, in seconds since the Unix
/// epoch (2027-01-15T08:00:00Z).
const NEW_START_SECS: u64 = 1_800_000_000;

/// The fewest rows a retention limit may keep.
const MIN_RETENTION: usize = 1_000;

/// The most rows a retention limit may keep.
const MAX_RETENTION: usize = 1_000_000;

/// A fresh, empty data folder for one test, named after it, under Cargo's
/// temporary folder for integration tests.
fn data_dir(test_name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_6_retention")
        .join(test_name);
    match fs::remove_dir_all(&root) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("couldn't clear the sandbox {}: {error}", root.display()),
    }
    let dir = root.join("data");
    fs::create_dir_all(&dir).expect("couldn't create the sandbox");
    dir
}

/// `secs` seconds after the Unix epoch.
fn at_secs(secs: u64) -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(secs))
        .expect("a valid wall time")
}

/// `ms` milliseconds after the Unix epoch.
fn at_ms(ms: i64) -> SystemTime {
    let ms = u64::try_from(ms).expect("after the epoch");
    UNIX_EPOCH
        .checked_add(Duration::from_millis(ms))
        .expect("a valid wall time")
}

/// The `n`-th new time: `n` seconds after `NEW_START_SECS`.
fn new_time(n: u64) -> SystemTime {
    at_secs(NEW_START_SECS.checked_add(n).expect("in range"))
}

/// A block event of the app `target` at `at`.
fn app_event(at: SystemTime, target: &str) -> BlockEvent {
    BlockEvent {
        at,
        kind: TargetKind::App,
        target: target.to_owned(),
    }
}

/// A completed session that started at `started_at`.
fn session(started_at: SystemTime) -> SessionRecord {
    SessionRecord {
        started_at,
        blocklist_id: "work".to_owned(),
        preset: PomodoroPreset::default(),
        lock: LockKind::None,
        outcome: SessionOutcome::Completed,
        focus: Duration::from_secs(100 * 60),
    }
}

/// Opens the database file in `dir` directly, as a second connection.
fn raw(dir: &Path) -> Connection {
    Connection::open(dir.join(DB_FILE_NAME)).expect("opens the database directly")
}

/// `n` as SQLite's integer.
fn sql_int(n: usize) -> i64 {
    i64::try_from(n).expect("fits in SQLite's integers")
}

/// `n` as an offset or a limit of the store's pages.
fn page_int(n: usize) -> u32 {
    u32::try_from(n).expect("fits in a page's offset")
}

// ---------------------------------------------------------------------------
// RT1 — the target's length is capped
// ---------------------------------------------------------------------------

#[test]
fn a_block_event_target_is_never_stored_longer_than_the_cap() {
    assert!(
        MAX_BLOCK_EVENT_TARGET_LEN >= MAX_NAME_LEN.max(MAX_PATTERN_LEN),
        "every valid app name and site pattern fits whole: the cap is \
         {MAX_BLOCK_EVENT_TARGET_LEN}"
    );
    const {
        assert!(
            MAX_BLOCK_EVENT_TARGET_LEN <= MAX_APP_ID_LEN,
            "the cap is at most the longest identifier a blocklist holds"
        );
    }

    let dir = data_dir("a_block_event_target_is_never_stored_longer_than_the_cap");
    let mut store = Store::open(&dir).expect("the store opens");

    let fits = "a".repeat(MAX_BLOCK_EVENT_TARGET_LEN);
    store
        .record_block_event(&app_event(new_time(0), &fits))
        .expect("a target of exactly the cap is stored");
    let stored = store.block_events_page(0, 1).expect("reads").items;
    assert_eq!(stored, vec![app_event(new_time(0), &fits)], "stored whole");

    for (n, (what, long)) in (1..).zip([
        ("ASCII", "b".repeat(1024 * 1024)),
        // Two-byte characters, so that the cap may fall inside one.
        ("multi-byte", format!("c{}", "é".repeat(512 * 1024))),
        ("one byte over", "d".repeat(MAX_BLOCK_EVENT_TARGET_LEN + 1)),
    ]) {
        let at = new_time(n);
        if store.record_block_event(&app_event(at, &long)).is_err() {
            // Refused: nothing is stored for it.
            let newest = store.block_events_page(0, 1).expect("reads").items;
            assert!(
                newest.iter().all(|event| event.at != at),
                "{what}: a refused event was stored: {} bytes",
                newest.first().map_or(0, |event| event.target.len())
            );
            continue;
        }
        let newest = store.block_events_page(0, 1).expect("reads").items;
        let event = newest
            .first()
            .expect("the event that was accepted is stored");
        assert_eq!(
            event.at, at,
            "{what}: the newest event is the one just stored"
        );
        assert!(
            event.target.len() <= MAX_BLOCK_EVENT_TARGET_LEN,
            "{what}: a target of {} bytes was stored with {} bytes, above the cap of \
             {MAX_BLOCK_EVENT_TARGET_LEN}",
            long.len(),
            event.target.len()
        );
        assert!(
            long.starts_with(&event.target),
            "{what}: a target is stored whole or as a prefix of itself"
        );
    }
}

// ---------------------------------------------------------------------------
// RT2 — block events are bounded
// ---------------------------------------------------------------------------

#[test]
fn block_events_are_kept_up_to_the_maximum_dropping_the_oldest() {
    assert!(
        (MIN_RETENTION..=MAX_RETENTION).contains(&MAX_BLOCK_EVENTS),
        "MAX_BLOCK_EVENTS is {MAX_BLOCK_EVENTS}, outside {MIN_RETENTION} to {MAX_RETENTION}"
    );
    let dir = data_dir("block_events_are_kept_up_to_the_maximum_dropping_the_oldest");
    drop(Store::open(&dir).expect("the store creates its database"));

    // The store already holds as many events as it keeps, all older than
    // anything recorded below.
    {
        let connection = raw(&dir);
        let inserted = connection
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i + 1 < ?1) \
                 INSERT INTO block_event (at_ms, kind, target) \
                 SELECT ?2 + i, 'app', 'zq-old-' || i FROM n",
                params![sql_int(MAX_BLOCK_EVENTS), OLD_START_MS],
            )
            .expect("test setup: fills the block events");
        assert_eq!(inserted, MAX_BLOCK_EVENTS, "test setup");
    }

    let mut store = Store::open(&dir).expect("the store opens a full table");
    // A blocked app relaunched in a loop.
    for n in 0..3 {
        store
            .record_block_event(&app_event(new_time(n), &format!("zq-new-{n}")))
            .expect("a block event is recorded on a full table");
    }

    let max = page_int(MAX_BLOCK_EVENTS);
    assert_eq!(
        store.block_events_page(max, 1).expect("reads").items,
        Vec::new(),
        "at most MAX_BLOCK_EVENTS ({MAX_BLOCK_EVENTS}) events are kept"
    );
    assert_eq!(
        store.block_events_page(0, 3).expect("reads").items,
        vec![
            app_event(new_time(2), "zq-new-2"),
            app_event(new_time(1), "zq-new-1"),
            app_event(new_time(0), "zq-new-0"),
        ],
        "the newest events are kept"
    );
    assert_eq!(
        store
            .block_events(UNIX_EPOCH, at_ms(OLD_START_MS + 1))
            .expect("reads"),
        Vec::new(),
        "the oldest event is dropped first"
    );
    assert!(
        !store
            .block_events_page(max / 2, 1)
            .expect("reads")
            .items
            .is_empty(),
        "dropping the oldest keeps most of the others"
    );
}

// ---------------------------------------------------------------------------
// RT3 — the history is bounded
// ---------------------------------------------------------------------------

#[test]
fn history_is_kept_up_to_the_maximum_dropping_the_oldest() {
    assert!(
        (MIN_RETENTION..=MAX_RETENTION).contains(&MAX_HISTORY_ENTRIES),
        "MAX_HISTORY_ENTRIES is {MAX_HISTORY_ENTRIES}, outside {MIN_RETENTION} to {MAX_RETENTION}"
    );
    let dir = data_dir("history_is_kept_up_to_the_maximum_dropping_the_oldest");
    {
        // The oldest entry, recorded through the API so that its preset and
        // lock are stored as the store writes them; the test copies it.
        let mut store = Store::open(&dir).expect("the store creates its database");
        store
            .record_session(&session(at_ms(OLD_START_MS)))
            .expect("test setup: records a session");
    }
    {
        let connection = raw(&dir);
        let inserted = connection
            .execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i + 1 < ?1) \
                 INSERT INTO session_history \
                     (started_at_ms, blocklist_id, preset, lock, outcome, focus_ns) \
                 SELECT ?2 + i, t.blocklist_id, t.preset, t.lock, t.outcome, t.focus_ns \
                 FROM n, (SELECT * FROM session_history ORDER BY seq LIMIT 1) AS t",
                params![sql_int(MAX_HISTORY_ENTRIES), OLD_START_MS],
            )
            .expect("test setup: fills the history");
        assert_eq!(
            inserted.checked_add(1),
            Some(MAX_HISTORY_ENTRIES),
            "test setup"
        );
    }

    let mut store = Store::open(&dir).expect("the store opens a full table");
    // Unlocked sessions started and stopped in a loop.
    for n in 0..3 {
        store
            .record_session(&session(new_time(n)))
            .expect("a session is recorded on a full table");
    }

    let max = page_int(MAX_HISTORY_ENTRIES);
    assert_eq!(
        store.history_page(None, max, 1).expect("reads").items,
        Vec::new(),
        "at most MAX_HISTORY_ENTRIES ({MAX_HISTORY_ENTRIES}) entries are kept"
    );
    assert_eq!(
        store.history_page(None, 0, 3).expect("reads").items,
        vec![
            session(new_time(2)),
            session(new_time(1)),
            session(new_time(0))
        ],
        "the newest entries are kept"
    );
    assert_eq!(
        store
            .history(UNIX_EPOCH, at_ms(OLD_START_MS + 1))
            .expect("reads"),
        Vec::new(),
        "the oldest entry is dropped first"
    );
    assert!(
        !store
            .history_page(None, max / 2, 1)
            .expect("reads")
            .items
            .is_empty(),
        "dropping the oldest keeps most of the others"
    );
}
