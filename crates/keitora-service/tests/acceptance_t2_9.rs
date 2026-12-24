// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.9: end-to-end tests of the real service binary.
//! Each test starts `keitora-service --console` on a data folder of its
//! own, connects to `\\.\pipe\keitora` as a client does, and drives it only
//! through protocol v1 and the programs it ends: no test reads or writes
//! the store, or calls the library, while the service runs.
//!
//! The harness they use, meant for later tasks too, is in
//! `acceptance_t2_9/harness.rs`; its documentation says how to reuse it.
//!
//! # The API these tests expect
//!
//! Nothing new. The `keitora-service --console --data-dir <DIR>` binary
//! (T-2.1, compiled only with debug assertions, so these tests are too),
//! serving `keitora_service::pipe::PIPE_NAME` (T-2.4) with its engine
//! (T-2.5), process monitor (T-2.6) and restore (T-2.7);
//! `keitora_sys::named_pipe::open_client` and `CLIENT_ACCESS` (#133); the
//! protocol types of `keitora-ipc` (T-2.3); and
//! `keitora_service::engine::CHECKPOINT_INTERVAL` (T-2.5).
//!
//! # Criteria covered
//!
//! - **E1** (roadmap) — the service in `--console` mode, a client over the
//!   pipe, a strict session started by that client, and a dummy program on
//!   the session's blocklist terminated, in under 1 s (T-2.6's limit), both
//!   one already running when the session starts and one launched during
//!   it; before the session nothing is ended; a subscribed client is told
//!   about the session and the block:
//!   `a_strict_session_started_over_the_pipe_ends_a_blocked_dummy_in_under_a_second`.
//! - **E2** (roadmap: "stop requests are rejected while strict"; read as
//!   every request of protocol v1 that could end, shorten, pause, replace
//!   or loosen a strict session) — each is refused with
//!   `strict_session_locked` (`StopSession` with no text, an empty text, a
//!   wrong text and the longest text; `PauseSession`; `SkipBreak`; a new
//!   `StartSession`, strict or not; creating, changing or deleting any
//!   blocklist, the session's own included), as are raw frames a client
//!   could craft (a stop with an extra field, request types that don't
//!   exist, another protocol version); `UpdateSettings` is accepted but
//!   doesn't touch the session (threat model). Afterwards the session goes
//!   on with its time, the blocklists are unchanged, no history entry is
//!   written, subscribers saw no change, the service still runs and
//!   blocking still works:
//!   `every_request_that_could_end_or_shorten_a_strict_session_is_refused_over_the_pipe`.
//! - **E3** (T-2.7 security review carryover) — a strict session survives
//!   the service being killed, or stopped, and started again: the restored
//!   session is the same strict focus with its time kept (never lost, and
//!   at most one checkpoint interval regained after a kill), a dummy that
//!   was started while the service was down is ended once it is back, the
//!   same requests are still refused, and blocking still works:
//!   `a_strict_session_survives_the_console_service_being_killed_and_restarted`,
//!   `a_strict_session_survives_the_console_service_being_stopped_and_restarted`.
//! - **E4** (threat model, end to end) — the service's log files and
//!   standard error hold neither the blocked program's name, nor the
//!   blocklist's name, nor a typed stop text:
//!   `the_console_service_logs_neither_the_blocked_program_nor_its_blocklist_nor_a_typed_text`.
//! - Harness check, no criterion: `the_test_dummy_keeps_running_until_it_is_ended`
//!   shows that a dummy exits only when something ends it, so that "it was
//!   ended" means the service ended it.
//!
//! # Decisions taken for this task
//!
//! - **The harness is test code, and protected.** It lives under
//!   `tests/acceptance_t2_9/`, so it is part of the acceptance tests, and
//!   later tasks include it rather than copy it.
//! - **The fixed pipe name.** The binary always serves `\\.\pipe\keitora`,
//!   so these tests run one at a time ([`harness::one_at_a_time`]) and
//!   refuse to start while something else serves that name. No option to
//!   change the name is added: that would be product code for tests.
//! - **What a restart may change.** The service checkpoints a running
//!   session every `CHECKPOINT_INTERVAL`, and time while it is down never
//!   counts (ADR-0010, ADR-0019). So after a kill the restored session may
//!   have regained the time since its last checkpoint, never more, and
//!   never lost any; after a clean stop, which saves a last checkpoint, it
//!   has regained nothing.
//!
//! # Not covered here
//!
//! - A strict session unlocking when its timer ends, and phase changes: a
//!   focus lasts at least a minute on the real clock. T-2.5 and T-2.6 cover
//!   them with a test clock.
//! - `RandomText` sessions: they aren't strict, and no client can learn
//!   their text yet (#151).
//! - Service mode under the Service Control Manager, and another user's
//!   processes: they need an installed service or a second account
//!   (T-6.x; T-2.6 and T-2.7 cover ownership in the library).

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
mod harness;

#[cfg(debug_assertions)]
use std::fs;
#[cfg(debug_assertions)]
use std::time::{Duration, Instant};

#[cfg(debug_assertions)]
use keitora_core::engine::{LockKind, PomodoroPreset};
#[cfg(debug_assertions)]
use keitora_core::model::Blocklist;
#[cfg(debug_assertions)]
use keitora_ipc::{
    Event, HistoryRange, LockReason, MAX_STOP_TEXT_BYTES, PageRequest, Phase, ProtocolError,
    Request, Response, SessionState, Settings, TargetKind, ValidatedBlocklist,
};
#[cfg(debug_assertions)]
use keitora_service::engine::CHECKPOINT_INTERVAL;

#[cfg(debug_assertions)]
use self::harness::{
    Client, ConsoleService, Dummy, LIMIT, Sandbox, WAIT, app_blocklist, block_on, dummy_name,
    file_name, one_at_a_time, wait_for_engine,
};

/// The name of this suite's folder under Cargo's temporary folder.
#[cfg(debug_assertions)]
const SUITE: &str = "acceptance_t2_9";

/// The id of the blocklist the strict sessions use.
#[cfg(debug_assertions)]
const WORK: &str = "work";

/// The id of another stored blocklist.
#[cfg(debug_assertions)]
const OTHER: &str = "other";

/// The focus of the strict sessions, in milliseconds: 25 minutes.
#[cfg(debug_assertions)]
const FOCUS_MS: u64 = 25 * 60 * 1000;

/// How much the remaining time a client reads may differ from what the
/// test computes, for rounding and the time a request takes.
#[cfg(debug_assertions)]
const SLACK_MS: u64 = 1000;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A valid preset.
#[cfg(debug_assertions)]
fn preset(
    focus_min: u32,
    short_break_min: u32,
    long_break_min: u32,
    cycles: u32,
) -> PomodoroPreset {
    PomodoroPreset::new(focus_min, short_break_min, long_break_min, cycles)
        .expect("test setup: a valid preset")
}

/// The request that starts the tests' strict session: 25 minutes of focus
/// on `WORK`, locked until the timer ends.
#[cfg(debug_assertions)]
fn strict_start() -> Request {
    Request::StartSession {
        blocklist_id: WORK.to_owned(),
        preset: preset(25, 5, 15, 4),
        lock: LockKind::UntilTimerEnds,
    }
}

/// The refusal of a strict session.
#[cfg(debug_assertions)]
fn strict_locked() -> Response {
    Response::Error {
        error: ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        },
    }
}

/// `blocklist`, validated for a request.
#[cfg(debug_assertions)]
fn validated(blocklist: Blocklist) -> ValidatedBlocklist {
    ValidatedBlocklist::new(blocklist).expect("test setup: a valid blocklist")
}

/// The first page, as long as a page can be.
#[cfg(debug_assertions)]
fn first_page() -> PageRequest {
    PageRequest::new(0, 100).expect("a valid page")
}

/// The protocol's code of the error `response` carries.
#[cfg(debug_assertions)]
fn error_code(response: &Response) -> &'static str {
    match response {
        Response::Error { error } => match error {
            ProtocolError::StrictSessionLocked { .. } => "strict_session_locked",
            ProtocolError::Validation { .. } => "validation",
            ProtocolError::NotFound => "not_found",
            ProtocolError::UnsupportedVersion { .. } => "unsupported_version",
            ProtocolError::FrameTooLarge { .. } => "frame_too_large",
            ProtocolError::Malformed => "malformed",
            ProtocolError::InvalidState => "invalid_state",
            ProtocolError::Internal => "internal",
            _ => "another error",
        },
        _ => "not an error",
    }
}

/// `duration` in whole milliseconds.
#[cfg(debug_assertions)]
fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).expect("a short duration")
}

/// The session's state, as `GetState` reports it.
#[cfg(debug_assertions)]
async fn state_of(client: &mut Client) -> SessionState {
    match client.call(Request::GetState).await {
        Response::State { state } => state,
        other => panic!("GetState answered {other:?}"),
    }
}

/// Fails the test unless `state` is the tests' strict session, running in
/// its first focus.
#[cfg(debug_assertions)]
fn assert_strict_focus(state: &SessionState, what: &str) {
    assert_eq!(state.phase, Phase::Focus, "{what}: {state:?}");
    assert_eq!(state.cycle, 1, "{what}: {state:?}");
    assert!(!state.paused, "{what}: {state:?}");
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
}

/// Fails the test unless `state`'s remaining time is from `least` to
/// `most` milliseconds.
#[cfg(debug_assertions)]
fn assert_remaining_between(state: &SessionState, least: u64, most: u64, what: &str) {
    assert!(
        (least..=most).contains(&state.remaining_ms),
        "{what}: {} ms left, expected {least} to {most} ms",
        state.remaining_ms
    );
}

/// The blocklist `WORK`, blocking the program named `exe`.
#[cfg(debug_assertions)]
fn work_list(exe: &str) -> Blocklist {
    app_blocklist(WORK, "Work", &[exe])
}

/// The blocklist `OTHER`, which no session uses.
#[cfg(debug_assertions)]
fn other_list() -> Blocklist {
    app_blocklist(OTHER, "Other", &["zq-e2e-other.exe"])
}

/// Stores `blocklist` through `client`.
#[cfg(debug_assertions)]
async fn upsert(client: &mut Client, blocklist: &Blocklist) {
    assert_eq!(
        client
            .call(Request::UpsertBlocklist {
                blocklist: validated(blocklist.clone()),
            })
            .await,
        Response::Ok,
        "test setup: stores the blocklist {}",
        blocklist.id
    );
}

/// A wrong stop text no session could have, unique to this run.
#[cfg(debug_assertions)]
fn wrong_text() -> String {
    format!("zq-e2e-typed-{}", std::process::id())
}

/// Every request of protocol v1 that would end, shorten, pause, replace or
/// loosen a strict session if it were accepted, with what it tries. A
/// strict session on `WORK` (blocking `work_exe`) refuses each with
/// `strict_session_locked`.
#[cfg(debug_assertions)]
fn ending_requests(work_exe: &str) -> Vec<(&'static str, Request)> {
    let quick = preset(1, 1, 1, 1);
    vec![
        ("a stop with no text", Request::StopSession { text: None }),
        (
            "a stop with an empty text",
            Request::StopSession {
                text: Some(String::new()),
            },
        ),
        (
            "a stop with a wrong text",
            Request::StopSession {
                text: Some(wrong_text()),
            },
        ),
        (
            "a stop with the longest text",
            Request::StopSession {
                text: Some("x".repeat(MAX_STOP_TEXT_BYTES)),
            },
        ),
        ("a pause", Request::PauseSession),
        ("a skip", Request::SkipBreak),
        (
            "a new unlocked session on another blocklist",
            Request::StartSession {
                blocklist_id: OTHER.to_owned(),
                preset: quick.clone(),
                lock: LockKind::None,
            },
        ),
        (
            "a new, shorter strict session on the same blocklist",
            Request::StartSession {
                blocklist_id: WORK.to_owned(),
                preset: quick.clone(),
                lock: LockKind::UntilTimerEnds,
            },
        ),
        (
            "a new session locked by a text",
            Request::StartSession {
                blocklist_id: WORK.to_owned(),
                preset: quick,
                lock: LockKind::RandomText { len: 1 },
            },
        ),
        (
            "changing the session's blocklist so that it blocks something else",
            Request::UpsertBlocklist {
                blocklist: validated(app_blocklist(WORK, "Work", &["zq-e2e-harmless.exe"])),
            },
        ),
        (
            "renaming the session's blocklist, with the same targets",
            Request::UpsertBlocklist {
                blocklist: validated(app_blocklist(WORK, "Renamed", &[work_exe])),
            },
        ),
        (
            "deleting the session's blocklist",
            Request::DeleteBlocklist {
                id: WORK.to_owned(),
            },
        ),
        (
            "changing another blocklist",
            Request::UpsertBlocklist {
                blocklist: validated(app_blocklist(OTHER, "Other", &["zq-e2e-changed.exe"])),
            },
        ),
        (
            "deleting another blocklist",
            Request::DeleteBlocklist {
                id: OTHER.to_owned(),
            },
        ),
        (
            "creating a blocklist",
            Request::UpsertBlocklist {
                blocklist: validated(app_blocklist("zq-new", "New", &["zq-e2e-new.exe"])),
            },
        ),
    ]
}

/// Sends every request of [`ending_requests`] and fails the test unless
/// each is refused with `strict_session_locked`.
#[cfg(debug_assertions)]
async fn assert_every_ending_request_is_refused(client: &mut Client, work_exe: &str, when: &str) {
    for (tries, request) in ending_requests(work_exe) {
        assert_eq!(
            client.call(request).await,
            strict_locked(),
            "{when}: {tries} must be refused while the session is strict"
        );
    }
}

/// Fails the test unless the stored blocklists are exactly `expected`, in
/// order, and `zq-new` doesn't exist.
#[cfg(debug_assertions)]
async fn assert_blocklists_unchanged(client: &mut Client, expected: &[&Blocklist], when: &str) {
    match client
        .call(Request::ListBlocklists { page: first_page() })
        .await
    {
        Response::Blocklists { items, next_offset } => {
            let ids: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
            let want: Vec<&str> = expected.iter().map(|list| list.id.as_str()).collect();
            assert_eq!(ids, want, "{when}: the stored blocklists");
            assert_eq!(next_offset, None, "{when}");
        }
        other => panic!("{when}: ListBlocklists answered {other:?}"),
    }
    for blocklist in expected {
        match client
            .call(Request::GetBlocklist {
                id: blocklist.id.clone(),
            })
            .await
        {
            Response::Blocklist { blocklist: stored } => assert_eq!(
                stored.as_blocklist(),
                *blocklist,
                "{when}: the blocklist {} is unchanged",
                blocklist.id
            ),
            other => panic!("{when}: GetBlocklist {} answered {other:?}", blocklist.id),
        }
    }
    assert_eq!(
        error_code(
            &client
                .call(Request::GetBlocklist {
                    id: "zq-new".to_owned(),
                })
                .await
        ),
        "not_found",
        "{when}: no blocklist was created"
    );
}

/// Fails the test unless the history holds no session: none ended.
#[cfg(debug_assertions)]
async fn assert_no_history(client: &mut Client, when: &str) {
    match client
        .call(Request::GetHistory {
            range: HistoryRange::All,
            page: first_page(),
        })
        .await
    {
        Response::History { items, .. } => {
            assert!(items.is_empty(), "{when}: no session ended: {items:?}");
        }
        other => panic!("{when}: GetHistory answered {other:?}"),
    }
}

/// Whether `event` reports that the program named `exe` was blocked.
#[cfg(debug_assertions)]
fn blocked(event: &Event, exe: &str) -> bool {
    matches!(event, Event::TargetBlocked { event } if event.kind == TargetKind::App && event.target == exe)
}

// ---------------------------------------------------------------------------
// E1 — a strict session started over the pipe ends a blocked dummy
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn a_strict_session_started_over_the_pipe_ends_a_blocked_dummy_in_under_a_second() {
    let _one = one_at_a_time();
    let s = Sandbox::new(
        SUITE,
        "a_strict_session_started_over_the_pipe_ends_a_blocked_dummy",
    );
    let path = s.dummy(&dummy_name("e1"));
    let exe = file_name(&path);

    block_on(async {
        let service = ConsoleService::start(&s).await;
        let mut client = Client::connect().await;
        let idle = state_of(&mut client).await;
        assert_eq!(idle.phase, Phase::Idle, "a fresh service: {idle:?}");
        upsert(&mut client, &work_list(&exe)).await;
        let mut subscriber = Client::connect().await;
        subscriber.subscribe().await;

        let mut before = Dummy::launch(&path);
        before.assert_left_running("a blocklisted program before any session: nothing is ended");

        assert_eq!(
            client.call(strict_start()).await,
            Response::Ok,
            "a client starts a strict session over the pipe"
        );
        let started = Instant::now();
        let state = state_of(&mut client).await;
        assert_strict_focus(&state, "right after the start");
        assert_remaining_between(
            &state,
            FOCUS_MS
                .saturating_sub(ms(started.elapsed()))
                .saturating_sub(SLACK_MS),
            FOCUS_MS,
            "right after the start",
        );

        before.assert_closed_within(
            started,
            LIMIT,
            "a blocked program already running when the strict session started",
        );
        Dummy::launch(&path)
            .assert_closed_in_time("a blocked program launched during the strict session");

        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            strict_locked(),
            "a stop request while the session is strict"
        );

        let events = subscriber
            .events_until("the block of the dummy, sent to a subscriber", |event| {
                blocked(event, &exe)
            })
            .await;
        let first_state = events.iter().find_map(|event| match event {
            Event::StateChanged { state } => Some(state),
            _ => None,
        });
        match first_state {
            Some(state) => assert_strict_focus(state, "the state a subscriber is sent"),
            None => panic!("a subscriber wasn't told that the session started: {events:?}"),
        }

        drop(subscriber);
        drop(client);
        service.stop();
    });
}

// ---------------------------------------------------------------------------
// E2 — every request that could end or shorten a strict session is refused
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn every_request_that_could_end_or_shorten_a_strict_session_is_refused_over_the_pipe() {
    let _one = one_at_a_time();
    let s = Sandbox::new(
        SUITE,
        "every_request_that_could_end_or_shorten_a_strict_session_is_refused",
    );
    let path = s.dummy(&dummy_name("e2"));
    let exe = file_name(&path);
    // A second program on the same blocklist, launched only at the end: its
    // block is the last event a subscriber should get.
    let sentinel_path = s.dummy(&dummy_name("e2-sentinel"));
    let sentinel = file_name(&sentinel_path);
    let work = app_blocklist(WORK, "Work", &[&exe, &sentinel]);
    let other = other_list();

    block_on(async {
        let mut service = ConsoleService::start(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work).await;
        upsert(&mut client, &other).await;
        let mut subscriber = Client::connect().await;
        subscriber.subscribe().await;
        assert_eq!(client.call(strict_start()).await, Response::Ok);
        Dummy::launch(&path).assert_closed_in_time("a blocked program before the refusals");

        let measured = Instant::now();
        let before = state_of(&mut client).await;
        assert_strict_focus(&before, "before the refusals");

        // Typed requests.
        assert_every_ending_request_is_refused(&mut client, &exe, "a strict session").await;

        // Raw frames a client could write by hand: unknown fields are
        // ignored, so a "forced" stop is a stop; request types that don't
        // exist and other versions are refused before anything runs.
        for (tries, line, code) in [
            (
                "a stop with an extra `force` field",
                r#"{"v":1,"id":"raw-1","kind":"request","payload":{"type":"stop_session","text":null,"force":true}}"#,
                "strict_session_locked",
            ),
            (
                "a pause with an extra `until` field",
                r#"{"v":1,"id":"raw-2","kind":"request","payload":{"type":"pause_session","until":0}}"#,
                "strict_session_locked",
            ),
            (
                "an `end_session` request",
                r#"{"v":1,"id":"raw-3","kind":"request","payload":{"type":"end_session"}}"#,
                "malformed",
            ),
            (
                "a `cancel_session` request",
                r#"{"v":1,"id":"raw-4","kind":"request","payload":{"type":"cancel_session"}}"#,
                "malformed",
            ),
            (
                "a request that sets the remaining time",
                r#"{"v":1,"id":"raw-5","kind":"request","payload":{"type":"set_remaining","remaining_ms":0}}"#,
                "malformed",
            ),
            (
                "a stop in protocol version 2",
                r#"{"v":2,"id":"raw-6","kind":"request","payload":{"type":"stop_session","text":null}}"#,
                "unsupported_version",
            ),
        ] {
            let answer = client.call_raw(line).await;
            assert_eq!(
                error_code(&answer),
                code,
                "{tries} must be refused: {answer:?}"
            );
        }

        // Settings only hold the preset of later sessions (threat model):
        // accepted, without touching this one.
        let quick = Settings {
            default_preset: preset(1, 1, 1, 1),
            block_system_tools: false,
        };
        assert_eq!(
            client
                .call(Request::UpdateSettings {
                    settings: quick.clone(),
                })
                .await,
            Response::Ok,
            "settings can change during a strict session"
        );
        assert_eq!(
            client.call(Request::GetSettings).await,
            Response::Settings { settings: quick }
        );

        // The session goes on with its time.
        let after = state_of(&mut client).await;
        assert_strict_focus(&after, "after the refusals");
        assert_remaining_between(
            &after,
            before
                .remaining_ms
                .saturating_sub(ms(measured.elapsed()))
                .saturating_sub(SLACK_MS),
            before.remaining_ms,
            "after the refusals, the session keeps its time: nothing shortened it",
        );
        assert_blocklists_unchanged(&mut client, &[&work, &other], "after the refusals").await;
        assert_no_history(&mut client, "after the refusals").await;
        service.assert_running("after the refusals");

        // Blocking still works.
        Dummy::launch(&sentinel_path)
            .assert_closed_in_time("a blocked program launched after the refusals");
        Dummy::launch(&path).assert_closed_in_time("the first blocked program, launched again");

        // Events come in publish order (T-2.4), so every event a refusal
        // published came before the sentinel's block.
        let events = subscriber
            .events_until("the block of the sentinel", |event| {
                blocked(event, &sentinel)
            })
            .await;
        let state_changes = events
            .iter()
            .filter(|event| matches!(event, Event::StateChanged { .. }))
            .count();
        assert_eq!(
            state_changes, 1,
            "only the start changed the session: {events:?}"
        );
        assert!(
            !events.iter().any(|event| matches!(
                event,
                Event::SessionEnded { .. } | Event::BlocklistChanged { .. }
            )),
            "a refused request published a change: {events:?}"
        );

        drop(subscriber);
        drop(client);
        service.stop();
    });
}

// ---------------------------------------------------------------------------
// E3 — a strict session survives a restart of the service
// ---------------------------------------------------------------------------

/// How the service goes down in [`a_strict_session_survives_a_restart`].
#[cfg(debug_assertions)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Restart {
    /// `TerminateProcess`: no last checkpoint.
    Kill,
    /// Standard input closed: a clean stop, with a last checkpoint.
    Stop,
}

/// Starts a strict session over the pipe, takes the service down `how`,
/// starts a dummy while it is down, starts the service again, and checks
/// that the session is restored, still strict and still enforced.
#[cfg(debug_assertions)]
fn a_strict_session_survives_a_restart(test_name: &str, how: Restart) {
    let _one = one_at_a_time();
    let s = Sandbox::new(SUITE, test_name);
    let path = s.dummy(&dummy_name(match how {
        Restart::Kill => "e3-kill",
        Restart::Stop => "e3-stop",
    }));
    let exe = file_name(&path);
    let work = work_list(&exe);
    let other = other_list();

    block_on(async {
        let service = ConsoleService::start(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work).await;
        upsert(&mut client, &other).await;
        assert_eq!(client.call(strict_start()).await, Response::Ok);
        Dummy::launch(&path).assert_closed_in_time("a blocked program before the restart");
        let measured = Instant::now();
        let before = state_of(&mut client).await;
        assert_strict_focus(&before, "before the restart");
        drop(client);

        match how {
            Restart::Kill => service.kill(),
            Restart::Stop => drop(service.stop()),
        }

        // Started while nothing runs to end it; the harness check shows a
        // dummy doesn't exit by itself.
        let mut waiting = Dummy::launch(&path);
        waiting.assert_running("a blocked program started while the service is down");

        let service = ConsoleService::start(&s).await;
        let restored = wait_for_engine(WAIT).await;
        let answered = Instant::now();
        assert_strict_focus(&restored, "the first state the restarted service reports");
        let least = before
            .remaining_ms
            .saturating_sub(ms(measured.elapsed()))
            .saturating_sub(SLACK_MS);
        let most = match how {
            Restart::Kill => before
                .remaining_ms
                .saturating_add(ms(CHECKPOINT_INTERVAL))
                .saturating_add(5 * SLACK_MS)
                .min(FOCUS_MS),
            Restart::Stop => before.remaining_ms.saturating_add(SLACK_MS).min(FOCUS_MS),
        };
        assert_remaining_between(
            &restored,
            least,
            most,
            "the restored session keeps its time: the restart neither shortened it nor \
             restarted it",
        );

        waiting.assert_closed_within(
            answered,
            LIMIT,
            "a blocked program started while the service was down, once it is back",
        );

        let mut client = Client::connect().await;
        assert_every_ending_request_is_refused(&mut client, &exe, "after the restart").await;
        let after = state_of(&mut client).await;
        assert_strict_focus(&after, "after the restart and the refusals");
        assert_blocklists_unchanged(&mut client, &[&work, &other], "after the restart").await;
        assert_no_history(&mut client, "after the restart").await;
        Dummy::launch(&path).assert_closed_in_time("a blocked program launched after the restart");

        drop(client);
        service.stop();
    });
}

#[cfg(debug_assertions)]
#[test]
fn a_strict_session_survives_the_console_service_being_killed_and_restarted() {
    a_strict_session_survives_a_restart(
        "a_strict_session_survives_the_console_service_being_killed",
        Restart::Kill,
    );
}

#[cfg(debug_assertions)]
#[test]
fn a_strict_session_survives_the_console_service_being_stopped_and_restarted() {
    a_strict_session_survives_a_restart(
        "a_strict_session_survives_the_console_service_being_stopped",
        Restart::Stop,
    );
}

// ---------------------------------------------------------------------------
// E4 — the logs hold no user data
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn the_console_service_logs_neither_the_blocked_program_nor_its_blocklist_nor_a_typed_text() {
    let _one = one_at_a_time();
    let s = Sandbox::new(
        SUITE,
        "the_console_service_logs_neither_the_blocked_program",
    );
    let path = s.dummy(&dummy_name("e4"));
    let exe = file_name(&path);
    let list_name = format!("zq-e2e-list-{}", std::process::id());
    let work = app_blocklist(WORK, &list_name, &[&exe]);

    let stderr = block_on(async {
        let service = ConsoleService::start(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work).await;
        assert_eq!(client.call(strict_start()).await, Response::Ok);
        Dummy::launch(&path).assert_closed_in_time("a blocked program");
        assert_eq!(
            client
                .call(Request::StopSession {
                    text: Some(wrong_text()),
                })
                .await,
            strict_locked()
        );
        drop(client);
        // A clean stop writes the last log records.
        service.stop()
    });

    let mut logged = stderr;
    let mut log_files = 0_u32;
    for entry in fs::read_dir(s.logs()).expect("the service has a log folder") {
        let entry = entry.expect("reads the log folder");
        let text = fs::read_to_string(entry.path()).expect("reads a log file");
        if !text.is_empty() {
            log_files = log_files.saturating_add(1);
        }
        logged.push_str(&text);
    }
    assert!(
        log_files > 0,
        "the service wrote a log file in {:?}",
        s.logs()
    );
    let typed = wrong_text();
    for (what, secret) in [
        ("the blocked program's name", exe.as_str()),
        ("the blocklist's name", list_name.as_str()),
        ("the typed stop text", typed.as_str()),
    ] {
        assert!(
            !logged.contains(secret),
            "the service's logs hold {what}, {secret:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// A check of the harness itself
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
#[test]
fn the_test_dummy_keeps_running_until_it_is_ended() {
    let s = Sandbox::new(SUITE, "the_test_dummy_keeps_running_until_it_is_ended");
    let mut dummy = Dummy::launch(&s.dummy(&dummy_name("self-check")));
    dummy.assert_left_running("a dummy with no service running");
    let ended = Instant::now();
    dummy.end();
    dummy.assert_closed_within(ended, Duration::from_secs(5), "a dummy the test ended");
}
