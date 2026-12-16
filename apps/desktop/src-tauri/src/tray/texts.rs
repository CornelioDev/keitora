// SPDX-License-Identifier: MIT OR Apache-2.0

//! The tray's texts, which the interface sends in its language
//! (`set_tray_texts`), and the checks they pass before the tray uses them.
//!
//! Rust has no translations, so every word the tray shows comes from here.
//! The limits make sure that whatever is accepted gives a tooltip Windows
//! shows whole, at most [`TOOLTIP_MAX`] UTF-16 units, with the time in it:
//!
//! - a template (`tooltip`, `tooltip_paused`) has `{phase}` and `{time}`
//!   once each, and at most [`TEMPLATE_MAX`] units with them;
//! - a phase name has at most [`PHASE_MAX`] units, and the time at most
//!   [`TIME_MAX`] (any `u64` of milliseconds as `mm:ss`);
//! - so a filled template has at most `TEMPLATE_MAX - 13 + PHASE_MAX +
//!   TIME_MAX` = 127 units, and `tooltip_idle`, used as it is, at most
//!   [`TOOLTIP_MAX`].
//!
//! Menu labels have at most [`LABEL_MAX`] units. No text may be blank or
//! hold a control character, which a menu or a tooltip would show as a box
//! or a line break.

use keitora_ipc::{ProtocolError, ValidationKind};
use serde::Deserialize;
use specta::Type;

/// The placeholder a template has for the phase's name.
pub(super) const PHASE: &str = "{phase}";

/// The placeholder a template has for the time left.
pub(super) const TIME: &str = "{time}";

/// The most UTF-16 units a Windows tray tooltip shows: `szTip` holds 128,
/// the last one for the terminating null.
pub(super) const TOOLTIP_MAX: usize = 127;

/// The most UTF-16 units of a template, its placeholders included.
const TEMPLATE_MAX: usize = 90;

/// The most UTF-16 units of a phase's name.
const PHASE_MAX: usize = 32;

/// The most UTF-16 units the time can take: `u64::MAX` milliseconds is
/// 307445734561825 minutes, so 15 digits, the colon and two more.
const TIME_MAX: usize = 18;

/// The most UTF-16 units of a menu label.
const LABEL_MAX: usize = 64;

// What the limits above promise, checked when the crate compiles.
const _: () = assert!(
    TEMPLATE_MAX - PHASE.len() - TIME.len() + PHASE_MAX + TIME_MAX <= TOOLTIP_MAX,
    "a filled template must fit in a tooltip"
);

/// The tray's texts, in the interface's language, as `set_tray_texts` takes
/// them: every field a string, under its `snake_case` name.
///
/// `tooltip` and `tooltip_paused` are templates in which the tray puts the
/// phase's name for `{phase}` and the time left for `{time}`; the tooltip is
/// also the menu's first line. `set_tray_texts` refuses texts that are blank,
/// too long or hold a control character, and templates without each
/// placeholder exactly once.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(deny_unknown_fields)]
pub struct TrayTexts {
    /// The menu item that shows the window: "Open Keitora".
    pub(super) open: String,
    /// The menu item that stops a session without a lock: "Stop session".
    pub(super) stop: String,
    /// The menu item that ends the app, not the session: "Quit Keitora".
    pub(super) quit: String,
    /// The name of the focus phase.
    pub(super) focus: String,
    /// The name of a short break.
    pub(super) short_break: String,
    /// The name of the long break.
    pub(super) long_break: String,
    /// The tooltip of a running session, with `{phase}` and `{time}`.
    pub(super) tooltip: String,
    /// The tooltip of a paused session, with `{phase}` and `{time}`.
    pub(super) tooltip_paused: String,
    /// The tooltip when no session is running.
    pub(super) tooltip_idle: String,
}

impl TrayTexts {
    /// Checks every text against the limits of this module.
    ///
    /// # Errors
    ///
    /// The protocol's `validation` error for the first text that fails, with
    /// `field` set to `texts.<name>` and `kind` to `empty`, `too_long`,
    /// `control_character`, or `invalid` for a template that doesn't have
    /// each placeholder exactly once.
    pub(super) fn validate(&self) -> Result<(), ProtocolError> {
        for (name, text, max) in [
            ("open", &self.open, LABEL_MAX),
            ("stop", &self.stop, LABEL_MAX),
            ("quit", &self.quit, LABEL_MAX),
            ("focus", &self.focus, PHASE_MAX),
            ("short_break", &self.short_break, PHASE_MAX),
            ("long_break", &self.long_break, PHASE_MAX),
            ("tooltip_idle", &self.tooltip_idle, TOOLTIP_MAX),
        ] {
            check_text(name, text, max)?;
        }
        for (name, template) in [
            ("tooltip", &self.tooltip),
            ("tooltip_paused", &self.tooltip_paused),
        ] {
            check_text(name, template, TEMPLATE_MAX)?;
            let once = |placeholder| template.matches(placeholder).count() == 1;
            if !(once(PHASE) && once(TIME)) {
                return Err(refused(name, ValidationKind::Invalid));
            }
        }
        Ok(())
    }
}

/// Checks that `text` isn't blank, has no control character and has at most
/// `max` UTF-16 units.
fn check_text(name: &str, text: &str, max: usize) -> Result<(), ProtocolError> {
    if text.trim().is_empty() {
        return Err(refused(name, ValidationKind::Empty));
    }
    if text.chars().any(char::is_control) {
        return Err(refused(name, ValidationKind::ControlCharacter));
    }
    if text.encode_utf16().count() > max {
        return Err(refused(name, ValidationKind::TooLong));
    }
    Ok(())
}

/// The `validation` error for the text `name`.
fn refused(name: &str, kind: ValidationKind) -> ProtocolError {
    ProtocolError::Validation {
        field: format!("texts.{name}"),
        kind,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn texts(changes: Value) -> TrayTexts {
        let mut value = json!({
            "open": "Open Keitora",
            "stop": "Stop session",
            "quit": "Quit Keitora",
            "focus": "Focus",
            "short_break": "Short break",
            "long_break": "Long break",
            "tooltip": "Keitora: {phase} · {time}",
            "tooltip_paused": "Keitora: {phase} · {time} (paused)",
            "tooltip_idle": "Keitora: no session",
        });
        for (field, text) in changes.as_object().expect("an object") {
            value[field] = text.clone();
        }
        serde_json::from_value(value).expect("valid texts")
    }

    fn kind_of(texts: &TrayTexts) -> Option<(String, ValidationKind)> {
        match texts.validate() {
            Ok(()) => None,
            Err(ProtocolError::Validation { field, kind }) => Some((field, kind)),
            Err(other) => panic!("not a validation error: {other:?}"),
        }
    }

    #[test]
    fn the_interface_s_texts_pass() {
        assert_eq!(kind_of(&texts(json!({}))), None);
    }

    #[test]
    fn a_blank_text_is_empty() {
        assert_eq!(
            kind_of(&texts(json!({ "quit": "   " }))),
            Some(("texts.quit".to_owned(), ValidationKind::Empty))
        );
    }

    #[test]
    fn a_placeholder_twice_is_invalid() {
        assert_eq!(
            kind_of(&texts(json!({ "tooltip": "{phase} {time} {time}" }))),
            Some(("texts.tooltip".to_owned(), ValidationKind::Invalid))
        );
    }

    #[test]
    fn the_limits_are_counted_in_utf16_units() {
        let at_limit = "🍅".repeat(PHASE_MAX / 2);
        assert_eq!(kind_of(&texts(json!({ "focus": at_limit }))), None);
        let over = format!("{at_limit}a");
        assert_eq!(
            kind_of(&texts(json!({ "focus": over }))),
            Some(("texts.focus".to_owned(), ValidationKind::TooLong))
        );
        let template = format!("{PHASE}{TIME}{}", "a".repeat(TEMPLATE_MAX - 13));
        assert_eq!(kind_of(&texts(json!({ "tooltip": template }))), None);
        let template = format!("{template}a");
        assert_eq!(
            kind_of(&texts(json!({ "tooltip": template }))),
            Some(("texts.tooltip".to_owned(), ValidationKind::TooLong))
        );
    }

    #[test]
    fn an_unknown_field_is_refused() {
        let mut value = serde_json::to_value(json!({
            "open": "a", "stop": "a", "quit": "a", "focus": "a", "short_break": "a",
            "long_break": "a", "tooltip": "{phase}{time}", "tooltip_paused": "{phase}{time}",
            "tooltip_idle": "a",
        }))
        .expect("a value");
        assert!(serde_json::from_value::<TrayTexts>(value.clone()).is_ok());
        value["extra"] = json!("a");
        assert!(serde_json::from_value::<TrayTexts>(value).is_err());
    }
}
