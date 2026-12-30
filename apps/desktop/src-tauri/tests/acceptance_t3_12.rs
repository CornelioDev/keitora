// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.12, Rust part: native notifications. Test depth:
//! critical (a new plugin and a new local Tauri command). The frontend half,
//! the texts the interface sends, is in
//! `apps/desktop/tests/acceptance/t3-12-notifications.spec.ts`; the new
//! command's binding is in the amended `t3-1-bindings.spec.ts`, T-3.1's
//! `committed_bindings_are_what_the_rust_code_generates` keeps the committed
//! bindings in step, and `t3-1-permissions.spec.ts` keeps the capability as
//! it is (no `notification:*` permission for the interface).
//!
//! Roadmap: "Native notifications (`tauri-plugin-notification`) on phase
//! change and when an app is blocked; a 'Sound on phase change' switch in
//! Settings." The design the orchestrator fixed for it, as ADR-0025 did for
//! the tray: Rust owns the notifications. It already reads every event of
//! the service, so it decides when to notify ([`Notifier`]) and shows the
//! toast through the plugin's Rust API; the interface only sends the texts,
//! in its language, and the sound switch, through one local command,
//! `set_notification_texts`, which sends nothing to the service.
//!
//! Amended in T-6.15: the alarm the user chose ([`Alarm`]) replaces the
//! switch, so `alarm` takes the place of `sound` in the command, in
//! [`Notifier::set_texts`] and in [`Notice`]. When it notifies, and with
//! which texts, is unchanged. The alarms are in `acceptance_t6_15.rs`.
//!
//! # Criteria covered
//!
//! - **NT-1** A phase change notifies: a `state_changed` whose phase is
//!   active and differs from the previous active phase (focus → short or
//!   long break, break → focus), with that phase's title and body. Nothing
//!   for the first state seen (it only sets the baseline), the first state
//!   after the subscription is forgotten (`forget_state`, called when it
//!   ends or reconnects), a start from idle, a pause or a resume, or a stop
//!   (any state with phase `idle`).
//!   - `entering_a_break_or_going_back_to_focus_notifies_with_that_phase_s_texts`
//!   - `the_first_state_and_the_first_after_a_reconnection_only_set_the_baseline`
//!   - `a_start_a_pause_a_resume_or_a_stop_notifies_nothing`
//! - **NT-2** `session_ended` with outcome `completed` notifies "session
//!   complete"; `stopped` notifies nothing.
//!   - `a_completed_session_notifies_and_a_stopped_one_does_not`
//! - **NT-3** `target_blocked` of kind `app` notifies "app blocked", its
//!   body naming the program in place of `{app}`; kind `site` notifies
//!   nothing (the extension shows its own page, F4). At most one notice per
//!   program name per 30 seconds, measured on the app's own clock (the
//!   `at` given to `observe`), not on the event's `at_unix_ms`; another
//!   program still notifies within those 30 seconds.
//!   - `a_blocked_app_notifies_with_its_name_and_a_blocked_site_does_not`
//!   - `a_program_blocked_again_within_30_seconds_notifies_only_once`
//! - **NT-4** A very long program name (it comes from the service) still
//!   gives a bounded body: at most [`BODY_UNITS`] UTF-16 units, whatever
//!   template `set_notification_texts` accepted, and the start of the name
//!   is still in it.
//!   - `a_very_long_program_name_still_gives_a_bounded_body`
//! - **NT-5** Sound: phase-change and session-complete notices carry the
//!   alarm the user chose, or none; app-blocked notices are always silent.
//!   - `phase_and_completion_notices_carry_the_chosen_alarm_and_blocks_are_silent`
//! - **NT-6** Before any texts arrive, nothing notifies.
//!   - `nothing_notifies_before_the_interface_sends_its_texts`
//! - **NT-7** `set_notification_texts` (args `texts` and `alarm`) takes the
//!   interface's texts, resolves with `null` and needs no service (it sends
//!   nothing to it), and the app's notices use them. It refuses bad texts
//!   with the protocol's `validation` error, `{ "code": "validation",
//!   "field": …, "kind": … }`, whose `field` ends with the text's name:
//!   `empty` (blank too), `too_long`, `control_character` (control or
//!   invisible formatting characters, as `set_tray_texts`), or `invalid`
//!   for an `app_blocked_body` without `{app}` exactly once
//!   (case-sensitive), checked after the text's other checks, as
//!   `set_tray_texts` does; a text missing, not a string or unknown, and a
//!   `alarm` missing or unknown, are refused too. A refusal leaves the
//!   texts and the alarm in use as they were; the same holds for
//!   [`Notifier::set_texts`].
//!   - `set_notification_texts_gives_the_app_s_notices_their_texts_without_a_service`
//!   - `set_notification_texts_refuses_blank_long_or_control_texts_and_keeps_the_old_ones`
//!   - `set_notification_texts_refuses_an_app_blocked_body_without_one_app_placeholder`
//!   - `set_notification_texts_refuses_missing_mistyped_or_unknown_fields`
//!   - `a_refused_set_texts_keeps_the_notifier_s_texts_and_alarm`
//! - **NT-8** `configure` registers `tauri-plugin-notification`, through
//!   which the notices are shown.
//!   - `configure_registers_the_notification_plugin`
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// The notifications' texts, in the interface's language, as
//! /// `set_notification_texts` takes them (JSON fields in snake_case, every
//! /// one a string, no other field): `focus_title`, `focus_body`,
//! /// `short_break_title`, `short_break_body`, `long_break_title`,
//! /// `long_break_body`, `session_complete_title`, `session_complete_body`,
//! /// `app_blocked_title`, `app_blocked_body` (with `{app}` once).
//! #[derive(Debug, Clone, serde::Deserialize, specta::Type, …)]
//! pub struct NotificationTexts { … }
//!
//! /// A notification to show.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Notice {
//!     pub title: String,
//!     pub body: String,
//!     /// The alarm that sounds with it; the toast itself is silent.
//!     pub alarm: alarm::Alarm,
//! }
//!
//! /// Decides which of the service's events notify. No OS calls.
//! #[derive(Debug, Default)]
//! pub struct Notifier { … }
//!
//! impl Notifier {
//!     pub fn new() -> Self;
//!     /// Checks `texts` as `set_notification_texts` does; on success uses
//!     /// them and `alarm` from now on, on failure keeps both as they were.
//!     pub fn set_texts(&mut self, texts: NotificationTexts, alarm: alarm::Alarm)
//!         -> Result<(), keitora_ipc::ProtocolError>;
//!     /// The notice for `event`, received at `at`, if it gets one.
//!     pub fn observe(&mut self, event: &keitora_ipc::Event,
//!         at: std::time::Instant) -> Option<Notice>;
//!     /// Forgets the last phase: the subscription ended or reconnected, so
//!     /// the next state only sets the baseline.
//!     pub fn forget_state(&mut self);
//! }
//!
//! /// The notice the app gives for `event` now, from its own notifier (the
//! /// one `set_notification_texts` feeds), as the event subscription asks
//! /// for it before showing it.
//! pub fn notice_for<R: tauri::Runtime>(app: &tauri::AppHandle<R>,
//!     event: &keitora_ipc::Event) -> Option<Notice>;
//! ```
//!
//! and the Tauri command `set_notification_texts`, arguments `texts` (a
//! `NotificationTexts`) and `alarm` (an [`Alarm`]), resolving with `null`,
//! registered by `configure` and listed in the bindings
//! (`commands.setNotificationTexts(texts, alarm)`). It is an app command,
//! so the capability stays as it is.
//!
//! # How they run
//!
//! [`Notifier`] is driven directly, with `Instant`s the tests choose. The
//! command runs on Tauri's mock runtime (`acceptance_desktop/mock_app.rs`)
//! with no service at all, as it must not need one; the app's notices are
//! read with `notice_for` and a `session_ended` event, which needs no
//! baseline. Nothing here shows a real toast.
//!
//! Not covered here, left to the orchestrator's check of the real app and to
//! review: that the event subscription feeds the app's notifier and shows
//! its notices as Windows toasts; that the memory of
//! recently blocked programs stays bounded (it isn't observable from
//! outside).

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file doesn't listen to the app's events")]
mod mock_app;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_desktop_lib::alarm::Alarm;
use keitora_desktop_lib::{Notice, NotificationTexts, Notifier, notice_for};
use keitora_ipc::{
    BlockEvent, Event, Outcome, Phase, ProtocolError, SessionState, TargetKind, ValidationKind,
};
use mock_app::MockApp;
use serde_json::{Value, json};
use tauri_plugin_notification::NotificationExt as _;

/// The most UTF-16 units an app-blocked body may have, whatever the
/// program's name.
const BODY_UNITS: usize = 256;

/// The time a program blocked once mutes its next notices for.
const QUIET: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// The texts as the English interface sends them.
fn en_texts() -> Value {
    json!({
        "focus_title": "Time to focus",
        "focus_body": "Your break is over.",
        "short_break_title": "Short break",
        "short_break_body": "Step away for a few minutes.",
        "long_break_title": "Long break",
        "long_break_body": "Take a longer rest.",
        "session_complete_title": "Session complete",
        "session_complete_body": "Well done: every phase ran to its end.",
        "app_blocked_title": "App blocked",
        "app_blocked_body": "{app} was closed: it's blocked during this session.",
    })
}

/// The texts as the Spanish interface sends them.
fn es_texts() -> Value {
    json!({
        "focus_title": "Hora de concentrarse",
        "focus_body": "Tu descanso ha terminado.",
        "short_break_title": "Descanso corto",
        "short_break_body": "Aléjate unos minutos.",
        "long_break_title": "Descanso largo",
        "long_break_body": "Tómate un descanso más largo.",
        "session_complete_title": "Sesión completada",
        "session_complete_body": "Bien hecho: todas las fases llegaron a su fin.",
        "app_blocked_title": "Aplicación bloqueada",
        "app_blocked_body": "Se cerró {app}: está bloqueada durante esta sesión.",
    })
}

/// Every text `set_notification_texts` takes.
const TEXT_FIELDS: [&str; 10] = [
    "focus_title",
    "focus_body",
    "short_break_title",
    "short_break_body",
    "long_break_title",
    "long_break_body",
    "session_complete_title",
    "session_complete_body",
    "app_blocked_title",
    "app_blocked_body",
];

fn texts(value: Value) -> NotificationTexts {
    serde_json::from_value(value).expect("the fixture texts are NotificationTexts")
}

/// `texts` with `field` set to `text`.
fn with(texts: &Value, field: &str, text: &str) -> Value {
    let mut changed = texts.clone();
    changed[field] = json!(text);
    changed
}

/// A notifier with the English texts and the alarm `alarm`.
fn notifier(alarm: Alarm) -> Notifier {
    let mut notifier = Notifier::new();
    notifier
        .set_texts(texts(en_texts()), alarm)
        .expect("the English texts are accepted");
    notifier
}

fn state(phase: Phase, paused: bool) -> SessionState {
    let active = phase != Phase::Idle;
    SessionState {
        phase,
        cycle: u32::from(active),
        remaining_ms: if active { 300_000 } else { 0 },
        paused,
        lock: active.then_some(LockKind::None),
        blocklist_id: active.then(|| "work".to_owned()),
        preset: active.then(|| PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset")),
        started_at_unix_ms: active.then_some(1_800_000_000_000),
        session_remaining_ms: active.then_some(1_000_000),
    }
}

fn changed(phase: Phase) -> Event {
    Event::StateChanged {
        state: state(phase, false),
    }
}

fn paused(phase: Phase) -> Event {
    Event::StateChanged {
        state: state(phase, true),
    }
}

fn ended(outcome: Outcome) -> Event {
    Event::SessionEnded { outcome }
}

/// A `target_blocked` event, always with the same `at_unix_ms`: the 30
/// seconds are measured on the app's clock, not the service's.
fn blocked(kind: TargetKind, target: &str) -> Event {
    Event::TargetBlocked {
        event: BlockEvent {
            at_unix_ms: 1_800_000_000_000,
            kind,
            target: target.to_owned(),
        },
    }
}

fn notice(title: &str, body: &str, alarm: Alarm) -> Notice {
    Notice {
        title: title.to_owned(),
        body: body.to_owned(),
        alarm,
    }
}

/// The field and kind of a `validation` error, failing on any other error.
fn validation(error: ProtocolError) -> (String, ValidationKind) {
    match error {
        ProtocolError::Validation { field, kind } => (field, kind),
        other => panic!("not a validation error: {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// NT-1: phase changes
// ---------------------------------------------------------------------------

#[test]
fn entering_a_break_or_going_back_to_focus_notifies_with_that_phase_s_texts() {
    let mut n = notifier(Alarm::Bell);
    let t = Instant::now();
    assert_eq!(n.observe(&changed(Phase::Focus), t), None, "the baseline");

    assert_eq!(
        n.observe(&changed(Phase::ShortBreak), t),
        Some(notice(
            "Short break",
            "Step away for a few minutes.",
            Alarm::Bell
        )),
        "focus → short break"
    );
    assert_eq!(
        n.observe(&changed(Phase::Focus), t),
        Some(notice("Time to focus", "Your break is over.", Alarm::Bell)),
        "short break → focus"
    );
    assert_eq!(
        n.observe(&changed(Phase::LongBreak), t),
        Some(notice("Long break", "Take a longer rest.", Alarm::Bell)),
        "focus → long break"
    );
    assert_eq!(
        n.observe(&changed(Phase::Focus), t),
        Some(notice("Time to focus", "Your break is over.", Alarm::Bell)),
        "long break → focus"
    );
}

#[test]
fn the_first_state_and_the_first_after_a_reconnection_only_set_the_baseline() {
    let mut n = notifier(Alarm::Bell);
    let t = Instant::now();
    assert_eq!(
        n.observe(&changed(Phase::ShortBreak), t),
        None,
        "the first state seen is only the baseline, even mid-session"
    );
    assert!(
        n.observe(&changed(Phase::Focus), t).is_some(),
        "then a change notifies"
    );

    n.forget_state();
    assert_eq!(
        n.observe(&changed(Phase::LongBreak), t),
        None,
        "the first state after the subscription reconnects is only the baseline"
    );
    assert!(
        n.observe(&changed(Phase::Focus), t).is_some(),
        "then a change notifies again"
    );
}

#[test]
fn a_start_a_pause_a_resume_or_a_stop_notifies_nothing() {
    let mut n = notifier(Alarm::Bell);
    let t = Instant::now();
    assert_eq!(n.observe(&changed(Phase::Idle), t), None, "the baseline");
    assert_eq!(
        n.observe(&changed(Phase::Focus), t),
        None,
        "a start from idle: the user just clicked"
    );
    assert_eq!(n.observe(&paused(Phase::Focus), t), None, "a pause");
    assert_eq!(n.observe(&changed(Phase::Focus), t), None, "a resume");
    assert_eq!(
        n.observe(&changed(Phase::Focus), t),
        None,
        "the same phase again"
    );
    assert_eq!(n.observe(&changed(Phase::Idle), t), None, "a stop");
    assert_eq!(
        n.observe(&changed(Phase::ShortBreak), t),
        None,
        "a new session from idle, whatever its first phase"
    );
    assert_eq!(
        n.observe(&paused(Phase::ShortBreak), t),
        None,
        "a pause in a break"
    );
    assert_eq!(n.observe(&ended(Outcome::Stopped), t), None, "a stop");
}

// ---------------------------------------------------------------------------
// NT-2: the end of a session
// ---------------------------------------------------------------------------

#[test]
fn a_completed_session_notifies_and_a_stopped_one_does_not() {
    let mut n = notifier(Alarm::Bell);
    let t = Instant::now();
    assert_eq!(
        n.observe(&ended(Outcome::Completed), t),
        Some(notice(
            "Session complete",
            "Well done: every phase ran to its end.",
            Alarm::Bell
        ))
    );
    assert_eq!(n.observe(&ended(Outcome::Stopped), t), None);
}

// ---------------------------------------------------------------------------
// NT-3, NT-4: blocked programs
// ---------------------------------------------------------------------------

#[test]
fn a_blocked_app_notifies_with_its_name_and_a_blocked_site_does_not() {
    let mut n = notifier(Alarm::Bell);
    let t = Instant::now();
    assert_eq!(
        n.observe(&blocked(TargetKind::App, "steam.exe"), t),
        Some(notice(
            "App blocked",
            "steam.exe was closed: it's blocked during this session.",
            Alarm::None
        ))
    );
    assert_eq!(
        n.observe(&blocked(TargetKind::Site, "youtube.com"), t),
        None,
        "the extension shows its own page for a site"
    );
}

#[test]
fn a_program_blocked_again_within_30_seconds_notifies_only_once() {
    let mut n = notifier(Alarm::Bell);
    let t0 = Instant::now();
    assert!(
        n.observe(&blocked(TargetKind::App, "steam.exe"), t0)
            .is_some()
    );

    for later in [
        Duration::ZERO,
        Duration::from_secs(1),
        QUIET - Duration::from_secs(1),
    ] {
        assert_eq!(
            n.observe(&blocked(TargetKind::App, "steam.exe"), t0 + later),
            None,
            "steam.exe again {later:?} later: the process monitor may kill a relaunching \
             program many times"
        );
    }
    assert!(
        n.observe(
            &blocked(TargetKind::App, "discord.exe"),
            t0 + Duration::from_secs(2)
        )
        .is_some(),
        "another program still notifies"
    );
    assert!(
        n.observe(
            &blocked(TargetKind::App, "steam.exe"),
            t0 + QUIET + Duration::from_secs(1)
        )
        .is_some(),
        "the same program notifies again once 30 seconds have passed"
    );
}

#[test]
fn a_very_long_program_name_still_gives_a_bounded_body() {
    let t = Instant::now();
    let mut accepted = 0_u32;
    for filler in ["a", "é", "🍅"] {
        for pad in [10, 60, 120, 200, 250, 400, 1_000] {
            let template = format!("{} {{app}}", filler.repeat(pad));
            let mut n = Notifier::new();
            if n.set_texts(
                texts(with(&en_texts(), "app_blocked_body", &template)),
                Alarm::Bell,
            )
            .is_err()
            {
                continue;
            }
            accepted += 1;
            for (i, name) in ["x".repeat(10_000), "🍅".repeat(5_000)]
                .into_iter()
                .enumerate()
            {
                // A new name each time, so the 30 seconds never mute it.
                let name = format!("{i}{name}");
                let body = n
                    .observe(&blocked(TargetKind::App, &name), t)
                    .expect("a blocked app notifies")
                    .body;
                let units = body.encode_utf16().count();
                assert!(
                    units <= BODY_UNITS,
                    "a template of {pad} × {filler:?} and a {}-character name give a body \
                     of {units} UTF-16 units",
                    name.chars().count()
                );
                let start: String = name.chars().take(8).collect();
                assert!(
                    body.contains(&start),
                    "the body still names the program: {body:?}"
                );
            }
        }
    }
    assert!(
        accepted >= 3,
        "short templates are accepted in every alphabet (only {accepted} were)"
    );
}

// ---------------------------------------------------------------------------
// NT-5, NT-6: sound, and no texts
// ---------------------------------------------------------------------------

#[test]
fn phase_and_completion_notices_carry_the_chosen_alarm_and_blocks_are_silent() {
    for alarm in [Alarm::Bell, Alarm::None] {
        let mut n = notifier(alarm);
        let t = Instant::now();
        assert_eq!(n.observe(&changed(Phase::Focus), t), None, "the baseline");
        let phase = n
            .observe(&changed(Phase::ShortBreak), t)
            .expect("a phase notice");
        assert_eq!(phase.alarm, alarm, "a phase change");
        let done = n
            .observe(&ended(Outcome::Completed), t)
            .expect("a completion notice");
        assert_eq!(done.alarm, alarm, "a completed session");
        let app = n
            .observe(&blocked(TargetKind::App, "steam.exe"), t)
            .expect("a block notice");
        assert_eq!(
            app.alarm,
            Alarm::None,
            "a blocked app is always silent, with the alarm {alarm:?}"
        );
    }
}

#[test]
fn nothing_notifies_before_the_interface_sends_its_texts() {
    let mut n = Notifier::new();
    let t = Instant::now();
    for event in [
        changed(Phase::Focus),
        changed(Phase::ShortBreak),
        changed(Phase::Focus),
        ended(Outcome::Completed),
        blocked(TargetKind::App, "steam.exe"),
    ] {
        assert_eq!(n.observe(&event, t), None, "{event:?} before any texts");
    }
}

// ---------------------------------------------------------------------------
// NT-7: the texts
// ---------------------------------------------------------------------------

/// The app's notice for a completed session, which needs no baseline.
fn completion(app: &MockApp) -> Option<Notice> {
    notice_for(app.handle(), &ended(Outcome::Completed))
}

fn set_texts(app: &MockApp, texts: Value, alarm: Value) -> Result<Value, Value> {
    app.invoke(
        "set_notification_texts",
        json!({ "texts": texts, "alarm": alarm }),
    )
}

/// Checks that `answer` is the protocol's `validation` error for the text
/// `field`, of `kind`.
fn assert_refused(answer: Result<Value, Value>, field: &str, kind: &str, what: &str) {
    let error = match answer {
        Ok(value) => panic!("{what}: should be refused, but resolved with {value}"),
        Err(error) => error,
    };
    assert_eq!(
        error.get("code").and_then(Value::as_str),
        Some("validation"),
        "{what}: refused with the protocol's validation error, got {error}"
    );
    let named = error.get("field").and_then(Value::as_str).unwrap_or("");
    assert!(
        named.ends_with(field),
        "{what}: the error names the text `{field}`, got {error}"
    );
    assert_eq!(
        error.get("kind").and_then(Value::as_str),
        Some(kind),
        "{what}: the error says why, got {error}"
    );
}

#[test]
fn set_notification_texts_gives_the_app_s_notices_their_texts_without_a_service() {
    let app = MockApp::without_service("texts-accepted");
    assert_eq!(completion(&app), None, "no notice before the texts arrive");

    assert_eq!(
        set_texts(&app, en_texts(), json!("bell")),
        Ok(Value::Null),
        "accepted with no service running: nothing is sent to it"
    );
    assert_eq!(
        completion(&app),
        Some(notice(
            "Session complete",
            "Well done: every phase ran to its end.",
            Alarm::Bell
        ))
    );

    assert_eq!(
        set_texts(&app, es_texts(), json!("none")),
        Ok(Value::Null),
        "sent again when the language or the alarm changes"
    );
    assert_eq!(
        completion(&app),
        Some(notice(
            "Sesión completada",
            "Bien hecho: todas las fases llegaron a su fin.",
            Alarm::None
        ))
    );
}

#[test]
fn set_notification_texts_refuses_blank_long_or_control_texts_and_keeps_the_old_ones() {
    let app = MockApp::without_service("texts-refused");
    assert_eq!(set_texts(&app, en_texts(), json!("bell")), Ok(Value::Null));
    let kept = completion(&app);
    assert!(kept.is_some());

    let long = "x".repeat(1_000);
    for field in TEXT_FIELDS {
        let placeholder = if field == "app_blocked_body" {
            "{app} "
        } else {
            ""
        };
        for (text, kind) in [
            (String::new(), "empty"),
            (format!("{placeholder}   "), "empty"),
            (format!("{placeholder}{long}"), "too_long"),
            (format!("{placeholder}Line\nbreak"), "control_character"),
            (format!("{placeholder}Nul\u{0}"), "control_character"),
            (
                format!("{placeholder}\u{202E}exe.evil"),
                "control_character",
            ),
            (
                format!("{placeholder}zero\u{200B}width"),
                "control_character",
            ),
        ] {
            if field == "app_blocked_body" && kind == "empty" && !text.is_empty() {
                // "{app}   " isn't blank; the placeholder alone is a text.
                continue;
            }
            let what = format!("`{field}` set to {text:?}");
            assert_refused(
                set_texts(&app, with(&es_texts(), field, &text), json!("none")),
                field,
                kind,
                &what,
            );
            assert_eq!(
                completion(&app),
                kept,
                "{what}: refused, so the English texts and the alarm stay"
            );
        }
    }
}

#[test]
fn set_notification_texts_refuses_an_app_blocked_body_without_one_app_placeholder() {
    let app = MockApp::without_service("texts-placeholder");
    assert_eq!(set_texts(&app, en_texts(), json!("bell")), Ok(Value::Null));
    let kept = completion(&app);
    for text in [
        "The program was closed.",
        "{App} was closed.",
        "{app} and {app} were closed.",
        "{ app } was closed.",
    ] {
        let what = format!("`app_blocked_body` set to {text:?}");
        assert_refused(
            set_texts(
                &app,
                with(&es_texts(), "app_blocked_body", text),
                json!("none"),
            ),
            "app_blocked_body",
            "invalid",
            &what,
        );
        assert_eq!(completion(&app), kept, "{what}: the old texts stay");
    }
}

#[test]
fn set_notification_texts_refuses_missing_mistyped_or_unknown_fields() {
    let app = MockApp::without_service("texts-shape");
    assert_eq!(set_texts(&app, en_texts(), json!("bell")), Ok(Value::Null));
    let kept = completion(&app);

    for field in TEXT_FIELDS {
        let mut missing = es_texts();
        missing
            .as_object_mut()
            .expect("the texts are an object")
            .remove(field);
        assert!(
            set_texts(&app, missing, json!("none")).is_err(),
            "texts without `{field}` are refused"
        );
        let mut mistyped = es_texts();
        mistyped[field] = json!(42);
        assert!(
            set_texts(&app, mistyped, json!("none")).is_err(),
            "a `{field}` that isn't a string is refused"
        );
    }
    let mut unknown = es_texts();
    unknown["extra"] = json!("text");
    assert!(
        set_texts(&app, unknown, json!("none")).is_err(),
        "an unknown text is refused"
    );
    for alarm in [json!("Bell"), json!("siren"), json!(true), json!(null)] {
        assert!(
            set_texts(&app, es_texts(), alarm.clone()).is_err(),
            "{alarm} isn't an alarm"
        );
    }
    assert!(
        app.invoke("set_notification_texts", json!({ "texts": es_texts() }))
            .is_err(),
        "a call without the alarm is refused"
    );
    assert!(
        app.invoke("set_notification_texts", json!({ "alarm": "none" }))
            .is_err(),
        "a call without the texts is refused"
    );
    assert_eq!(completion(&app), kept, "the old texts and alarm stay");
}

#[test]
fn a_refused_set_texts_keeps_the_notifier_s_texts_and_alarm() {
    let mut n = notifier(Alarm::Bell);
    let refused = n
        .set_texts(texts(with(&es_texts(), "focus_title", " ")), Alarm::None)
        .expect_err("a blank title is refused");
    let (field, kind) = validation(refused);
    assert!(
        field.ends_with("focus_title"),
        "the error names the text: {field}"
    );
    assert_eq!(kind, ValidationKind::Empty);

    let t = Instant::now();
    assert_eq!(
        n.observe(&ended(Outcome::Completed), t),
        Some(notice(
            "Session complete",
            "Well done: every phase ran to its end.",
            Alarm::Bell
        )),
        "the English texts and the alarm stay"
    );
}

// ---------------------------------------------------------------------------
// NT-8: the plugin
// ---------------------------------------------------------------------------

#[test]
fn configure_registers_the_notification_plugin() {
    let app = MockApp::without_service("plugin");
    let registered = catch_unwind(AssertUnwindSafe(|| {
        let _ = app.handle().notification();
    }));
    assert!(
        registered.is_ok(),
        "the app built by `configure` has tauri-plugin-notification"
    );
}
