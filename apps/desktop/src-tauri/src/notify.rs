// SPDX-License-Identifier: MIT OR Apache-2.0

//! Native notifications (T-3.12): a Windows toast when a session moves to a
//! break or back to focus, when it completes, and when a blocked program is
//! closed. They are built like the tray (ADR-0025): Rust owns them, and the
//! interface only gives their words.
//!
//! - **When.** The event subscription (`crate::events`) shows each
//!   service event to the app's [`Notifier`] ([`notice_for`]), which decides
//!   whether it gets a [`Notice`]. It never calls the operating system, so it
//!   is tested on its own.
//! - **Its words.** Rust has no translations, so the interface sends every
//!   text, and the "Sound on phase change" switch, with the local command
//!   [`set_notification_texts`] when it starts, when its language changes and
//!   when the switch changes. Until then nothing notifies.
//! - **How.** [`show`] hands a notice to `tauri-plugin-notification`'s Rust
//!   API. The interface gets no `notification:*` permission, so it can't
//!   show a toast of its own.
//! - **Sound.** The plugin passes a sound name to `notify-rust`, which turns
//!   it into a `tauri-winrt-notification` sound: the name `"Default"` is
//!   `Sound::Default`, which writes no `<audio>` element in the toast's XML,
//!   so Windows plays its default notification sound; no name is no sound,
//!   which writes `<audio silent="true"/>`. Checked in notify-rust 4.19
//!   (`windows.rs`, `build_toast`) and tauri-winrt-notification 0.8
//!   (`Toast::create_template`'s "audio" part).

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use keitora_ipc::{
    Event, Outcome, Phase, ProtocolError, Request, Response, TargetKind, ValidationKind,
};
use serde::Deserialize;
use specta::Type;
use tauri::{AppHandle, Manager as _, Runtime, State};
use tauri_plugin_notification::NotificationExt as _;

use crate::client::Client;
use crate::error::CommandError;
use crate::tray::{check_text, is_invisible_format, refused};

/// The placeholder `app_blocked_body` has for the program's name.
const APP: &str = "{app}";

/// The most UTF-16 units of a title.
const TITLE_MAX: usize = 64;

/// The most UTF-16 units of a body, and of an app-blocked body once the
/// program's name is in it.
const BODY_MAX: usize = 256;

/// The most UTF-16 units of the `app_blocked_body` template, `{app}`
/// included. The rest of [`BODY_MAX`], at least 101 units, is for the name.
const TEMPLATE_MAX: usize = 160;

/// What a shortened program name ends with.
const ELLIPSIS: char = '…';

/// What a control or invisible formatting character in a program's name
/// shows as.
const REPLACEMENT: char = '\u{FFFD}';

/// How long a program's notice mutes the next ones for the same program:
/// the process monitor may close a program that relaunches itself many
/// times in a row.
const QUIET: Duration = Duration::from_secs(30);

/// The most programs muted at once. A block of a new program while this
/// many are muted shows nothing, which keeps the memory bounded.
const MUTED_MAX: usize = 64;

/// The sound name that asks for Windows' default notification sound (see
/// the module's documentation).
const DEFAULT_SOUND: &str = "Default";

// A shortened name keeps at least its first 8 characters, each at most two
// UTF-16 units, and the ellipsis.
const _: () = assert!(
    8 * 2 + ELLIPSIS.len_utf16() <= BODY_MAX - (TEMPLATE_MAX - APP.len()),
    "an app-blocked body must have room for the start of the name"
);

/// The notifications' texts, in the interface's language, as
/// `set_notification_texts` takes them: every field a string, under its
/// `snake_case` name, and no other field.
///
/// `app_blocked_body` is a template in which the program's name takes the
/// place of `{app}`. `set_notification_texts` refuses texts that are blank,
/// too long or hold a control or invisible formatting character, as
/// `set_tray_texts` does, and an `app_blocked_body` without `{app}` exactly
/// once.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct NotificationTexts {
    /// The title when a break ends: "Time to focus".
    focus_title: String,
    /// The body when a break ends.
    focus_body: String,
    /// The title when a short break starts.
    short_break_title: String,
    /// The body when a short break starts.
    short_break_body: String,
    /// The title when the long break starts.
    long_break_title: String,
    /// The body when the long break starts.
    long_break_body: String,
    /// The title when a session completes.
    session_complete_title: String,
    /// The body when a session completes.
    session_complete_body: String,
    /// The title when a blocked program is closed.
    app_blocked_title: String,
    /// The body when a blocked program is closed, with `{app}` once.
    app_blocked_body: String,
}

impl NotificationTexts {
    /// Checks every text against the limits of this module.
    ///
    /// # Errors
    ///
    /// The protocol's `validation` error for the first text that fails, with
    /// `field` set to `texts.<name>` and `kind` to `empty`, `too_long`,
    /// `control_character`, or `invalid` for an `app_blocked_body` that
    /// doesn't have `{app}` exactly once.
    fn validate(&self) -> Result<(), ProtocolError> {
        for (name, text, max) in [
            ("focus_title", &self.focus_title, TITLE_MAX),
            ("focus_body", &self.focus_body, BODY_MAX),
            ("short_break_title", &self.short_break_title, TITLE_MAX),
            ("short_break_body", &self.short_break_body, BODY_MAX),
            ("long_break_title", &self.long_break_title, TITLE_MAX),
            ("long_break_body", &self.long_break_body, BODY_MAX),
            (
                "session_complete_title",
                &self.session_complete_title,
                TITLE_MAX,
            ),
            (
                "session_complete_body",
                &self.session_complete_body,
                BODY_MAX,
            ),
            ("app_blocked_title", &self.app_blocked_title, TITLE_MAX),
            ("app_blocked_body", &self.app_blocked_body, TEMPLATE_MAX),
        ] {
            check_text(name, text, max)?;
        }
        if self.app_blocked_body.matches(APP).count() != 1 {
            return Err(refused("app_blocked_body", ValidationKind::Invalid));
        }
        Ok(())
    }

    /// The app-blocked body for the program `name`, at most [`BODY_MAX`]
    /// UTF-16 units: a name too long for the room left is shortened.
    fn app_blocked_body(&self, name: &str) -> String {
        let template_units = self.app_blocked_body.encode_utf16().count();
        let room = BODY_MAX.saturating_sub(template_units.saturating_sub(APP.len()));
        self.app_blocked_body
            .replacen(APP, &shown_name(name, room), 1)
    }
}

/// `name` as a notice shows it, in at most `room` UTF-16 units: any control
/// or invisible formatting character becomes U+FFFD, so it can't reorder or
/// hide the text around it, and a name too long ends with an ellipsis.
fn shown_name(name: &str, room: usize) -> String {
    let visible: String = name
        .chars()
        .map(|c| {
            if c.is_control() || is_invisible_format(c) {
                REPLACEMENT
            } else {
                c
            }
        })
        .collect();
    if visible.encode_utf16().count() <= room {
        return visible;
    }
    let limit = room.saturating_sub(ELLIPSIS.len_utf16());
    let mut shown = String::new();
    let mut units: usize = 0;
    for c in visible.chars() {
        units = units.saturating_add(c.len_utf16());
        if units > limit {
            break;
        }
        shown.push(c);
    }
    shown.push(ELLIPSIS);
    shown
}

/// A notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// Its title.
    pub title: String,
    /// Its text.
    pub body: String,
    /// Whether it plays Windows' default notification sound.
    pub sound: bool,
}

/// Decides which of the service's events notify. It calls nothing of the
/// operating system: the app shows its notices.
///
/// - A `state_changed` whose phase is active and differs from the previous
///   active phase gives that phase's notice. The first state seen, and the
///   first after [`Notifier::forget_state`], only set the baseline; a start
///   from idle, a pause, a resume and a stop give nothing.
/// - A `session_ended` that completed gives "session complete".
/// - A `target_blocked` of a program gives "app blocked", silent, at most
///   once per program name every 30 seconds of the `at` given to
///   [`Notifier::observe`]. A blocked site gives nothing: the browser
///   extension shows its own page.
///
/// Before [`Notifier::set_texts`] succeeds, nothing notifies, but the
/// baseline is still kept, so the first change after the texts arrive does.
#[derive(Debug, Default)]
pub struct Notifier {
    /// The texts the interface sent last, once checked.
    texts: Option<NotificationTexts>,
    /// Whether phase and completion notices play a sound.
    sound: bool,
    /// The phase of the latest state; `None` until one is seen.
    phase: Option<Phase>,
    /// Counts the calls to `forget_state`, so that the answer to a
    /// `GetState` sent before one of them is dropped.
    forgets: u64,
    /// The programs whose notice was shown in the last 30 seconds, and when.
    muted: HashMap<String, Instant>,
}

impl Notifier {
    /// A notifier with no texts and no baseline.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks `texts` as `set_notification_texts` does; on success uses them
    /// and `sound` from now on.
    ///
    /// # Errors
    ///
    /// The protocol's `validation` error for the first text that fails (see
    /// [`NotificationTexts`]); the texts and the sound in use stay as they
    /// were.
    pub fn set_texts(
        &mut self,
        texts: NotificationTexts,
        sound: bool,
    ) -> Result<(), ProtocolError> {
        texts.validate()?;
        self.texts = Some(texts);
        self.sound = sound;
        Ok(())
    }

    /// The notice for `event`, received at `at`, if it gets one.
    pub fn observe(&mut self, event: &Event, at: Instant) -> Option<Notice> {
        match event {
            Event::StateChanged { state } => {
                let previous = self.phase.replace(state.phase);
                // From one active phase to another; idle is a start or a stop.
                let changed = previous.is_some_and(|before| {
                    before != Phase::Idle && state.phase != Phase::Idle && before != state.phase
                });
                if !changed {
                    return None;
                }
                let texts = self.texts.as_ref()?;
                let (title, body) = match state.phase {
                    Phase::Focus => (&texts.focus_title, &texts.focus_body),
                    Phase::ShortBreak => (&texts.short_break_title, &texts.short_break_body),
                    Phase::LongBreak => (&texts.long_break_title, &texts.long_break_body),
                    Phase::Idle => return None,
                };
                Some(notice(title, body.clone(), self.sound))
            }
            Event::SessionEnded {
                outcome: Outcome::Completed,
            } => {
                let texts = self.texts.as_ref()?;
                Some(notice(
                    &texts.session_complete_title,
                    texts.session_complete_body.clone(),
                    self.sound,
                ))
            }
            Event::TargetBlocked { event } if event.kind == TargetKind::App => {
                if self.texts.is_none() || !self.unmuted(&event.target, at) {
                    return None;
                }
                let texts = self.texts.as_ref()?;
                Some(notice(
                    &texts.app_blocked_title,
                    texts.app_blocked_body(&event.target),
                    false,
                ))
            }
            _ => None,
        }
    }

    /// Forgets the last phase: the subscription ended or reconnected, so the
    /// next state only sets the baseline.
    pub fn forget_state(&mut self) {
        self.phase = None;
        self.forgets = self.forgets.wrapping_add(1);
    }

    /// Takes the phase of the answer to a `GetState` sent when
    /// `forget_state` had been called `asked_at` times, as the baseline,
    /// unless a state arrived or the subscription ended since.
    fn state_read(&mut self, phase: Phase, asked_at: u64) {
        if self.forgets == asked_at && self.phase.is_none() {
            self.phase = Some(phase);
        }
    }

    /// Whether `program`, blocked at `at`, may notify; if so, mutes it for
    /// the next [`QUIET`].
    fn unmuted(&mut self, program: &str, at: Instant) -> bool {
        self.muted
            .retain(|_, shown| at.saturating_duration_since(*shown) < QUIET);
        if self.muted.contains_key(program) || self.muted.len() >= MUTED_MAX {
            return false;
        }
        self.muted.insert(program.to_owned(), at);
        true
    }
}

fn notice(title: &str, body: String, sound: bool) -> Notice {
    Notice {
        title: title.to_owned(),
        body,
        sound,
    }
}

/// The app's notifier, which `set_notification_texts` feeds and the event
/// subscription asks.
#[derive(Debug, Default)]
pub(crate) struct AppNotifier(Mutex<Notifier>);

impl AppNotifier {
    fn notifier(&self) -> MutexGuard<'_, Notifier> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes the notifications' texts in the interface's language, and whether
/// phase and completion notices play a sound. Sends nothing to the service.
///
/// Every text is checked first (see `NotificationTexts`), and texts that
/// fail are refused with the protocol's `validation` error, leaving the
/// texts and the sound in use as they were.
#[tauri::command]
pub(crate) fn set_notification_texts(
    notifier: State<'_, AppNotifier>,
    texts: NotificationTexts,
    sound: bool,
) -> Result<(), CommandError> {
    notifier.notifier().set_texts(texts, sound)?;
    Ok(())
}

/// The notice the app gives for `event` now, from its own notifier (the one
/// `set_notification_texts` feeds), as the event subscription asks for it
/// before showing it.
pub fn notice_for<R: Runtime>(app: &AppHandle<R>, event: &Event) -> Option<Notice> {
    app.try_state::<AppNotifier>()?
        .notifier()
        .observe(event, Instant::now())
}

/// Shows `notice` as a Windows toast, with the default notification sound
/// or none. A toast that can't be shown is dropped: nothing else depends on
/// it.
pub(crate) fn show<R: Runtime>(app: &AppHandle<R>, notice: Notice) {
    let mut builder = app
        .notification()
        .builder()
        .title(notice.title)
        .body(notice.body);
    if notice.sound {
        builder = builder.sound(DEFAULT_SOUND);
    }
    let _ = builder.show();
}

/// Forgets the phase, as the subscription ended.
pub(crate) fn forget_state<R: Runtime>(app: &AppHandle<R>) {
    if let Some(notifier) = app.try_state::<AppNotifier>() {
        notifier.notifier().forget_state();
    }
}

/// Asks the service for the state, as the subscription has just connected,
/// and takes its phase as the baseline if no state arrived meanwhile. So the
/// first phase change after the app starts mid-session notifies too.
pub(crate) fn read_state<R: Runtime>(app: &AppHandle<R>) {
    let Some(asked_at) = app
        .try_state::<AppNotifier>()
        .map(|notifier| notifier.notifier().forgets)
    else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Some(notifier), Some(client)) =
            (app.try_state::<AppNotifier>(), app.try_state::<Client>())
        else {
            return;
        };
        if let Ok(Response::State { state }) = client.request(Request::GetState).await {
            notifier.notifier().state_read(state.phase, asked_at);
        }
    });
}

#[cfg(test)]
mod tests {
    use keitora_ipc::{BlockEvent, SessionState};
    use serde_json::json;

    use super::*;

    fn texts(app_blocked_body: &str) -> NotificationTexts {
        serde_json::from_value(json!({
            "focus_title": "Focus",
            "focus_body": "Back to work.",
            "short_break_title": "Short break",
            "short_break_body": "Rest.",
            "long_break_title": "Long break",
            "long_break_body": "Rest longer.",
            "session_complete_title": "Complete",
            "session_complete_body": "Done.",
            "app_blocked_title": "Blocked",
            "app_blocked_body": app_blocked_body,
        }))
        .expect("valid texts")
    }

    fn state(phase: Phase) -> Event {
        Event::StateChanged {
            state: SessionState {
                phase,
                cycle: 1,
                remaining_ms: 1_000,
                paused: false,
                lock: None,
                blocklist_id: None,
                preset: None,
                started_at_unix_ms: None,
                session_remaining_ms: None,
            },
        }
    }

    fn blocked(target: &str) -> Event {
        Event::TargetBlocked {
            event: BlockEvent {
                at_unix_ms: 0,
                kind: TargetKind::App,
                target: target.to_owned(),
            },
        }
    }

    #[test]
    fn a_name_that_fits_is_kept_whole_and_a_long_one_is_cut_with_an_ellipsis() {
        assert_eq!(shown_name("steam.exe", 9), "steam.exe");
        assert_eq!(shown_name("steam.exe", 8), "steam.e…");
        assert_eq!(shown_name("🍅🍅🍅", 5), "🍅🍅…");
        assert_eq!(shown_name("🍅🍅🍅", 4), "🍅…");
        assert_eq!(shown_name("", 4), "");
    }

    #[test]
    fn control_and_invisible_characters_in_a_name_are_replaced() {
        assert_eq!(shown_name("a\u{202E}exe.b\n", 20), "a\u{FFFD}exe.b\u{FFFD}");
    }

    #[test]
    fn the_longest_template_still_leaves_room_for_the_name() {
        let template = format!("{}{APP}", "a".repeat(TEMPLATE_MAX - APP.len()));
        let texts = texts(&template);
        assert!(texts.validate().is_ok());
        let body = texts.app_blocked_body(&"n".repeat(1_000));
        assert_eq!(body.encode_utf16().count(), BODY_MAX);
        assert!(body.ends_with(ELLIPSIS));
    }

    #[test]
    fn a_state_read_sets_the_baseline_only_if_none_arrived_since() {
        let mut notifier = Notifier::new();
        notifier
            .set_texts(texts("{app} closed."), true)
            .expect("valid texts");
        let t = Instant::now();

        notifier.state_read(Phase::Focus, notifier.forgets);
        assert!(
            notifier.observe(&state(Phase::ShortBreak), t).is_some(),
            "the answer was the baseline"
        );

        let asked_at = notifier.forgets;
        notifier.forget_state();
        notifier.state_read(Phase::Focus, asked_at);
        assert_eq!(
            notifier.observe(&state(Phase::LongBreak), t),
            None,
            "an answer from before the subscription ended is dropped"
        );

        notifier.forget_state();
        let asked_at = notifier.forgets;
        assert_eq!(notifier.observe(&state(Phase::Focus), t), None);
        notifier.state_read(Phase::ShortBreak, asked_at);
        assert!(
            notifier.observe(&state(Phase::ShortBreak), t).is_some(),
            "a state that arrived first is kept over the answer"
        );
    }

    #[test]
    fn the_muted_programs_are_bounded() {
        let mut notifier = Notifier::new();
        notifier
            .set_texts(texts("{app} closed."), true)
            .expect("valid texts");
        let t = Instant::now();
        for n in 0..MUTED_MAX {
            assert!(notifier.observe(&blocked(&format!("{n}.exe")), t).is_some());
        }
        assert_eq!(
            notifier.observe(&blocked("one-too-many.exe"), t),
            None,
            "too many programs muted at once"
        );
        assert_eq!(notifier.muted.len(), MUTED_MAX);
        assert!(
            notifier.observe(&blocked("later.exe"), t + QUIET).is_some(),
            "the old entries are pruned once their 30 seconds have passed"
        );
        assert_eq!(notifier.muted.len(), 1);
    }
}
