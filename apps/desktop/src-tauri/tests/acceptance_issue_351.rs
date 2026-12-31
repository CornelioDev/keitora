// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for issue #351: the alarm is played outside the app's
//! async workers, so an audio device that hangs delays nothing else. Test
//! depth: standard.
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// What `configure` does, with `playback` instead of the real player
//! /// behind the alarm of the notices and `play_alarm`.
//! pub fn configure_with_alarm_playback<R: Runtime>(
//!     builder: Builder<R>,
//!     config: ClientConfig,
//!     playback: impl Fn(alarm::Alarm) + Send + Sync + 'static,
//! ) -> Builder<R>;
//! ```
//!
//! `playback` may block for as long as it likes. The app calls it on a
//! blocking thread, never two at once, and never with `Alarm::None`. While
//! one call runs, at most one alarm waits for it: the newest.
//!
//! # Criteria covered
//!
//! - **C1** the event loop never waits for the alarm: with a playback that
//!   hangs, later events still reach the interface:
//!   `a_hung_alarm_delays_no_event_and_only_the_newest_alarm_waits_for_it`.
//!   Nor does `play_alarm`, the other place the issue names:
//!   `play_alarm_answers_while_the_playback_hangs`.
//! - **C2** one playback at a time, at most one waiting, the newest; a
//!   silent notice doesn't take its place; later alarms still play: both
//!   tests. That the thread is one of `spawn_blocking`'s is left to review.
//! - **C3** a new phase and a completed session still play the chosen alarm:
//!   the first test, and `acceptance_t6_15.rs` with the real player.
//!
//! No test makes a sound: the playback is a fake. The notices' toasts are
//! silent, and may show on the computer that runs the first test.

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file uses part of the mock app")]
mod mock_app;

#[path = "../../../../crates/keitora-nmh/tests/acceptance_nmh/fake_service.rs"]
#[expect(dead_code, reason = "this file uses part of the fake service")]
mod fake_service;

use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_desktop_lib::alarm::Alarm;
use keitora_desktop_lib::{
    ClientConfig, SERVICE_EVENT, ServerIdentity, configure_with_alarm_playback,
};
use keitora_ipc::{
    BlockEvent, Envelope, Event, Message, MessageId, Outcome, Phase, ProtocolError, Request,
    Response, SessionState, TargetKind, encode,
};
use serde_json::{Value, json};
use tauri::Builder;
use tauri::test::{MockRuntime, mock_builder};

use self::fake_service::{FakeService, default_answer, unique_pipe_name};
use self::mock_app::{MockApp, WAIT};

/// How long a playback that must not start is given to start.
const SETTLE: Duration = Duration::from_millis(500);

/// The playbacks of a fake player, each of which hangs until released.
struct Playbacks {
    started: mpsc::Receiver<Alarm>,
    release: mpsc::Sender<()>,
}

impl Playbacks {
    /// The alarm of the next playback to start.
    fn next(&self) -> Alarm {
        self.started
            .recv_timeout(WAIT)
            .expect("a playback should have started")
    }

    /// Fails if a playback starts within [`SETTLE`].
    fn assert_none_starts(&self, when: &str) {
        thread::sleep(SETTLE);
        assert_eq!(self.started.try_recv().ok(), None, "{when}");
    }

    /// Lets the playback that hangs end.
    fn release_one(&self) {
        self.release.send(()).expect("the fake player is alive");
    }
}

/// The app on `pipe`, with a fake player.
fn app_with_fake_player(pipe: &str) -> (Builder<MockRuntime>, Playbacks) {
    let (started_sender, started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let builder = configure_with_alarm_playback(
        mock_builder(),
        ClientConfig::new(pipe.to_owned(), ServerIdentity::CurrentUser),
        move |alarm| {
            let _ = started_sender.send(alarm);
            // Ends when released, or when the test drops its `Playbacks`.
            let _ = released
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv();
        },
    );
    (builder, Playbacks { started, release })
}

/// An event's frame, as the service writes it.
fn frame(event: Event) -> Vec<u8> {
    let id = MessageId::new("i351-event").expect("a valid id");
    encode(&Envelope::new(id, Message::Event(event))).expect("the event encodes")
}

fn changed(phase: Phase) -> Event {
    Event::StateChanged {
        state: SessionState {
            phase,
            cycle: 1,
            remaining_ms: 300_000,
            paused: false,
            lock: Some(LockKind::None),
            blocklist_id: Some("work".to_owned()),
            preset: Some(PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset")),
            started_at_unix_ms: Some(1_800_000_000_000),
            session_remaining_ms: Some(1_000_000),
        },
    }
}

/// Waits until an event of `kind` reaches the interface, with `phase` if it
/// is a state.
fn await_event(events: &mpsc::Receiver<Value>, kind: &str, phase: Option<&str>) {
    loop {
        let payload = events.recv_timeout(WAIT).unwrap_or_else(|_| {
            panic!("no {kind} {phase:?} reached the interface: the event loop is held up")
        });
        if payload["type"] == kind && phase.is_none_or(|phase| payload["state"]["phase"] == phase) {
            return;
        }
    }
}

fn choose_alarm(app: &MockApp, alarm: &str) {
    let texts = json!({
        "focus_title": "Focus",
        "focus_body": "Back to work.",
        "short_break_title": "Short break",
        "short_break_body": "Rest.",
        "long_break_title": "Long break",
        "long_break_body": "Rest longer.",
        "session_complete_title": "Complete",
        "session_complete_body": "Done.",
        "app_blocked_title": "Blocked",
        "app_blocked_body": "{app} was closed.",
    });
    app.invoke(
        "set_notification_texts",
        json!({ "texts": texts, "alarm": alarm }),
    )
    .expect("the texts are accepted");
}

#[test]
fn a_hung_alarm_delays_no_event_and_only_the_newest_alarm_waits_for_it() {
    let pipe = unique_pipe_name("i351-events");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request.message() {
        // No state, so that the first pushed one is the baseline.
        Message::Request(Request::GetState) => {
            let error = Response::Error {
                error: ProtocolError::Internal,
            };
            let response = Envelope::new(request.id().clone(), Message::Response(error));
            vec![encode(&response).expect("the error encodes")]
        }
        // An event after `Subscribed` tells the test the app follows.
        Message::Request(Request::Subscribe) => {
            let mut lines = default_answer(request);
            lines.push(frame(Event::ExtensionStatusChanged {
                browsers: Vec::new(),
            }));
            lines
        }
        _ => default_answer(request),
    });
    let (builder, playbacks) = app_with_fake_player(&pipe);
    let (app, events) = MockApp::start_listening(builder, SERVICE_EVENT);
    await_event(&events, "extension_status_changed", None);

    choose_alarm(&app, "bell");
    service.push(&frame(changed(Phase::Focus)));
    service.push(&frame(changed(Phase::ShortBreak)));
    await_event(&events, "state_changed", Some("short_break"));
    assert_eq!(playbacks.next(), Alarm::Bell, "a new phase plays the alarm");

    // The first playback hangs from here on.
    choose_alarm(&app, "chime");
    service.push(&frame(changed(Phase::Focus)));
    await_event(&events, "state_changed", Some("focus"));
    choose_alarm(&app, "marimba");
    service.push(&frame(changed(Phase::LongBreak)));
    await_event(&events, "state_changed", Some("long_break"));
    choose_alarm(&app, "digital");
    service.push(&frame(Event::SessionEnded {
        outcome: Outcome::Completed,
    }));
    await_event(&events, "session_ended", None);
    // A blocked program's notice is silent.
    service.push(&frame(Event::TargetBlocked {
        event: BlockEvent {
            at_unix_ms: 1_800_000_000_000,
            kind: TargetKind::App,
            target: "game.exe".to_owned(),
        },
    }));
    await_event(&events, "target_blocked", None);
    playbacks.assert_none_starts("never two playbacks at once");

    playbacks.release_one();
    assert_eq!(
        playbacks.next(),
        Alarm::Digital,
        "the newest alarm, the session's end, is the one that waited"
    );
    playbacks.release_one();
    playbacks.assert_none_starts("the older waiting alarms are dropped");
}

#[test]
fn play_alarm_answers_while_the_playback_hangs() {
    let pipe = unique_pipe_name("i351-preview");
    let (builder, playbacks) = app_with_fake_player(&pipe);
    let app = MockApp::start(builder);
    let play = |alarm: &str| app.invoke("play_alarm", json!({ "alarm": alarm }));

    assert_eq!(play("bell"), Ok(Value::Null));
    assert_eq!(playbacks.next(), Alarm::Bell);
    for alarm in ["chime", "marimba", "none"] {
        assert_eq!(play(alarm), Ok(Value::Null), "{alarm}");
    }
    playbacks.assert_none_starts("never two playbacks at once");

    playbacks.release_one();
    assert_eq!(playbacks.next(), Alarm::Marimba, "`none` is never played");
    playbacks.release_one();
    playbacks.assert_none_starts("only one alarm waits");

    assert_eq!(play("digital"), Ok(Value::Null));
    assert_eq!(playbacks.next(), Alarm::Digital, "later alarms still play");
}
