// SPDX-License-Identifier: MIT OR Apache-2.0

//! The alarm (T-6.15): a sound of Keitora's own when a phase or a session
//! ends, chosen in Settings ([ADR-0041]).
//!
//! The sounds are in the program, and Rust plays them, so the alarm sounds
//! with the window hidden and whether or not Windows shows the notification.
//! `crate::notify` decides when, and `crate::events` plays it. `just sounds`
//! makes the files in `sounds/`.
//!
//! Opening the audio device can hang, so neither the event subscription nor
//! `play_alarm` plays an alarm itself: they hand it to the `Player`, which
//! plays it on a blocking thread of Tauri's async runtime, never on a worker,
//! and one at a time. While one is being started, only the newest of those
//! that follow waits for it, so a hung device holds up one thread and nothing
//! else.
//!
//! [ADR-0041]: https://github.com/CornelioDev/keitora/blob/main/docs/adr/0041-play-the-alarm-from-rust-with-synthesized-sounds.md

use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keitora_sys::sound;
use serde::Deserialize;
use specta::Type;
use tauri::State;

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

/// Plays the app's alarms, one at a time, outside the threads that ask for
/// them (see the module's documentation). Clones share one queue.
#[derive(Clone)]
pub(crate) struct Player {
    /// What plays an alarm. It may block for as long as it likes.
    playback: Arc<dyn Fn(Alarm) + Send + Sync>,
    queue: Arc<Mutex<Queue>>,
}

/// What the [`Player`] is doing.
#[derive(Default)]
struct Queue {
    /// Whether a blocking thread is playing, and will take `waiting` next.
    busy: bool,
    /// The alarm to play when the current one has been.
    waiting: Option<Alarm>,
}

impl Player {
    /// A player that plays through `playback`: [`Alarm::play`] in the app.
    pub(crate) fn new(playback: impl Fn(Alarm) + Send + Sync + 'static) -> Self {
        Self {
            playback: Arc::new(playback),
            queue: Arc::default(),
        }
    }

    /// Asks for `alarm` to be played, and returns at once. If one is being
    /// played, `alarm` waits for it, in place of the one already waiting.
    /// [`Alarm::None`] does nothing, and leaves the waiting one.
    pub(crate) fn play(&self, alarm: Alarm) {
        if alarm == Alarm::None {
            return;
        }
        {
            let mut queue = self.queue();
            if queue.busy {
                queue.waiting = Some(alarm);
                return;
            }
            queue.busy = true;
        }
        let player = self.clone();
        tauri::async_runtime::spawn_blocking(move || player.drain(alarm));
    }

    /// Plays `first`, then whatever waits, until nothing does.
    fn drain(&self, first: Alarm) {
        let mut alarm = first;
        loop {
            // A panic must not leave the player busy for good. The panic hook
            // has reported it, and the playback holds no state of ours.
            let _ = panic::catch_unwind(AssertUnwindSafe(|| (self.playback)(alarm)));
            let mut queue = self.queue();
            let Some(next) = queue.waiting.take() else {
                queue.busy = false;
                return;
            };
            alarm = next;
        }
    }

    /// The queue. Its lock is never held while playing.
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Plays `alarm`, so that the user can hear it in Settings. Sends nothing to
/// the service, and doesn't fail if the alarm can't be played.
#[tauri::command]
// Tauri passes the state by value.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a command's State is taken by value"
)]
pub(crate) fn play_alarm(player: State<'_, Player>, alarm: Alarm) {
    player.play(alarm);
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_playback_that_panics_does_not_leave_the_player_busy() {
        let (sender, played) = mpsc::channel();
        let player = Player::new(move |alarm| {
            sender.send(alarm).expect("the test listens");
            assert_ne!(alarm, Alarm::Bell, "the playback of the bell fails");
        });
        let next = || played.recv_timeout(Duration::from_secs(10));

        player.play(Alarm::Bell);
        assert_eq!(next(), Ok(Alarm::Bell));
        player.play(Alarm::Chime);
        assert_eq!(next(), Ok(Alarm::Chime));
    }
}
