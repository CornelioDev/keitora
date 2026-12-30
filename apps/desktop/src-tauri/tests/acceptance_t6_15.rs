// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.15, Rust part: Keitora's own alarms. Test depth:
//! critical (Tauri commands and a Win32 call). The Win32 wrapper is tested in
//! `crates/keitora-sys/tests/acceptance_t6_15.rs`, and the Settings page in
//! `apps/desktop/tests/acceptance/t6-15-alarm.spec.ts`.
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! pub mod alarm {
//!     /// serde (and so the bindings): "none", "alarm_clock",
//!     /// "alarm_clock_double", "alarm_clock_soft", "chime", "bell",
//!     /// "marimba", "digital".
//!     #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Type)]
//!     pub enum Alarm {
//!         None, #[default] AlarmClock, AlarmClockDouble, AlarmClockSoft,
//!         Chime, Bell, Marimba, Digital,
//!     }
//!     impl Alarm {
//!         /// Every alarm, in the order above (an array or a slice).
//!         pub const ALL: …;
//!         /// The embedded WAV file; `None` only for `Alarm::None`.
//!         pub fn wav(self) -> Option<&'static [u8]>;
//!     }
//! }
//! ```
//!
//! and the Tauri commands `set_notification_texts(texts, alarm)` and
//! `play_alarm(alarm)`, both resolving with `null`.
//!
//! # Criteria covered
//!
//! - **AL-1** Settings offers several sounds, and none; the classic alarm
//!   clock is the default, and any other name is refused:
//!   - `the_alarms_are_none_and_seven_sounds_and_the_classic_clock_is_the_default`
//!   - `an_unknown_alarm_name_is_refused`
//! - **AL-2** The sounds ship with the app: every alarm but `none` embeds a
//!   complete PCM WAV that can be heard, of 0.3 to 5 seconds, unlike the
//!   others:
//!   - `every_alarm_but_none_embeds_an_audible_pcm_wav_of_its_own`
//! - **AL-3** The chosen alarm goes with a phase change and a completed
//!   session, none with a blocked program, and a refused call changes
//!   nothing. That, and that it notifies exactly when it did before, is in
//!   the amended `acceptance_t3_12.rs` (NT-1, NT-2, NT-5 and NT-7); here,
//!   every alarm the interface can send reaches the app's notices:
//!   - `every_alarm_the_interface_chooses_reaches_the_app_s_notices`
//! - **AL-4** Each sound can be played in Settings with `play_alarm`, which
//!   needs no service; `none` plays nothing, and an unknown alarm is
//!   refused:
//!   - `play_alarm_with_none_plays_nothing_and_answers_null`
//!   - `play_alarm_refuses_an_unknown_or_missing_alarm`
//! - **AL-5** A computer with no audio device gives no error:
//!   - `play_alarm_answers_null_even_without_an_audio_device` (only on CI,
//!     whose computers have no audio device: elsewhere it would sound)
//!
//! Not covered here, left to a check of the real app and to review: that the
//! event subscription plays the notice's alarm even if its toast can't be
//! shown, that the toast itself is silent, that it sounds with the window
//! hidden, and that a script of this repository makes the WAV files.

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file doesn't listen to the app's events")]
mod mock_app;

use keitora_desktop_lib::alarm::Alarm;
use keitora_desktop_lib::notice_for;
use keitora_ipc::{Event, Outcome};
use mock_app::MockApp;
use serde_json::{Value, json};

/// The alarms' names in JSON, in the order of `Alarm::ALL`.
const NAMES: [(&str, Alarm); 8] = [
    ("none", Alarm::None),
    ("alarm_clock", Alarm::AlarmClock),
    ("alarm_clock_double", Alarm::AlarmClockDouble),
    ("alarm_clock_soft", Alarm::AlarmClockSoft),
    ("chime", Alarm::Chime),
    ("bell", Alarm::Bell),
    ("marimba", Alarm::Marimba),
    ("digital", Alarm::Digital),
];

/// Values that aren't an alarm.
fn not_alarms() -> [Value; 7] {
    [
        json!("siren"),
        json!("Chime"),
        json!("chime "),
        json!(""),
        json!(true),
        json!(1),
        json!(null),
    ]
}

// ---------------------------------------------------------------------------
// Reading a WAV file
// ---------------------------------------------------------------------------

/// What a PCM WAV file holds.
struct Wav {
    /// Its length, in milliseconds.
    millis: usize,
    /// The largest sample, whatever its sign, on a 16-bit scale.
    peak: u32,
}

/// The `N` bytes at `at`.
fn bytes_at<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let end = at.checked_add(N).expect("an offset in range");
    bytes
        .get(at..end)
        .unwrap_or_else(|| panic!("the file ends before byte {end}"))
        .try_into()
        .expect("N bytes")
}

/// The little-endian `u32` at `at`, as a size.
fn size_at(bytes: &[u8], at: usize) -> usize {
    usize::try_from(u32::from_le_bytes(bytes_at(bytes, at))).expect("a size")
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes(bytes_at(bytes, at)))
}

/// The chunks of a RIFF/WAVE file, checking that every size adds up to the
/// whole file.
fn chunks(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    assert_eq!(&bytes_at::<4>(bytes, 0), b"RIFF");
    assert_eq!(&bytes_at::<4>(bytes, 8), b"WAVE");
    assert_eq!(
        size_at(bytes, 4).checked_add(8),
        Some(bytes.len()),
        "the RIFF size is the whole file"
    );
    let mut found = Vec::new();
    let mut at = 12_usize;
    while at < bytes.len() {
        let id = bytes_at(bytes, at);
        let size = size_at(bytes, at.checked_add(4).expect("an offset"));
        let start = at.checked_add(8).expect("an offset");
        let end = start.checked_add(size).expect("an offset");
        found.push((id, bytes.get(start..end).expect("the chunk is in the file")));
        // A chunk of odd size is followed by a padding byte.
        at = end.checked_add(size & 1).expect("an offset");
    }
    assert_eq!(at, bytes.len(), "the last chunk ends with the file");
    found
}

/// Reads a PCM WAV file of 8 or 16 bits, failing on any other file.
fn read_wav(bytes: &[u8]) -> Wav {
    let chunks = chunks(bytes);
    let the = |id: &[u8; 4]| {
        let mut matching = chunks.iter().filter(|(found, _)| found == id);
        let (_, chunk) = matching.next().expect("the chunk is there");
        assert!(matching.next().is_none(), "the chunk is there once");
        *chunk
    };
    let format = the(b"fmt ");
    let data = the(b"data");

    assert_eq!(u16_at(format, 0), 1, "the format is PCM");
    let channels = u16_at(format, 2);
    let rate = size_at(format, 4);
    let bits = u16_at(format, 14);
    assert!((1..=2).contains(&channels), "{channels} channels");
    assert!((8_000..=48_000).contains(&rate), "{rate} samples a second");
    assert!(bits == 8 || bits == 16, "{bits} bits a sample");
    let frame = channels
        .checked_mul(bits)
        .and_then(|frame_bits| frame_bits.checked_div(8))
        .expect("a frame size");
    let second = rate.checked_mul(frame).expect("a second's size");
    assert_eq!(u16_at(format, 12), frame, "the block align");
    assert_eq!(size_at(format, 8), second, "the bytes a second");
    assert!(
        data.len().is_multiple_of(frame),
        "the data is a whole number of frames"
    );

    let peak = if bits == 8 {
        data.iter()
            .map(|&sample| u32::from(sample.abs_diff(128)))
            .max()
            .and_then(|peak| peak.checked_mul(256))
    } else {
        data.as_chunks::<2>()
            .0
            .iter()
            .map(|&sample| u32::from(i16::from_le_bytes(sample).unsigned_abs()))
            .max()
    };
    Wav {
        millis: data
            .len()
            .checked_mul(1_000)
            .and_then(|scaled| scaled.checked_div(second))
            .expect("a length"),
        peak: peak.expect("the data isn't empty"),
    }
}

// ---------------------------------------------------------------------------
// AL-1, AL-2: the alarms
// ---------------------------------------------------------------------------

#[test]
fn the_alarms_are_none_and_seven_sounds_and_the_classic_clock_is_the_default() {
    let all: Vec<Alarm> = Alarm::ALL.to_vec();
    assert_eq!(all, NAMES.map(|(_, alarm)| alarm));
    assert_eq!(Alarm::default(), Alarm::AlarmClock);
    for (name, alarm) in NAMES {
        let read: Alarm = serde_json::from_value(json!(name)).expect("the name of an alarm");
        assert_eq!(read, alarm, "{name}");
    }
}

#[test]
fn an_unknown_alarm_name_is_refused() {
    for value in not_alarms() {
        assert!(
            serde_json::from_value::<Alarm>(value.clone()).is_err(),
            "{value} isn't an alarm"
        );
    }
}

#[test]
fn every_alarm_but_none_embeds_an_audible_pcm_wav_of_its_own() {
    assert_eq!(Alarm::None.wav(), None, "none has no sound");

    let mut seen: Vec<(&str, &[u8])> = Vec::new();
    for (name, alarm) in NAMES {
        if alarm == Alarm::None {
            continue;
        }
        let bytes = alarm.wav().expect("every other alarm has a sound");
        let wav = read_wav(bytes);
        assert!(
            (300..=5_000).contains(&wav.millis),
            "{name} lasts {} ms",
            wav.millis
        );
        assert!(
            wav.peak >= 3_277,
            "{name} can be heard: its peak is {} of 32768",
            wav.peak
        );
        for (other, sound) in &seen {
            assert_ne!(*sound, bytes, "{name} and {other} are different sounds");
        }
        seen.push((name, bytes));
    }
}

// ---------------------------------------------------------------------------
// AL-3: the alarm of a notice
// ---------------------------------------------------------------------------

#[test]
fn every_alarm_the_interface_chooses_reaches_the_app_s_notices() {
    let app = MockApp::without_service("alarm-chosen");
    let texts = json!({
        "focus_title": "Time to focus",
        "focus_body": "Your break is over.",
        "short_break_title": "Short break",
        "short_break_body": "Step away for a few minutes.",
        "long_break_title": "Long break",
        "long_break_body": "Take a longer rest.",
        "session_complete_title": "Session complete",
        "session_complete_body": "Well done.",
        "app_blocked_title": "App blocked",
        "app_blocked_body": "{app} was closed.",
    });
    for (name, alarm) in NAMES {
        assert_eq!(
            app.invoke(
                "set_notification_texts",
                json!({ "texts": texts, "alarm": name })
            ),
            Ok(Value::Null),
            "{name}"
        );
        let notice = notice_for(
            app.handle(),
            &Event::SessionEnded {
                outcome: Outcome::Completed,
            },
        )
        .expect("a completed session notifies, whatever the alarm");
        assert_eq!(notice.alarm, alarm, "{name}");
    }
}

// ---------------------------------------------------------------------------
// AL-4, AL-5: playing one from Settings
// ---------------------------------------------------------------------------

#[test]
fn play_alarm_with_none_plays_nothing_and_answers_null() {
    let app = MockApp::without_service("play-none");
    assert_eq!(
        app.invoke("play_alarm", json!({ "alarm": "none" })),
        Ok(Value::Null)
    );
}

#[test]
fn play_alarm_refuses_an_unknown_or_missing_alarm() {
    let app = MockApp::without_service("play-unknown");
    // So that a missing command, which is refused too, doesn't pass.
    assert_eq!(
        app.invoke("play_alarm", json!({ "alarm": "none" })),
        Ok(Value::Null)
    );
    for value in not_alarms() {
        assert!(
            app.invoke("play_alarm", json!({ "alarm": value })).is_err(),
            "{value} isn't an alarm"
        );
    }
    assert!(
        app.invoke("play_alarm", json!({})).is_err(),
        "a call without an alarm is refused"
    );
}

#[test]
fn play_alarm_answers_null_even_without_an_audio_device() {
    if std::env::var_os("CI").is_none() {
        eprintln!("skipped: it would sound on this computer; CI runs it");
        return;
    }
    let app = MockApp::without_service("play-sounds");
    for (name, _) in NAMES {
        assert_eq!(
            app.invoke("play_alarm", json!({ "alarm": name })),
            Ok(Value::Null),
            "{name}"
        );
    }
}
