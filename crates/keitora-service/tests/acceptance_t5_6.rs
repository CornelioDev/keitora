// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.6: "Optional (off by default): block Task
//! Manager and service management tools during strict sessions". Test
//! depth: critical. This file covers the setting, the store, the snapshot
//! and what the engine publishes for enforcement, in this process with a
//! test clock; `acceptance_t5_6_service.rs` checks end to end that the real
//! console service ends the tools. The protocol's side is in
//! `crates/keitora-ipc/tests/acceptance_t5_6.rs`.
//!
//! # Decisions taken for this task (the orchestrator's, approved)
//!
//! - **The setting** is a boolean of the user's settings,
//!   `block_system_tools`, off by default, read with `get_settings`,
//!   changed with `update_settings` (additive to protocol v1), and stored
//!   with the other settings; a store written before T-5.6 reads it off.
//! - **Captured at the start.** A strict session captures the value in force
//!   when it starts; it is saved in the session's snapshot (ADR-0011) and
//!   restored with it, and a snapshot without it, written before T-5.6,
//!   reads off. Changing the setting during a session is allowed, as every
//!   setting change is, and changes only later sessions, in either
//!   direction.
//! - **The effect.** While a session whose lock is `UntilTimerEnds` runs
//!   (the whole session: focus and breaks, whatever the blocklist's
//!   `block_during_breaks` and whether it has app targets at all) and its
//!   captured value is on, the process monitor ends these programs of the
//!   session's starter like blocked apps, matched by the executable's file
//!   name without regard to case: `Taskmgr.exe`, `mmc.exe`, `sc.exe`,
//!   `net.exe`, `net1.exe`, `taskkill.exe`, `msconfig.exe`, `resmon.exe`
//!   and `perfmon.exe` (T-6.9: what Resource Monitor runs as, #299).
//!   Unlocked and `RandomText` sessions (not strict, docs/architecture.md)
//!   and strict sessions captured off never end them. The list is fixed in
//!   the service; no client can change it, and it is in no blocklist.
//!
//! # The API these tests expect
//!
//! - `keitora_ipc::Settings { default_preset, block_system_tools: bool }`
//!   (see the protocol's tests).
//! - `keitora_service::store::Settings` gains `pub block_system_tools:
//!   bool`, `false` in `Settings::default()`; `Store::settings` and
//!   `Store::put_settings` keep it, and a stored row without it (written
//!   before T-5.6) reads `false`.
//! - `keitora_service::store::BoundSnapshot` gains `pub block_system_tools:
//!   bool`: the value the snapshot's session captured. In the stored JSON it
//!   is a top-level field `"block_system_tools": true`, next to `session`
//!   and `blocklist_id`, written only when true (so a snapshot with it off
//!   is what it was before T-5.6, and ADR-0011's contract only gains an
//!   optional field). Read without it, it is `false`; any value but a JSON
//!   boolean makes `Store::load_bound_snapshot` fail with
//!   `StoreError::Corrupt`.
//! - `keitora_service::engine::Enforcement::blocks_system_tools_at(&self,
//!   clock: &(dyn Clock + Send + Sync)) -> bool`: whether the system tools
//!   are to be ended at the instant `clock` reads now. True exactly while
//!   the published session is strict, its captured value is on and its
//!   schedule hasn't run out (focus or break, before a tick records the
//!   end, as `blocking_at` and `session_has_a_website_at` behave).
//! - `keitora_service::monitor::SYSTEM_TOOLS: &[&str]`, a public constant:
//!   the nine executable file names (in any letter case; compared here in
//!   lowercase).
//!
//! # Criteria covered
//!
//! - **S1 Off by default, stored, survives restarts.** `get_settings`
//!   answers it off on a fresh service; `update_settings` stores it, and a
//!   new engine on the same store reads it back; a store row written before
//!   T-5.6 reads off and keeps its preset.
//!   - `the_store_keeps_the_setting_and_reads_it_off_by_default`
//!   - `a_settings_row_written_before_t5_6_reads_the_setting_off`
//!   - `get_settings_answers_off_by_default_and_update_settings_keeps_it_across_a_restart`
//! - **S2 The list.** Exactly the nine tools.
//!   - `the_system_tools_are_the_nine_listed`
//! - **S3 When.** A strict session captured on blocks them in every phase,
//!   focus and breaks, with a blocklist that doesn't block during breaks
//!   and has no app target; never before the start or once the schedule
//!   ran out. The session's blocklist is unchanged by it.
//!   - `a_strict_session_started_with_the_setting_on_blocks_the_tools_in_focus_and_breaks`
//! - **S4 Never otherwise.** Idle, a strict session captured off, an
//!   unlocked session and a `RandomText` session with the setting on.
//!   - `a_strict_session_started_with_the_setting_off_never_blocks_the_tools`
//!   - `sessions_that_are_not_strict_never_block_the_tools`
//! - **S5 Captured at the start.** Changing the setting during a strict
//!   session is accepted and doesn't change that session in either
//!   direction; the next strict session takes the new value.
//!   - `turning_the_setting_off_during_a_strict_session_doesnt_lift_it`
//!   - `turning_the_setting_on_during_a_strict_session_doesnt_add_it_until_the_next_one`
//! - **S6 Snapshot.** The captured value is saved in the snapshot and
//!   restored after a crash, whatever the setting says by then; a snapshot
//!   without it reads off; one with a value that isn't a boolean can't be
//!   read (and so gives no engine, ADR-0019).
//!   - `the_captured_setting_is_in_the_snapshot_and_survives_a_crash_whatever_the_setting_says`
//!   - `a_strict_session_captured_off_stays_off_after_a_restart_with_the_setting_on`
//!   - `a_snapshot_without_the_captured_setting_reads_off`
//!   - `a_captured_setting_that_is_not_a_boolean_makes_the_snapshot_unreadable`

#![cfg(test)]

#[path = "acceptance_fixtures/raw_store.rs"]
mod raw_store;
#[path = "acceptance_fixtures/test_clock.rs"]
mod test_clock;

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use keitora_core::engine::{EngineState, LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, SitePattern, Target};
use keitora_ipc::{Event, Phase, Request, Response, SessionState, Settings, ValidatedBlocklist};
use keitora_service::engine::{EngineStartError, EventSink, ServiceEngine};
use keitora_service::monitor::SYSTEM_TOOLS;
use keitora_service::pipe::{ClientIdentity, RequestHandler as _};
use keitora_service::store::{BoundSnapshot, Settings as StoredSettings, Store, StoreError};

use self::raw_store::replace_stored_text;
use self::test_clock::TestClock;

/// The id of the blocklist the sessions use.
const WORK: &str = "work";

/// The made-up SID of the client that starts the sessions. No process
/// monitor runs in this file, so it never matches a real process.
const STARTER_SID: &str = "S-1-5-21-5006-5006-5006-1056";

/// The captured value as the snapshot's JSON holds it when on.
const CAPTURED_ON: &str = "\"block_system_tools\":true";

/// The same, with a value of the same length that isn't a boolean, so the
/// fixed-size slot keeps its length.
const CAPTURED_NOT_A_BOOLEAN: &str = "\"block_system_tools\":\"on\"";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A fresh, empty data folder for one test, under Cargo's temporary folder.
fn data_dir(test_name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t5_6")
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

/// The wall time the clocks start at (2027-01-20T09:00:00Z).
fn wall_start() -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(1_800_000_000))
        .expect("a valid time")
}

fn preset(focus: u32, short_break: u32, long_break: u32, cycles: u32) -> PomodoroPreset {
    PomodoroPreset::new(focus, short_break, long_break, cycles).expect("a valid preset")
}

/// The session's preset: 1 min focus, 1 min short break, 2 min long break,
/// 2 cycles. Focus 0–1 min, short break 1–2, focus 2–3, long break 3–5.
fn short_preset() -> PomodoroPreset {
    preset(1, 1, 2, 2)
}

/// The blocklist `WORK`: one website, no app, and no blocking in breaks, so
/// that nothing but the setting can make the tools blocked.
fn work_list() -> Blocklist {
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::Site {
            pattern: SitePattern::new("example.com"),
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

/// The blocklist `WORK` with an app target, for the unlocked sessions.
fn work_list_with_an_app() -> Blocklist {
    let mut blocklist = work_list();
    blocklist.targets.push(Target::App {
        name: "zq-t56-app.exe".to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some("zq-t56-app.exe".to_owned()),
            ..AppIdentifiers::default()
        },
    });
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

fn settings(block_system_tools: bool) -> Settings {
    Settings {
        default_preset: PomodoroPreset::default(),
        block_system_tools,
    }
}

fn start(lock: LockKind) -> Request {
    Request::StartSession {
        blocklist_id: WORK.to_owned(),
        preset: short_preset(),
        lock,
    }
}

/// Discards events: nothing here subscribes.
#[derive(Debug)]
struct NoSubscribers;

impl EventSink for NoSubscribers {
    fn publish(&self, _event: Event) {}
}

/// An engine on a data folder, with its test clock.
struct Run {
    dir: PathBuf,
    clock: TestClock,
    engine: ServiceEngine,
}

impl Run {
    /// Creates the engine on `dir`, restoring what it stores.
    fn open(dir: &Path) -> Self {
        Self::try_open(dir).unwrap_or_else(|error| panic!("the engine starts: {error:?}"))
    }

    /// Like [`Run::open`], or why the engine couldn't be created.
    fn try_open(dir: &Path) -> Result<Self, EngineStartError> {
        let clock = TestClock::new(wall_start());
        let store = Store::open(dir).expect("the store opens");
        let engine = ServiceEngine::new(store, clock.shared(), Arc::new(NoSubscribers))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            clock,
            engine,
        })
    }

    /// A fresh engine on a fresh folder, with `WORK` stored.
    fn fresh(test_name: &str, blocklist: Blocklist) -> Self {
        let run = Self::open(&data_dir(test_name));
        run.ok(Request::UpsertBlocklist {
            blocklist: ValidatedBlocklist::new(blocklist).expect("a valid blocklist"),
        });
        run
    }

    /// Drops the engine without a last checkpoint, as a crash does, and
    /// creates a new one on the same folder.
    fn crash_and_restart(self) -> Self {
        let dir = self.dir.clone();
        drop(self);
        Self::open(&dir)
    }

    /// Stops the engine as the service does (a last checkpoint) and creates
    /// a new one on the same folder.
    fn stop_and_restart(self) -> Self {
        self.engine.checkpoint();
        self.crash_and_restart()
    }

    /// Sends `request` as the starter's client would, through the pipe.
    fn handle(&self, request: Request) -> Response {
        let starter = ClientIdentity {
            sid: STARTER_SID.to_owned(),
            session_id: 1,
        };
        self.engine.handle_from(Some(&starter), request)
    }

    /// Sends `request`, which must be answered `Ok`.
    fn ok(&self, request: Request) {
        let what = format!("{request:?}");
        assert_eq!(self.handle(request), Response::Ok, "{what}");
    }

    fn set_block_system_tools(&self, on: bool) {
        self.ok(Request::UpdateSettings {
            settings: settings(on),
        });
    }

    fn block_system_tools_setting(&self) -> bool {
        match self.handle(Request::GetSettings) {
            Response::Settings { settings } => settings.block_system_tools,
            other => panic!("GetSettings answered {other:?}"),
        }
    }

    fn state(&self) -> SessionState {
        match self.handle(Request::GetState) {
            Response::State { state } => state,
            other => panic!("GetState answered {other:?}"),
        }
    }

    /// Lets `by` pass and ticks, as the service does every second.
    fn advance(&self, by: Duration) {
        self.clock.advance(by);
        self.engine.tick();
    }

    /// Whether the published enforcement ends the system tools now.
    fn blocks_tools(&self) -> bool {
        self.engine
            .enforcement()
            .blocks_system_tools_at(&self.clock)
    }

    /// The stored bound snapshot, read with a store of its own while the
    /// engine is gone or idle in its use of the file.
    fn stored_snapshot(dir: &Path) -> Result<Option<BoundSnapshot>, StoreError> {
        Store::open(dir)
            .expect("the store opens")
            .load_bound_snapshot()
    }
}

const SEC: Duration = Duration::from_secs(1);

// ---------------------------------------------------------------------------
// S1 — the setting: off by default, stored, survives restarts
// ---------------------------------------------------------------------------

#[test]
fn the_store_keeps_the_setting_and_reads_it_off_by_default() {
    let dir = data_dir("store_keeps_the_setting");
    assert!(
        !StoredSettings::default().block_system_tools,
        "off in the default settings"
    );
    let mut store = Store::open(&dir).expect("opens");
    assert!(
        !store.settings().expect("reads").block_system_tools,
        "off with nothing stored"
    );

    let mut on = StoredSettings::default();
    on.default_preset = preset(50, 10, 20, 3);
    on.block_system_tools = true;
    store.put_settings(&on).expect("stores the setting on");
    drop(store);
    let mut store = Store::open(&dir).expect("opens again");
    assert_eq!(
        store.settings().expect("reads"),
        on,
        "kept on across a reopen"
    );

    let mut off = on.clone();
    off.block_system_tools = false;
    store.put_settings(&off).expect("stores the setting off");
    drop(store);
    assert_eq!(
        Store::open(&dir)
            .expect("opens again")
            .settings()
            .expect("reads"),
        off,
        "kept off across a reopen"
    );
}

#[test]
fn a_settings_row_written_before_t5_6_reads_the_setting_off() {
    let dir = data_dir("settings_row_before_t5_6");
    let mut stored = StoredSettings::default();
    stored.default_preset = preset(50, 10, 20, 3);
    stored.block_system_tools = true;
    Store::open(&dir)
        .expect("opens")
        .put_settings(&stored)
        .expect("stores");
    // What a build before T-5.6 wrote: the same JSON without the field.
    let removed = replace_stored_text(&dir, &format!(",{CAPTURED_ON}"), "")
        + replace_stored_text(&dir, &format!("{CAPTURED_ON},"), "");
    assert_eq!(
        removed, 1,
        "test setup: the stored settings hold {CAPTURED_ON} as compact JSON, once"
    );

    let read = Store::open(&dir).expect("opens").settings().expect("reads");
    assert!(!read.block_system_tools, "an old row reads off: {read:?}");
    assert_eq!(
        read.default_preset,
        preset(50, 10, 20, 3),
        "its preset is kept"
    );
}

#[test]
fn get_settings_answers_off_by_default_and_update_settings_keeps_it_across_a_restart() {
    let run = Run::fresh("get_and_update_settings", work_list());
    assert!(!run.block_system_tools_setting(), "off on a fresh service");

    run.set_block_system_tools(true);
    assert!(run.block_system_tools_setting(), "on once updated");
    let run = run.stop_and_restart();
    assert!(run.block_system_tools_setting(), "still on after a restart");
    assert!(
        !run.blocks_tools(),
        "a setting alone blocks nothing while idle"
    );

    run.set_block_system_tools(false);
    let run = run.crash_and_restart();
    assert!(
        !run.block_system_tools_setting(),
        "off again after a restart"
    );
}

// ---------------------------------------------------------------------------
// S2 — the list
// ---------------------------------------------------------------------------

#[test]
fn the_system_tools_are_the_nine_listed() {
    let listed: BTreeSet<String> = SYSTEM_TOOLS
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let expected: BTreeSet<String> = [
        "taskmgr.exe",
        "mmc.exe",
        "sc.exe",
        "net.exe",
        "net1.exe",
        "taskkill.exe",
        "msconfig.exe",
        "resmon.exe",
        "perfmon.exe",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(listed, expected);
    assert_eq!(SYSTEM_TOOLS.len(), 9, "each listed once: {SYSTEM_TOOLS:?}");
}

// ---------------------------------------------------------------------------
// S3, S4 — when the tools are blocked, and when never
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_started_with_the_setting_on_blocks_the_tools_in_focus_and_breaks() {
    let run = Run::fresh("strict_on_focus_and_breaks", work_list());
    run.set_block_system_tools(true);
    assert!(!run.blocks_tools(), "before any session");

    run.ok(start(LockKind::UntilTimerEnds));
    assert!(run.blocks_tools(), "right after the strict start");

    run.advance(30 * SEC);
    assert_eq!(run.state().phase, Phase::Focus, "test setup");
    assert!(run.blocks_tools(), "during the first focus");

    run.advance(60 * SEC);
    assert_eq!(run.state().phase, Phase::ShortBreak, "test setup");
    assert!(
        run.engine.enforcement().blocking_at(&run.clock).is_none(),
        "test setup: the blocklist itself doesn't block during breaks"
    );
    assert!(
        run.blocks_tools(),
        "during the short break, though the blocklist doesn't block in breaks"
    );

    run.advance(60 * SEC);
    assert_eq!(run.state().phase, Phase::Focus, "test setup");
    assert!(run.blocks_tools(), "during the second focus");

    run.advance(60 * SEC);
    assert_eq!(run.state().phase, Phase::LongBreak, "test setup");
    assert!(run.blocks_tools(), "during the long break");

    // The schedule runs out at 5 min: not blocked from then on, even before
    // a tick records the end.
    run.clock.advance(120 * SEC);
    assert!(
        !run.blocks_tools(),
        "once the schedule ran out, before the tick that records it"
    );
    run.engine.tick();
    assert_eq!(
        run.state().phase,
        Phase::Idle,
        "test setup: the session ended"
    );
    assert!(!run.blocks_tools(), "after the end");

    match run.handle(Request::GetBlocklist {
        id: WORK.to_owned(),
    }) {
        Response::Blocklist { blocklist } => assert_eq!(
            blocklist,
            ValidatedBlocklist::new(work_list()).expect("valid"),
            "the session's blocklist gained no target"
        ),
        other => panic!("GetBlocklist answered {other:?}"),
    }
}

#[test]
fn a_strict_session_started_with_the_setting_off_never_blocks_the_tools() {
    let run = Run::fresh("strict_off", work_list());
    assert!(
        !run.block_system_tools_setting(),
        "test setup: off by default"
    );

    run.ok(start(LockKind::UntilTimerEnds));
    assert!(!run.blocks_tools(), "right after the strict start");
    run.advance(70 * SEC);
    assert_eq!(run.state().phase, Phase::ShortBreak, "test setup");
    assert!(!run.blocks_tools(), "in its break");
}

#[test]
fn sessions_that_are_not_strict_never_block_the_tools() {
    let run = Run::fresh("not_strict", work_list_with_an_app());
    run.set_block_system_tools(true);

    run.ok(start(LockKind::None));
    assert!(
        run.engine.enforcement().blocking_at(&run.clock).is_some(),
        "test setup: the unlocked session blocks its blocklist"
    );
    assert!(!run.blocks_tools(), "an unlocked session, in focus");
    run.advance(70 * SEC);
    assert!(!run.blocks_tools(), "an unlocked session, in a break");
    run.ok(Request::StopSession { text: None });

    run.ok(start(LockKind::RandomText { len: 12 }));
    assert!(
        run.engine.enforcement().blocking_at(&run.clock).is_some(),
        "test setup: the RandomText session blocks its blocklist"
    );
    assert!(!run.blocks_tools(), "a RandomText session, in focus");
    run.advance(70 * SEC);
    assert!(!run.blocks_tools(), "a RandomText session, in a break");
}

// ---------------------------------------------------------------------------
// S5 — captured at the start
// ---------------------------------------------------------------------------

#[test]
fn turning_the_setting_off_during_a_strict_session_doesnt_lift_it() {
    let run = Run::fresh("off_during_strict", work_list());
    run.set_block_system_tools(true);
    run.ok(start(LockKind::UntilTimerEnds));

    run.set_block_system_tools(false);
    assert!(
        !run.block_system_tools_setting(),
        "the change is accepted and stored, for later sessions"
    );
    assert!(
        run.blocks_tools(),
        "the running session keeps what it captured"
    );
    run.advance(70 * SEC);
    assert!(run.blocks_tools(), "and keeps it in its break");
}

#[test]
fn turning_the_setting_on_during_a_strict_session_doesnt_add_it_until_the_next_one() {
    let run = Run::fresh("on_during_strict", work_list());
    run.ok(start(LockKind::UntilTimerEnds));

    run.set_block_system_tools(true);
    assert!(run.block_system_tools_setting(), "the change is accepted");
    assert!(
        !run.blocks_tools(),
        "the running session keeps what it captured"
    );
    run.advance(70 * SEC);
    assert!(!run.blocks_tools(), "and keeps it in its break");

    run.advance(5 * 60 * SEC);
    assert_eq!(
        run.state().phase,
        Phase::Idle,
        "test setup: the session ended"
    );
    run.ok(start(LockKind::UntilTimerEnds));
    assert!(
        run.blocks_tools(),
        "the next strict session takes the new value"
    );
}

// ---------------------------------------------------------------------------
// S6 — the snapshot
// ---------------------------------------------------------------------------

#[test]
fn the_captured_setting_is_in_the_snapshot_and_survives_a_crash_whatever_the_setting_says() {
    let run = Run::fresh("captured_survives_a_crash", work_list());
    run.set_block_system_tools(true);
    run.ok(start(LockKind::UntilTimerEnds));
    run.set_block_system_tools(false);
    run.advance(20 * SEC);
    let dir = run.dir.clone();

    // A crash: no last checkpoint.
    drop(run);
    let stored = Run::stored_snapshot(&dir)
        .expect("the snapshot reads")
        .expect("a snapshot is stored");
    assert!(
        stored.block_system_tools,
        "the snapshot holds the captured value"
    );
    assert!(!stored.state.is_idle(), "test setup: with its session");

    let run = Run::open(&dir);
    assert_eq!(
        run.state().lock,
        Some(LockKind::UntilTimerEnds),
        "test setup: the strict session is restored"
    );
    assert!(
        !run.block_system_tools_setting(),
        "the setting itself is off"
    );
    assert!(
        run.blocks_tools(),
        "the restored session still blocks the tools"
    );
    run.advance(60 * SEC);
    assert!(run.blocks_tools(), "in its break too");

    // And again, after a clean stop.
    let run = run.stop_and_restart();
    assert!(run.blocks_tools(), "after a second restart");
}

#[test]
fn a_strict_session_captured_off_stays_off_after_a_restart_with_the_setting_on() {
    let run = Run::fresh("captured_off_survives", work_list());
    run.ok(start(LockKind::UntilTimerEnds));
    run.set_block_system_tools(true);

    let run = run.crash_and_restart();
    assert_eq!(
        run.state().lock,
        Some(LockKind::UntilTimerEnds),
        "test setup: the strict session is restored"
    );
    assert!(run.block_system_tools_setting(), "the setting itself is on");
    assert!(
        !run.blocks_tools(),
        "the restored session doesn't block the tools"
    );
    let dir = run.dir.clone();
    run.engine.checkpoint();
    drop(run);
    assert!(
        !Run::stored_snapshot(&dir)
            .expect("reads")
            .expect("stored")
            .block_system_tools,
        "the snapshot holds the value captured at the start"
    );
}

#[test]
fn a_snapshot_without_the_captured_setting_reads_off() {
    let dir = data_dir("snapshot_without_the_setting");
    // A snapshot of a strict session as builds before T-5.6 wrote it, by
    // the unbound save, which writes the engine state alone.
    let run = Run::fresh("snapshot_without_the_setting_source", work_list());
    run.set_block_system_tools(true);
    run.ok(start(LockKind::UntilTimerEnds));
    let source = run.dir.clone();
    drop(run);
    let state: EngineState = Store::open(&source)
        .expect("opens")
        .load_snapshot()
        .expect("reads")
        .expect("stored");
    assert!(!state.is_idle(), "test setup: a session");
    Store::open(&dir)
        .expect("opens")
        .save_snapshot(&state)
        .expect("saves the engine state alone");

    let stored = Run::stored_snapshot(&dir)
        .expect("a snapshot without the field reads")
        .expect("stored");
    assert!(!stored.block_system_tools, "read off");
    let run = Run::open(&dir);
    assert!(
        !run.blocks_tools(),
        "the restored session doesn't block the tools"
    );
}

#[test]
fn a_captured_setting_that_is_not_a_boolean_makes_the_snapshot_unreadable() {
    let run = Run::fresh("captured_not_a_boolean", work_list());
    run.set_block_system_tools(true);
    run.ok(start(LockKind::UntilTimerEnds));
    // Only the snapshot holds the value on from here.
    run.set_block_system_tools(false);
    let dir = run.dir.clone();
    run.engine.checkpoint();
    drop(run);

    assert_eq!(
        replace_stored_text(&dir, CAPTURED_ON, CAPTURED_NOT_A_BOOLEAN),
        1,
        "test setup: the snapshot holds {CAPTURED_ON} as compact JSON, once"
    );
    match Run::stored_snapshot(&dir) {
        Err(StoreError::Corrupt { .. }) => {}
        other => panic!("a captured value that isn't a boolean is corrupt, got {other:?}"),
    }
    assert!(
        matches!(
            Run::try_open(&dir).map(|_| ()),
            Err(EngineStartError::LoadSnapshot(_))
        ),
        "a snapshot that can't be read gives no engine (ADR-0019)"
    );
}
