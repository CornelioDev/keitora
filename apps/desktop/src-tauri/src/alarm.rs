// SPDX-License-Identifier: MIT OR Apache-2.0

//! The alarm (T-6.15): a sound of Keitora's own when a phase or a session
//! ends, chosen in Settings ([ADR-0041]).
//!
//! The sounds are in the program, and Rust plays them, so the alarm sounds
//! with the window hidden and whether or not Windows shows the notification.
//! `crate::notify` decides when, and `crate::events` plays it. `just sounds`
//! makes the files in `sounds/`.
//!
//! [ADR-0041]: https://github.com/CornelioDev/keitora/blob/main/docs/adr/0041-play-the-alarm-from-rust-with-synthesized-sounds.md

use keitora_sys::sound;
use serde::Deserialize;
use specta::Type;

/// What sounds when a phase or a session ends, under its `snake_case` name in
/// JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum Alarm {
    /// No sound.
    None,
    /// The ring of a wind-up alarm clock.
    #[default]
    AlarmClock,
    /// The same clock, ringing twice.
    AlarmClockDouble,
    /// A slower clock with lower, softer bells.
    AlarmClockSoft,
    /// Three soft notes, going up.
    Chime,
    /// One stroke of a bell.
    Bell,
    /// Four short wooden notes.
    Marimba,
    /// Two pairs of beeps.
    Digital,
}

impl Alarm {
    /// Every alarm, in the order Settings offers them.
    pub const ALL: [Self; 8] = [
        Self::None,
        Self::AlarmClock,
        Self::AlarmClockDouble,
        Self::AlarmClockSoft,
        Self::Chime,
        Self::Bell,
        Self::Marimba,
        Self::Digital,
    ];

    /// The alarm's WAV file; `None` only for [`Alarm::None`].
    #[must_use]
    pub fn wav(self) -> Option<&'static [u8]> {
        match self {
            Self::None => None,
            Self::AlarmClock => Some(include_bytes!("../sounds/alarm_clock.wav")),
            Self::AlarmClockDouble => Some(include_bytes!("../sounds/alarm_clock_double.wav")),
            Self::AlarmClockSoft => Some(include_bytes!("../sounds/alarm_clock_soft.wav")),
            Self::Chime => Some(include_bytes!("../sounds/chime.wav")),
            Self::Bell => Some(include_bytes!("../sounds/bell.wav")),
            Self::Marimba => Some(include_bytes!("../sounds/marimba.wav")),
            Self::Digital => Some(include_bytes!("../sounds/digital.wav")),
        }
    }

    /// Starts playing the alarm, in place of the one playing, and returns
    /// at once. One that can't be played, such as with no audio device, is
    /// dropped: nothing else depends on it.
    pub(crate) fn play(self) {
        if let Some(wav) = self.wav() {
            let _ = sound::play(wav);
        }
    }
}

/// Plays `alarm`, so that the user can hear it in Settings. Sends nothing to
/// the service, and doesn't fail if the alarm can't be played.
// `async` runs it outside the main thread, which opening the audio device
// could hold up.
#[tauri::command(async)]
pub(crate) fn play_alarm(alarm: Alarm) {
    alarm.play();
}
