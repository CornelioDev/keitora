// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the tray shows for a session's state: the tooltip, which is also the
//! menu's first line, and whether "Stop session" is enabled.

use std::time::Duration;

use keitora_core::engine::LockKind;
use keitora_ipc::{Phase, SessionState};

use super::texts::{PHASE, TIME, TOOLTIP_MAX, TrayTexts};

/// What the tray shows for a state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayView {
    /// The tooltip, also the menu's status line.
    pub tooltip: String,
    /// Whether "Stop session" is enabled.
    pub stop_enabled: bool,
}

/// The tray for `state`, `elapsed` after the app received it, in the words
/// of `texts`.
///
/// The time left counts down from the state's `remaining_ms` by `elapsed`,
/// unless the session is paused, and never goes below zero. It is shown as
/// the app's clock shows it: `mm:ss`, rounded up to the second, with minutes
/// past 59 not wrapped into hours. "Stop session" is enabled only for an
/// active session whose lock kind is `none`.
#[must_use]
pub fn tray_view(state: &SessionState, texts: &TrayTexts, elapsed: Duration) -> TrayView {
    let tooltip = match phase_name(state.phase, texts) {
        None => texts.tooltip_idle.clone(),
        Some(phase) => {
            let template = if state.paused {
                &texts.tooltip_paused
            } else {
                &texts.tooltip
            };
            fill(template, phase, &clock(time_left(state, elapsed)))
        }
    };
    TrayView {
        tooltip: fit_tooltip(tooltip),
        stop_enabled: stop_allowed(state),
    }
}

/// Whether the tray may stop the session in `state`: only an active session
/// whose lock kind is `none`. Not a strict one, nor a `random_text` one,
/// which needs the typed text that only the window asks for, nor one whose
/// lock is unknown. The service refuses what it must anyway.
pub(super) fn stop_allowed(state: &SessionState) -> bool {
    state.phase != Phase::Idle && matches!(state.lock, Some(LockKind::None))
}

/// The interface's name for `phase`, or `None` when no session is running.
fn phase_name(phase: Phase, texts: &TrayTexts) -> Option<&str> {
    match phase {
        Phase::Idle => None,
        Phase::Focus => Some(&texts.focus),
        Phase::ShortBreak => Some(&texts.short_break),
        Phase::LongBreak => Some(&texts.long_break),
    }
}

/// The milliseconds left in the phase, `elapsed` after `state` arrived.
fn time_left(state: &SessionState, elapsed: Duration) -> u64 {
    if state.paused {
        return state.remaining_ms;
    }
    let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    state.remaining_ms.saturating_sub(elapsed_ms)
}

/// `ms` as `mm:ss`, rounded up to the second.
fn clock(ms: u64) -> String {
    let seconds = ms.div_ceil(1000);
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

/// `template` with `{phase}` replaced by `phase` and `{time}` by `time`. The
/// phase's name is put in last, so a placeholder inside it stays as it is.
fn fill(template: &str, phase: &str, time: &str) -> String {
    template
        .split(PHASE)
        .map(|piece| piece.replace(TIME, time))
        .collect::<Vec<_>>()
        .join(phase)
}

/// `tooltip`, cut to what Windows shows if it is longer. Texts that pass
/// `TrayTexts::validate` never are; this keeps an unchecked one from being
/// cut by Windows without its terminating null.
fn fit_tooltip(tooltip: String) -> String {
    if tooltip.encode_utf16().count() <= TOOLTIP_MAX {
        return tooltip;
    }
    let mut fitted = String::new();
    let mut units = 0_usize;
    for character in tooltip.chars() {
        units = units.saturating_add(character.len_utf16());
        if units > TOOLTIP_MAX {
            break;
        }
        fitted.push(character);
    }
    fitted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_rounds_up_and_doesn_t_wrap_into_hours() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock(1), "00:01");
        assert_eq!(clock(59_001), "01:00");
        assert_eq!(clock(7_200_000), "120:00");
        assert_eq!(clock(u64::MAX), "307445734561825:52");
    }

    #[test]
    fn a_placeholder_in_the_phase_s_name_stays_as_it_is() {
        assert_eq!(
            fill("{phase} · {time}", "{time}", "05:00"),
            "{time} · 05:00"
        );
    }

    #[test]
    fn a_tooltip_too_long_for_windows_is_cut_at_a_character() {
        let long = format!("a{}", "🍅".repeat(100));
        let fitted = fit_tooltip(long);
        assert_eq!(fitted.encode_utf16().count(), TOOLTIP_MAX);
        assert!(fitted.starts_with('a'));
        let odd = "🍅".repeat(100);
        assert_eq!(fit_tooltip(odd).encode_utf16().count(), TOOLTIP_MAX - 1);
        assert_eq!(fit_tooltip("short".to_owned()), "short");
    }
}
