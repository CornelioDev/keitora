// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.4 (clock-change resistance), in the pure
//! engine: a test clock whose wall reading jumps while its monotonic
//! reading moves only with the time the test lets pass.
//!
//! The real clock, changed for real, is tested end to end in
//! `crates/keitora-service/tests/acceptance_t5_4.rs`. T-1.3 (AC6) and
//! T-1.7 already show that a wall jump moves neither a phase nor a restored
//! session, and that time while off is never credited, strict or not; this
//! file adds the strict rules and the snapshot to them, past the whole
//! session's end.
//!
//! # The API these tests expect
//!
//! Nothing new: `keitora_core::engine` (T-1.3, T-1.6, T-1.7) and
//! `keitora_core::clock::FakeClock` (T-1.2).
//!
//! # Criteria covered
//!
//! - **CC1** (#19, decided for T-5.4: moving the system clock forward or
//!   back never ends, shortens, lengthens or pauses a running session,
//!   strict or not, and never changes its remaining time beyond the real
//!   time elapsed) — in the engine, a strict session whose wall clock is
//!   moved a day and a year past its end, before its start and to the Unix
//!   epoch keeps its phase, cycle, remaining time, the whole session's
//!   remaining time and its snapshot (with its lock); stopping it and editing its
//!   blocklist stay refused; it ends only when its full active time has
//!   run:
//!   `moving_the_wall_clock_past_a_strict_sessions_end_and_back_changes_nothing_but_real_time`.

#![cfg(test)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use keitora_core::clock::FakeClock;
use keitora_core::engine::{Engine, LockKind, LockReason, Phase, PomodoroPreset};

/// The test clock's wall reading when the session starts
/// (2027-01-15T08:00:00Z).
const START_SECS: u64 = 1_800_000_000;

/// A day.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// `minutes` minutes.
fn mins(minutes: u64) -> Duration {
    Duration::from_secs(minutes.checked_mul(60).expect("a short duration"))
}

#[test]
fn moving_the_wall_clock_past_a_strict_sessions_end_and_back_changes_nothing_but_real_time() {
    let start = UNIX_EPOCH + Duration::from_secs(START_SECS);
    let clock = FakeClock::new(start);
    // 4 × 25 min of focus, 3 × 5 min of short break, 15 min of long break.
    let preset = PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset");
    let session = mins(4 * 25 + 3 * 5 + 15);
    let mut engine = Engine::new();
    engine
        .start(preset, LockKind::UntilTimerEnds, &clock)
        .expect("a strict session starts");
    clock.advance(mins(10)).expect("the test clock advances");
    let snapshot = engine.snapshot(&clock);

    let jumps: [(&str, SystemTime); 5] = [
        ("a day on, past the session's end", start + DAY),
        ("a year on", start + 365 * DAY),
        ("an hour before the session started", start - mins(60)),
        ("the Unix epoch", UNIX_EPOCH),
        ("back to the right time", start + mins(10)),
    ];
    for (what, wall) in jumps {
        clock.set_wall(wall);
        let status = engine.status(&clock);
        assert_eq!(
            (
                status.phase(),
                status.cycle(),
                status.remaining(),
                status.is_paused()
            ),
            (Phase::Focus, 1, mins(15), false),
            "wall clock moved to {what}: (phase, cycle, remaining, paused)"
        );
        assert_eq!(
            status.session_remaining(),
            session - mins(10),
            "wall clock moved to {what}: the whole session's remaining time"
        );
        assert_eq!(
            engine.can_stop(&clock),
            Err(LockReason::UntilTimerEnds),
            "wall clock moved to {what}: the strict session can't be stopped"
        );
        assert_eq!(
            engine.can_edit_blocklist(&clock),
            Err(LockReason::UntilTimerEnds),
            "wall clock moved to {what}: its blocklist can't be edited"
        );
        assert_eq!(
            engine.snapshot(&clock),
            snapshot,
            "wall clock moved to {what}: the snapshot, which a restart restores, is the same"
        );
    }

    // Only active time ends it: the wall clock is still a year on.
    clock.set_wall(start + 365 * DAY);
    clock
        .advance(session - mins(10) - Duration::from_secs(1))
        .expect("the test clock advances");
    let status = engine.status(&clock);
    assert_eq!(
        (status.phase(), status.cycle(), status.remaining()),
        (Phase::LongBreak, 4, Duration::from_secs(1)),
        "one second before its full active time has run"
    );
    assert_eq!(engine.can_stop(&clock), Err(LockReason::UntilTimerEnds));

    clock
        .advance(Duration::from_secs(1))
        .expect("the test clock advances");
    assert_eq!(
        engine.status(&clock).phase(),
        Phase::Idle,
        "the session ends once its full active time has run"
    );
    assert_eq!(engine.can_stop(&clock), Ok(()));
}
