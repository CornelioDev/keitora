// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.4a, service part: the state the service reports
//! (`GetState` and `StateChanged`) carries the session's preset, its start
//! time and the active time left in the whole session, filled for new and
//! restored sessions and `None` when idle. The protocol part (wire shape,
//! `null` when idle, compatibility, `v` stays 1) is in
//! `crates/keitora-ipc/tests/acceptance_t3_4a.rs`.
//!
//! # The API these tests expect
//!
//! No new public item in this crate. `keitora_ipc::SessionState` gains
//! `preset: Option<PomodoroPreset>`, `started_at_unix_ms: Option<u64>` and
//! `session_remaining_ms: Option<u64>`; the tests drive the engine through
//! what T-2.5 and T-2.7 defined (`ServiceEngine::new`, `RequestHandler`,
//! `tick`, `checkpoint`), with a test clock, and the running service through
//! T-2.9's end-to-end harness.
//!
//! # What the fields mean (QA decisions, standing authorization)
//!
//! - **`preset`** is the preset the session was started with, as the
//!   `StartSession` request carried it: never the settings' default preset,
//!   which only applies to later sessions, and unchanged by an
//!   `UpdateSettings` during the session.
//! - **`started_at_unix_ms`** is the service clock's wall reading when the
//!   session started, in whole milliseconds since the Unix epoch: the same
//!   time the session's history entry records (T-2.5). It never moves while
//!   the session runs, also when the wall clock is changed, and a restored
//!   session keeps the one it was started with (it is stored with the
//!   snapshot since T-2.7), not the time of the restart.
//! - **`session_remaining_ms`** is the active time left in the whole
//!   session, current phase included, following `keitora-core`'s schedule:
//!   every cycle is a focus followed by a short break, except the last,
//!   whose focus is followed by the long break, and the session ends when
//!   the long break does. So at the start it is `cycles × focus +
//!   (cycles − 1) × short break + long break`, and at any time
//!   `session_remaining_ms − remaining_ms` is exactly the full length of
//!   every phase after the current one. It counts active time only: it
//!   stands still while paused and while the service's monotonic clock does
//!   (sleep, hibernation, ADR-0010), and a wall clock change doesn't move
//!   it. Skipping a short break drops what was left of that break; skipping
//!   the long break ends the session.
//! - **Idle** (no session yet, stopped, run out, the long break skipped, or
//!   a restored snapshot without a session): all three are `None`, in
//!   `GetState` and in the idle `StateChanged`.
//! - **Events.** Every `StateChanged` carries the three fields as `GetState`
//!   reports them at that instant (T-2.5: "publishes `StateChanged` with the
//!   state `GetState` reports right after"), also the ones a tick publishes
//!   for a phase change.
//! - **Rounding.** Both times in the state are whole milliseconds; whatever
//!   the rounding of `remaining_ms`, `session_remaining_ms` is rounded the
//!   same way, so the identity above holds exactly also when the clock has
//!   moved by a fraction of a millisecond.
//!
//! The service reads both times from its one clock (`Clock::monotonic` for
//! active time, `Clock::wall` for the start); no request carries a time
//! (T-2.3). `keitora-core` and `keitora-ipc` stay pure: anything this needs
//! from the schedule is computed from values, as their `clippy.toml` and
//! T-2.3's `the_crate_stays_pure` keep checking.
//!
//! # Criteria covered
//!
//! - **S1** idle: all three `None`, whatever the settings:
//!   `an_idle_engine_reports_no_preset_start_or_session_remaining`.
//! - **S2** the preset the session was started with, not the default:
//!   `a_session_reports_the_preset_it_was_started_with_not_the_default`.
//! - **S3** the wall time at start, from the service's clock, fixed for the
//!   whole session: `a_session_reports_its_start_time_from_the_service_s_wall_clock`.
//! - **S4** the whole schedule at the start, for presets with one cycle,
//!   breaks longer than the focuses, and the shortest and longest sessions:
//!   `at_its_start_a_session_has_its_whole_schedule_left`.
//! - **S5** the current phase's remaining time plus every later phase, and
//!   it decreases one for one with active time, through every phase:
//!   `session_remaining_is_the_phase_remaining_plus_every_later_phase`,
//!   `session_remaining_is_rounded_like_the_phase_remaining`.
//! - **S6** pauses and sleep don't count, nor does a wall clock change:
//!   `session_remaining_stands_still_while_paused`,
//!   `sleep_or_a_changed_wall_clock_moves_neither_session_remaining_nor_the_start`.
//! - **S7** `skip_break` follows the engine's schedule:
//!   `skipping_a_short_break_drops_what_was_left_of_it`,
//!   `skipping_a_paused_short_break_keeps_the_rest_of_the_schedule_still`,
//!   `skipping_the_long_break_ends_the_session_and_clears_the_fields`.
//! - **S8** back to `None` when the session ends, and the start time is the
//!   one its history entry records:
//!   `a_session_that_runs_out_reports_no_preset_start_or_session_remaining_again`,
//!   `a_stopped_session_reports_no_preset_start_or_session_remaining_again`.
//! - **S9** `StateChanged` carries the same fields as `GetState`:
//!   `every_state_changed_event_carries_the_new_fields_as_get_state_reports_them`.
//! - **S10** restored sessions (ADR-0019): same preset and start time, a
//!   consistent remaining session time, also paused, after a skipped break,
//!   after a crash, and in the first event after the restart:
//!   `a_restored_session_keeps_its_preset_start_time_and_remaining_schedule`,
//!   `a_session_restored_after_a_crash_reports_a_consistent_schedule`,
//!   `a_restored_paused_session_keeps_its_fields_and_stays_still`,
//!   `a_restored_session_that_skipped_a_break_keeps_its_shorter_schedule`,
//!   `an_engine_restored_after_its_session_ended_reports_no_session_fields`.
//! - **S11** end to end, the running `keitora-service --console` over the
//!   real pipe: the fields of a new session, from the real wall clock, kept
//!   across a restart, and `None` again after a stop:
//!   `the_console_service_reports_the_new_fields_and_keeps_them_across_a_restart`.
//!   It needs `\\.\pipe\keitora` free (CONTRIBUTING.md, "End-to-end tests of
//!   the service").

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(
    dead_code,
    reason = "this file uses the console service and its client, not the dummy programs"
)]
mod harness;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{Blocklist, SitePattern, Target};
use keitora_ipc::{
    Event, HistoryEntry, HistoryRange, Outcome, PageRequest, Phase, Request, Response,
    SessionState, Settings,
};
use keitora_service::engine::{EventSink, ServiceEngine};
use keitora_service::pipe::RequestHandler;
use keitora_service::store::Store;

use self::fake::TestClock;

/// The id of the blocklist every session here uses.
const WORK: &str = "work";

/// The test clock's wall reading when a test starts, in seconds since the
/// Unix epoch (2027-01-15T08:00:00Z).
const WALL_START_SECS: u64 = 1_800_000_000;

/// One minute, in seconds.
const MIN: u64 = 60;

/// One minute, in milliseconds.
const MIN_MS: u64 = 60_000;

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
        /// A clock whose wall reading is `wall`.
        pub(super) fn new(wall: SystemTime) -> Self {
            Self(FakeClock::new(wall))
        }

        /// Lets `by` pass, on both readings: active time, as when the
        /// machine is awake.
        pub(super) fn advance(&self, by: Duration) {
            self.0.advance(by).expect("the test clock advances");
        }

        /// Sets the wall reading only: the user changes the date, or the
        /// machine sleeps (the monotonic reading, the service's unbiased
        /// interrupt time, stands still while it sleeps).
        pub(super) fn set_wall(&self, wall: SystemTime) {
            self.0.set_wall(wall);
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
// Helpers: data
// ---------------------------------------------------------------------------

/// A fresh, empty data folder for one test, named after it, under Cargo's
/// temporary folder for integration tests.
fn data_dir(test_name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t3_4a")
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

/// The wall time every first run's clock starts at.
fn wall_start() -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(WALL_START_SECS))
        .expect("a valid wall time")
}

/// `wall_start()` plus `after`, in milliseconds since the Unix epoch.
fn wall_start_ms_plus(after: Duration) -> u64 {
    let after_ms = u64::try_from(after.as_millis()).expect("a short duration");
    WALL_START_SECS
        .checked_mul(1000)
        .and_then(|start| start.checked_add(after_ms))
        .expect("in range")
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

/// The classic preset: 4 focuses of 25 minutes, short breaks of 5 and a long
/// break of 15, 130 minutes in all.
fn classic() -> PomodoroPreset {
    preset(25, 5, 15, 4)
}

/// `min` minutes in milliseconds.
fn min_ms(min: u64) -> u64 {
    min.checked_mul(MIN_MS).expect("in range")
}

/// The blocklist every test store holds.
fn work_list() -> Blocklist {
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::Site {
            pattern: SitePattern::new("news.example.com"),
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

/// The time between what `state` has left in the whole session and in its
/// phase: the full length of every later phase. Fails the test if `state`
/// has no remaining session time.
fn later_phases_ms(state: &SessionState, what: &str) -> u64 {
    let session = state
        .session_remaining_ms
        .unwrap_or_else(|| panic!("{what}: a session has a remaining session time: {state:?}"));
    session.checked_sub(state.remaining_ms).unwrap_or_else(|| {
        panic!("{what}: the session can't have less left than its phase: {state:?}")
    })
}

/// Fails the test unless `state` is idle, with none of the fields T-3.4a
/// added.
fn assert_no_session_fields(state: &SessionState, what: &str) {
    assert_eq!(state.phase, Phase::Idle, "{what}: {state:?}");
    assert_eq!(state.preset, None, "{what}: no preset when idle: {state:?}");
    assert_eq!(
        state.started_at_unix_ms, None,
        "{what}: no start time when idle: {state:?}"
    );
    assert_eq!(
        state.session_remaining_ms, None,
        "{what}: no remaining session time when idle: {state:?}"
    );
}

/// The states of the `StateChanged` events in `events`, in order.
fn state_changes(events: &[Event]) -> Vec<SessionState> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::StateChanged { state } => Some(state.clone()),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Helpers: the service engine, across restarts
// ---------------------------------------------------------------------------

/// Records every event the engine publishes.
#[derive(Debug, Default)]
struct Recorder {
    events: Mutex<Vec<Event>>,
}

impl Recorder {
    /// The events published since the last call, in order.
    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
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

/// The engine on the store in `dir`, on `clock`.
fn boot(dir: &Path, clock: TestClock) -> Run {
    let store = Store::open(dir).expect("the store opens");
    let events = Arc::new(Recorder::default());
    let sink: Arc<dyn EventSink> = events.clone();
    let engine = ServiceEngine::new(store, clock.shared(), sink).expect("the engine starts");
    Run {
        dir: dir.to_path_buf(),
        clock,
        events,
        engine,
    }
}

/// The first run of the engine on a fresh store holding `WORK`.
fn first_run(test_name: &str) -> Run {
    let dir = data_dir(test_name);
    Store::open(&dir)
        .expect("test setup: the store opens")
        .put_blocklist(&work_list())
        .expect("test setup: stores a blocklist");
    boot(&dir, TestClock::new(wall_start()))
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

/// The engine started again on the store in `dir`, as after a restart.
fn reboot(dir: &Path) -> Run {
    boot(dir, later_clock())
}

impl Run {
    /// Stops this run as the service does: one last checkpoint, then the
    /// engine is dropped. Returns the data folder.
    fn shut_down(self) -> PathBuf {
        self.engine.checkpoint();
        self.dir
    }

    /// Drops this run without a last checkpoint, as a crash would. Returns
    /// the data folder.
    fn crash(self) -> PathBuf {
        self.dir
    }

    /// The engine's answer to `request`.
    fn call(&self, request: Request) -> Response {
        self.engine.handle(request)
    }

    /// Fails the test unless `request` is answered `Ok`.
    fn ok(&self, request: Request) {
        let what = format!("{request:?}");
        assert_eq!(self.call(request), Response::Ok, "{what} should succeed");
    }

    /// The state `GetState` reports.
    fn state(&self) -> SessionState {
        match self.call(Request::GetState) {
            Response::State { state } => state,
            other => panic!("GetState should answer State, got {other:?}"),
        }
    }

    /// Starts a session on `WORK`.
    fn start(&self, preset: PomodoroPreset, lock: LockKind) {
        self.ok(Request::StartSession {
            blocklist_id: WORK.to_owned(),
            preset,
            lock,
        });
    }

    /// Sets the settings' default preset.
    fn set_default_preset(&self, default_preset: PomodoroPreset) {
        self.ok(Request::UpdateSettings {
            settings: Settings {
                default_preset,
                block_system_tools: false,
            },
        });
    }

    /// Lets `by` of active time pass.
    fn advance(&self, by: Duration) {
        self.clock.advance(by);
    }

    /// Lets `secs` seconds of active time pass.
    fn advance_secs(&self, secs: u64) {
        self.advance(Duration::from_secs(secs));
    }

    /// The events published since the last call.
    fn take_events(&self) -> Vec<Event> {
        self.events.take()
    }

    /// The state of the last `StateChanged` published since the last call;
    /// fails the test if there is none.
    fn last_state_changed(&self, what: &str) -> SessionState {
        let events = self.take_events();
        state_changes(&events)
            .pop()
            .unwrap_or_else(|| panic!("{what} should publish StateChanged; events: {events:?}"))
    }

    /// The whole history, as `GetHistory` reports it.
    fn history(&self) -> Vec<HistoryEntry> {
        match self.call(Request::GetHistory {
            range: HistoryRange::All,
            page: PageRequest::new(0, 100).expect("a valid page"),
        }) {
            Response::History { items, .. } => items,
            other => panic!("GetHistory should answer History, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// S1–S4: idle, preset, start time, the whole schedule
// ---------------------------------------------------------------------------

#[test]
fn an_idle_engine_reports_no_preset_start_or_session_remaining() {
    let run = first_run("an_idle_engine_reports_no_preset_start_or_session_remaining");
    assert_no_session_fields(&run.state(), "a fresh engine");

    run.set_default_preset(preset(50, 10, 20, 3));
    run.advance_secs(10 * MIN);
    assert_no_session_fields(
        &run.state(),
        "an idle engine after the default preset changed: the default is no session's preset",
    );
}

#[test]
fn a_session_reports_the_preset_it_was_started_with_not_the_default() {
    let run = first_run("a_session_reports_the_preset_it_was_started_with_not_the_default");
    run.set_default_preset(preset(50, 10, 20, 3));
    run.take_events();

    run.start(preset(30, 7, 20, 2), LockKind::None);
    assert_eq!(run.state().preset, Some(preset(30, 7, 20, 2)));
    assert_eq!(
        run.last_state_changed("a start").preset,
        Some(preset(30, 7, 20, 2)),
        "the start's StateChanged"
    );

    run.set_default_preset(preset(15, 3, 10, 6));
    run.advance_secs(31 * MIN);
    let state = run.state();
    assert_eq!(state.phase, Phase::ShortBreak, "{state:?}");
    assert_eq!(
        state.preset,
        Some(preset(30, 7, 20, 2)),
        "a new default preset applies to later sessions only"
    );
}

#[test]
fn a_session_reports_its_start_time_from_the_service_s_wall_clock() {
    let run = first_run("a_session_reports_its_start_time_from_the_service_s_wall_clock");
    let before_start = Duration::from_millis(90_500);
    run.advance(before_start);
    run.start(classic(), LockKind::UntilTimerEnds);
    let started_at = wall_start_ms_plus(before_start);

    let state = run.state();
    assert_eq!(state.started_at_unix_ms, Some(started_at), "{state:?}");
    assert_eq!(
        state.preset,
        Some(classic()),
        "a strict session too: {state:?}"
    );
    assert_eq!(state.session_remaining_ms, Some(min_ms(130)), "{state:?}");

    run.advance_secs(10 * MIN);
    assert_eq!(
        run.state().started_at_unix_ms,
        Some(started_at),
        "the start time doesn't move while the session runs"
    );
    for wall in [
        UNIX_EPOCH + Duration::from_secs(WALL_START_SECS - 3 * 24 * 60 * MIN),
        UNIX_EPOCH + Duration::from_secs(WALL_START_SECS + 365 * 24 * 60 * MIN),
    ] {
        run.clock.set_wall(wall);
        assert_eq!(
            run.state().started_at_unix_ms,
            Some(started_at),
            "changing the wall clock doesn't change when the session started"
        );
    }
}

#[test]
fn at_its_start_a_session_has_its_whole_schedule_left() {
    let run = first_run("at_its_start_a_session_has_its_whole_schedule_left");
    for (session_preset, whole_min, what) in [
        (
            classic(),
            130,
            "4 focuses of 25, 3 short breaks of 5, the long break of 15",
        ),
        (
            preset(50, 10, 20, 3),
            190,
            "3 focuses of 50, 2 short breaks of 10, the long break of 20",
        ),
        (
            preset(25, 5, 15, 1),
            40,
            "one cycle: its focus and the long break, no short break",
        ),
        (preset(1, 1, 1, 1), 2, "the shortest session"),
        (
            preset(1, 30, 60, 2),
            92,
            "breaks longer than the focuses: 1 + 30 + 1 + 60",
        ),
        (
            preset(120, 30, 60, 8),
            1230,
            "the longest session: 8 × 120 + 7 × 30 + 60",
        ),
    ] {
        run.start(session_preset.clone(), LockKind::None);
        let state = run.state();
        assert_eq!(state.phase, Phase::Focus, "{what}: {state:?}");
        assert_eq!(state.preset, Some(session_preset), "{what}: {state:?}");
        assert_eq!(
            state.session_remaining_ms,
            Some(whole_min * MIN_MS),
            "{what}: the whole session is left at its start: {state:?}"
        );
        run.ok(Request::StopSession { text: None });
    }
}

// ---------------------------------------------------------------------------
// S5–S6: the remaining session time follows active time only
// ---------------------------------------------------------------------------

#[test]
fn session_remaining_is_the_phase_remaining_plus_every_later_phase() {
    let run = first_run("session_remaining_is_the_phase_remaining_plus_every_later_phase");
    // 3 cycles: focus 25, short 5, focus 25, short 5, focus 25, long 15.
    let whole = Duration::from_secs(100 * MIN);
    run.start(preset(25, 5, 15, 3), LockKind::None);

    let mut active = Duration::ZERO;
    for (at, phase, cycle, later_min) in [
        (Duration::ZERO, Phase::Focus, 1, 75),
        (Duration::from_secs(10 * MIN), Phase::Focus, 1, 75),
        (Duration::from_secs(25 * MIN), Phase::ShortBreak, 1, 70),
        (Duration::from_secs(27 * MIN + 30), Phase::ShortBreak, 1, 70),
        (Duration::from_secs(30 * MIN), Phase::Focus, 2, 45),
        (Duration::from_millis(55 * MIN_MS - 1), Phase::Focus, 2, 45),
        (Duration::from_secs(55 * MIN), Phase::ShortBreak, 2, 40),
        (Duration::from_secs(60 * MIN), Phase::Focus, 3, 15),
        (Duration::from_secs(85 * MIN), Phase::LongBreak, 3, 0),
        (Duration::from_secs(99 * MIN + 59), Phase::LongBreak, 3, 0),
    ] {
        run.advance(at - active);
        active = at;
        let state = run.state();
        let what = format!("after {at:?} of active time");
        assert_eq!(
            (state.phase, state.cycle),
            (phase, cycle),
            "{what}: {state:?}"
        );
        assert_eq!(
            later_phases_ms(&state, &what),
            later_min * MIN_MS,
            "{what}: the session has the phase's remaining time plus every later phase left"
        );
        assert_eq!(
            state.session_remaining_ms,
            Some(u64::try_from((whole - at).as_millis()).expect("short")),
            "{what}: the remaining session time goes down one for one with active time"
        );
    }

    run.advance_secs(1);
    run.engine.tick();
    assert_no_session_fields(&run.state(), "once the long break has run out");
}

#[test]
fn session_remaining_is_rounded_like_the_phase_remaining() {
    let run = first_run("session_remaining_is_rounded_like_the_phase_remaining");
    run.start(classic(), LockKind::None);

    // 10 minutes, 1 ms and 234 567 ns into the first focus.
    run.advance(Duration::from_nanos(600_001_234_567));
    let state = run.state();
    assert_eq!(
        later_phases_ms(&state, "a fraction of a millisecond into a focus"),
        min_ms(105),
        "the same rounding for both times: {state:?}"
    );
    let session = state.session_remaining_ms.expect("a session");
    assert!(
        (7_199_998..=7_199_999).contains(&session),
        "7 199 998.765 433 ms are left, in whole milliseconds: {state:?}"
    );

    // Into the first short break, by another fraction.
    run.advance(Duration::from_nanos(900_000_000_001));
    let state = run.state();
    assert_eq!(state.phase, Phase::ShortBreak, "{state:?}");
    assert_eq!(
        later_phases_ms(&state, "a fraction of a millisecond into a short break"),
        min_ms(100),
        "the same rounding for both times: {state:?}"
    );
}

#[test]
fn session_remaining_stands_still_while_paused() {
    let run = first_run("session_remaining_stands_still_while_paused");
    run.start(classic(), LockKind::None);
    run.advance_secs(10 * MIN);
    run.ok(Request::PauseSession);

    let paused = run.state();
    assert!(paused.paused, "{paused:?}");
    assert_eq!(paused.session_remaining_ms, Some(min_ms(120)), "{paused:?}");
    run.advance_secs(2 * 60 * MIN);
    assert_eq!(
        run.state().session_remaining_ms,
        Some(min_ms(120)),
        "time paused doesn't count"
    );

    run.ok(Request::ResumeSession);
    assert_eq!(run.state().session_remaining_ms, Some(min_ms(120)));
    run.advance_secs(MIN);
    assert_eq!(
        run.state().session_remaining_ms,
        Some(min_ms(119)),
        "once resumed, active time counts again"
    );

    // A pause during a short break: 26 minutes of active time, 4 minutes of
    // the break left, then 3 focuses, 2 short breaks and the long break.
    run.advance_secs(15 * MIN);
    run.ok(Request::PauseSession);
    let state = run.state();
    assert_eq!(state.phase, Phase::ShortBreak, "{state:?}");
    assert_eq!(state.session_remaining_ms, Some(min_ms(104)), "{state:?}");
    run.advance_secs(60 * MIN);
    assert_eq!(run.state().session_remaining_ms, Some(min_ms(104)));
}

#[test]
fn sleep_or_a_changed_wall_clock_moves_neither_session_remaining_nor_the_start() {
    let run =
        first_run("sleep_or_a_changed_wall_clock_moves_neither_session_remaining_nor_the_start");
    run.start(classic(), LockKind::UntilTimerEnds);
    run.advance_secs(5 * MIN);
    let before = run.state();
    assert_eq!(before.session_remaining_ms, Some(min_ms(125)), "{before:?}");

    // Eight hours asleep: the wall clock moves, the service's monotonic clock
    // doesn't. Then the user sets the date two days back.
    for wall in [
        UNIX_EPOCH + Duration::from_secs(WALL_START_SECS + 5 * MIN + 8 * 60 * MIN),
        UNIX_EPOCH + Duration::from_secs(WALL_START_SECS - 2 * 24 * 60 * MIN),
    ] {
        run.clock.set_wall(wall);
        let state = run.state();
        assert_eq!(
            state, before,
            "only active time moves a session, and the start time is fixed"
        );
    }
}

// ---------------------------------------------------------------------------
// S7: skipping a break
// ---------------------------------------------------------------------------

#[test]
fn skipping_a_short_break_drops_what_was_left_of_it() {
    let run = first_run("skipping_a_short_break_drops_what_was_left_of_it");
    run.start(classic(), LockKind::None);
    let started_at = run.state().started_at_unix_ms;
    run.advance_secs(27 * MIN);
    let in_break = run.state();
    assert_eq!(in_break.phase, Phase::ShortBreak, "{in_break:?}");
    assert_eq!(in_break.remaining_ms, min_ms(3), "{in_break:?}");
    assert_eq!(
        in_break.session_remaining_ms,
        Some(min_ms(103)),
        "{in_break:?}"
    );
    run.take_events();

    run.ok(Request::SkipBreak);
    let skipped = run.state();
    assert_eq!(
        (skipped.phase, skipped.cycle, skipped.remaining_ms),
        (Phase::Focus, 2, min_ms(25)),
        "{skipped:?}"
    );
    assert_eq!(
        skipped.session_remaining_ms,
        Some(min_ms(100)),
        "the 3 minutes left of the break are gone, nothing else: {skipped:?}"
    );
    assert_eq!(skipped.preset, Some(classic()), "{skipped:?}");
    assert_eq!(skipped.started_at_unix_ms, started_at, "{skipped:?}");
    assert_eq!(
        run.last_state_changed("a skip").session_remaining_ms,
        Some(min_ms(100)),
        "the skip's StateChanged"
    );

    run.advance_secs(MIN);
    assert_eq!(run.state().session_remaining_ms, Some(min_ms(99)));
}

#[test]
fn skipping_a_paused_short_break_keeps_the_rest_of_the_schedule_still() {
    let run = first_run("skipping_a_paused_short_break_keeps_the_rest_of_the_schedule_still");
    run.start(classic(), LockKind::None);
    run.advance_secs(26 * MIN);
    run.ok(Request::PauseSession);
    run.ok(Request::SkipBreak);

    let state = run.state();
    assert_eq!(
        (state.phase, state.cycle, state.paused),
        (Phase::Focus, 2, true),
        "{state:?}"
    );
    assert_eq!(state.session_remaining_ms, Some(min_ms(100)), "{state:?}");
    run.advance_secs(10 * MIN);
    assert_eq!(
        run.state().session_remaining_ms,
        Some(min_ms(100)),
        "still paused after the skip"
    );

    run.ok(Request::ResumeSession);
    run.advance_secs(5 * MIN);
    assert_eq!(run.state().session_remaining_ms, Some(min_ms(95)));
}

#[test]
fn skipping_the_long_break_ends_the_session_and_clears_the_fields() {
    let run = first_run("skipping_the_long_break_ends_the_session_and_clears_the_fields");
    // 2 cycles: focus 25, short 5, focus 25, long 15; 70 minutes.
    run.start(preset(25, 5, 15, 2), LockKind::None);
    run.advance_secs(58 * MIN);
    let state = run.state();
    assert_eq!(state.phase, Phase::LongBreak, "{state:?}");
    assert_eq!(
        state.session_remaining_ms,
        Some(state.remaining_ms),
        "in the long break, the session has just the break left: {state:?}"
    );
    assert_eq!(state.remaining_ms, min_ms(12), "{state:?}");
    run.take_events();

    run.ok(Request::SkipBreak);
    assert_no_session_fields(&run.state(), "after the long break was skipped");
    assert_no_session_fields(
        &run.last_state_changed("skipping the long break"),
        "the idle StateChanged of skipping the long break",
    );
}

// ---------------------------------------------------------------------------
// S8: the end of a session
// ---------------------------------------------------------------------------

#[test]
fn a_session_that_runs_out_reports_no_preset_start_or_session_remaining_again() {
    let run =
        first_run("a_session_that_runs_out_reports_no_preset_start_or_session_remaining_again");
    run.advance_secs(5);
    // 2 cycles of one minute each: 4 minutes in all.
    run.start(preset(1, 1, 1, 2), LockKind::None);
    let started_at = run.state().started_at_unix_ms;
    assert_eq!(started_at, Some(wall_start_ms_plus(Duration::from_secs(5))));

    run.advance_secs(4 * MIN - 1);
    let last_second = run.state();
    assert_eq!(last_second.phase, Phase::LongBreak, "{last_second:?}");
    assert_eq!(
        last_second.session_remaining_ms,
        Some(1000),
        "{last_second:?}"
    );
    run.take_events();

    run.advance_secs(1);
    run.engine.tick();
    let events = run.take_events();
    assert!(
        events.contains(&Event::SessionEnded {
            outcome: Outcome::Completed
        }),
        "{events:?}"
    );
    let changes = state_changes(&events);
    let last = changes.last().expect("the end publishes the idle state");
    assert_no_session_fields(last, "the idle StateChanged of a session that ran out");
    assert_no_session_fields(&run.state(), "after the session ran out");

    let history = run.history();
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(
        Some(history[0].started_at_unix_ms),
        started_at,
        "the state and the history give the same start time"
    );
}

#[test]
fn a_stopped_session_reports_no_preset_start_or_session_remaining_again() {
    let run = first_run("a_stopped_session_reports_no_preset_start_or_session_remaining_again");
    run.start(classic(), LockKind::None);
    run.advance_secs(3 * MIN);
    run.take_events();

    run.ok(Request::StopSession { text: None });
    assert_no_session_fields(&run.state(), "after a stop");
    assert_no_session_fields(
        &run.last_state_changed("a stop"),
        "the idle StateChanged of a stop",
    );
}

// ---------------------------------------------------------------------------
// S9: events
// ---------------------------------------------------------------------------

#[test]
fn every_state_changed_event_carries_the_new_fields_as_get_state_reports_them() {
    let run =
        first_run("every_state_changed_event_carries_the_new_fields_as_get_state_reports_them");
    run.advance_secs(42);

    run.start(classic(), LockKind::None);
    let started = run.last_state_changed("a start");
    assert_eq!(started, run.state(), "the start's StateChanged");
    assert_eq!(started.preset, Some(classic()), "{started:?}");
    assert_eq!(
        started.started_at_unix_ms,
        Some(wall_start_ms_plus(Duration::from_secs(42))),
        "{started:?}"
    );
    assert_eq!(
        started.session_remaining_ms,
        Some(min_ms(130)),
        "{started:?}"
    );

    run.advance_secs(5 * MIN);
    run.ok(Request::PauseSession);
    let paused = run.last_state_changed("a pause");
    assert_eq!(paused, run.state(), "the pause's StateChanged");
    assert_eq!(paused.session_remaining_ms, Some(min_ms(125)), "{paused:?}");

    run.advance_secs(30 * MIN);
    run.ok(Request::ResumeSession);
    let resumed = run.last_state_changed("a resume");
    assert_eq!(resumed, run.state(), "the resume's StateChanged");
    assert_eq!(
        resumed.session_remaining_ms,
        Some(min_ms(125)),
        "{resumed:?}"
    );

    run.advance_secs(20 * MIN);
    run.engine.tick();
    let short_break = run.last_state_changed("a tick that sees the short break");
    assert_eq!(short_break, run.state(), "the phase change's StateChanged");
    assert_eq!(short_break.phase, Phase::ShortBreak, "{short_break:?}");
    assert_eq!(
        short_break.session_remaining_ms,
        Some(min_ms(105)),
        "{short_break:?}"
    );

    run.ok(Request::SkipBreak);
    let skipped = run.last_state_changed("a skip");
    assert_eq!(skipped, run.state(), "the skip's StateChanged");
    assert_eq!(
        skipped.session_remaining_ms,
        Some(min_ms(100)),
        "{skipped:?}"
    );
    assert_eq!(skipped.preset, Some(classic()), "{skipped:?}");
    assert_eq!(skipped.started_at_unix_ms, started.started_at_unix_ms);
}

// ---------------------------------------------------------------------------
// S10: restored sessions (ADR-0019)
// ---------------------------------------------------------------------------

#[test]
fn a_restored_session_keeps_its_preset_start_time_and_remaining_schedule() {
    let first = first_run("a_restored_session_keeps_its_preset_start_time_and_remaining_schedule");
    first.set_default_preset(preset(15, 3, 10, 6));
    first.advance_secs(MIN);
    // 3 cycles of 50, short breaks of 10, a long break of 20: 190 minutes.
    first.start(preset(50, 10, 20, 3), LockKind::UntilTimerEnds);
    let started_at = wall_start_ms_plus(Duration::from_secs(MIN));
    first.advance_secs(30 * MIN);
    let before = first.state();
    assert_eq!(before.session_remaining_ms, Some(min_ms(160)), "{before:?}");

    let second = reboot(&first.shut_down());
    let restored = second.state();
    assert_eq!(
        restored.preset,
        Some(preset(50, 10, 20, 3)),
        "the restored session's own preset, not the default: {restored:?}"
    );
    assert_eq!(
        restored.started_at_unix_ms,
        Some(started_at),
        "when the session started, not when the service restarted: {restored:?}"
    );
    assert_eq!(
        restored, before,
        "after a clean stop the session resumes exactly where it was"
    );

    second.advance_secs(20 * MIN);
    second.engine.tick();
    let short_break = second.last_state_changed("the restored session's first phase change");
    assert_eq!(short_break.phase, Phase::ShortBreak, "{short_break:?}");
    assert_eq!(short_break.preset, Some(preset(50, 10, 20, 3)));
    assert_eq!(short_break.started_at_unix_ms, Some(started_at));
    assert_eq!(short_break.session_remaining_ms, Some(min_ms(140)));
    assert_eq!(short_break, second.state());
}

#[test]
fn a_session_restored_after_a_crash_reports_a_consistent_schedule() {
    let first = first_run("a_session_restored_after_a_crash_reports_a_consistent_schedule");
    first.start(classic(), LockKind::None);
    let started_at = first.state().started_at_unix_ms;
    first.advance_secs(10 * MIN);

    // No checkpoint: the store holds the snapshot saved at the start.
    let second = reboot(&first.crash());
    let restored = second.state();
    assert_eq!(restored.phase, Phase::Focus, "{restored:?}");
    assert_eq!(restored.preset, Some(classic()), "{restored:?}");
    assert_eq!(restored.started_at_unix_ms, started_at, "{restored:?}");
    assert_eq!(
        later_phases_ms(&restored, "a session restored after a crash"),
        min_ms(105),
        "the first focus's remaining time plus every later phase: {restored:?}"
    );
    let session = restored.session_remaining_ms.expect("a session");
    assert!(
        (min_ms(120)..=min_ms(130)).contains(&session),
        "no more than the whole session, no less than what was left at the crash: {restored:?}"
    );

    second.advance_secs(MIN);
    assert_eq!(
        second.state().session_remaining_ms,
        Some(session - MIN_MS),
        "active time counts again after the restart"
    );
}

#[test]
fn a_restored_paused_session_keeps_its_fields_and_stays_still() {
    let first = first_run("a_restored_paused_session_keeps_its_fields_and_stays_still");
    first.start(classic(), LockKind::None);
    first.advance_secs(10 * MIN);
    first.ok(Request::PauseSession);
    let before = first.state();

    let second = reboot(&first.shut_down());
    let restored = second.state();
    assert_eq!(restored, before, "a paused session is restored as it was");
    assert!(restored.paused, "{restored:?}");
    assert_eq!(
        restored.session_remaining_ms,
        Some(min_ms(120)),
        "{restored:?}"
    );

    second.advance_secs(60 * MIN);
    assert_eq!(second.state(), before, "still paused after the restart");

    second.ok(Request::ResumeSession);
    second.advance_secs(MIN);
    assert_eq!(second.state().session_remaining_ms, Some(min_ms(119)));
}

#[test]
fn a_restored_session_that_skipped_a_break_keeps_its_shorter_schedule() {
    let first = first_run("a_restored_session_that_skipped_a_break_keeps_its_shorter_schedule");
    first.start(classic(), LockKind::None);
    first.advance_secs(27 * MIN);
    first.ok(Request::SkipBreak);
    first.advance_secs(5 * MIN);
    let before = first.state();
    assert_eq!(before.session_remaining_ms, Some(min_ms(95)), "{before:?}");

    let second = reboot(&first.shut_down());
    let restored = second.state();
    assert_eq!(
        (restored.phase, restored.cycle, restored.remaining_ms),
        (Phase::Focus, 2, min_ms(20)),
        "{restored:?}"
    );
    assert_eq!(
        restored.session_remaining_ms,
        Some(min_ms(95)),
        "the skipped break stays skipped: {restored:?}"
    );
    assert_eq!(restored, before);
}

#[test]
fn an_engine_restored_after_its_session_ended_reports_no_session_fields() {
    let first = first_run("an_engine_restored_after_its_session_ended_reports_no_session_fields");
    first.start(preset(1, 1, 1, 1), LockKind::None);
    first.advance_secs(2 * MIN);
    first.engine.tick();
    assert_no_session_fields(&first.state(), "after the session ran out");

    let second = reboot(&first.shut_down());
    assert_no_session_fields(&second.state(), "an engine restored with no session");
}

// ---------------------------------------------------------------------------
// S11: end to end, the running console service
// ---------------------------------------------------------------------------

/// The name of this suite's folder under Cargo's temporary folder.
#[cfg(debug_assertions)]
const SUITE: &str = "acceptance_t3_4a";

/// How far a time measured around a request may be from the service's own.
#[cfg(debug_assertions)]
const SLACK_MS: u64 = 5_000;

/// The wall clock now, in milliseconds since the Unix epoch.
#[cfg(debug_assertions)]
fn now_unix_ms() -> u64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the wall clock is after 1970");
    u64::try_from(since_epoch.as_millis()).expect("in range")
}

/// `duration` in whole milliseconds.
#[cfg(debug_assertions)]
fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).expect("a short duration")
}

/// The session's state, as `GetState` reports it over the pipe.
#[cfg(debug_assertions)]
async fn state_of(client: &mut harness::Client) -> SessionState {
    match client.call(Request::GetState).await {
        Response::State { state } => state,
        other => panic!("GetState answered {other:?}"),
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_console_service_reports_the_new_fields_and_keeps_them_across_a_restart() {
    use std::time::Instant;

    use keitora_ipc::ValidatedBlocklist;

    use self::harness::{
        Client, ConsoleService, Sandbox, WAIT, block_on, one_at_a_time, wait_for_engine,
    };

    let _one = one_at_a_time();
    let s = Sandbox::new(
        SUITE,
        "the_console_service_reports_the_new_fields_and_keeps_them_across_a_restart",
    );
    // 2 cycles: focus 20, short 4, focus 20, long 10; 54 minutes.
    let session_preset = preset(20, 4, 10, 2);
    let whole_ms = min_ms(54);

    block_on(async {
        let service = ConsoleService::start(&s).await;
        let idle = wait_for_engine(WAIT).await;
        assert_no_session_fields(&idle, "a fresh service");

        let mut client = Client::connect().await;
        assert_eq!(
            client
                .call(Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(work_list()).expect("a valid blocklist"),
                })
                .await,
            Response::Ok
        );
        let before_start = now_unix_ms();
        assert_eq!(
            client
                .call(Request::StartSession {
                    blocklist_id: WORK.to_owned(),
                    preset: session_preset.clone(),
                    lock: LockKind::None,
                })
                .await,
            Response::Ok
        );
        let after_start = now_unix_ms();
        let measured = Instant::now();

        let state = state_of(&mut client).await;
        assert_eq!(state.preset, Some(session_preset.clone()), "{state:?}");
        let started_at = state
            .started_at_unix_ms
            .expect("a session has a start time");
        assert!(
            (before_start..=after_start).contains(&started_at),
            "the start time is the wall clock when the session started: {started_at} is not \
             within {before_start}..={after_start}"
        );
        assert_eq!(
            later_phases_ms(&state, "the running service"),
            min_ms(34),
            "the first focus's remaining time plus a short break, a focus and the long break"
        );
        let session = state.session_remaining_ms.expect("a session");
        assert!(
            session <= whole_ms && session >= whole_ms - ms(measured.elapsed()) - SLACK_MS,
            "about the whole session is left right after the start: {state:?}"
        );

        drop(client);
        drop(service.stop());

        let service = ConsoleService::start(&s).await;
        let restored = wait_for_engine(WAIT).await;
        assert_eq!(restored.phase, Phase::Focus, "{restored:?}");
        assert_eq!(restored.preset, Some(session_preset), "{restored:?}");
        assert_eq!(
            restored.started_at_unix_ms,
            Some(started_at),
            "the restored session keeps its start time: {restored:?}"
        );
        assert_eq!(
            later_phases_ms(&restored, "the restarted service"),
            min_ms(34),
            "{restored:?}"
        );
        let restored_session = restored.session_remaining_ms.expect("a session");
        assert!(
            restored_session <= session
                && restored_session >= session - ms(measured.elapsed()) - SLACK_MS,
            "the restart neither restarts nor shortens the session: {restored:?}, {session} ms \
             were left before"
        );

        let mut client = Client::connect().await;
        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            Response::Ok
        );
        assert_no_session_fields(&state_of(&mut client).await, "after a stop over the pipe");

        drop(client);
        drop(service.stop());
    });
}
