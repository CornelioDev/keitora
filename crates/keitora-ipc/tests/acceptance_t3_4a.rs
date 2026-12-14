// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.4a, protocol part: the session state carries the
//! session's preset, its start time and the time left in the whole session.
//! What the service puts in them is tested in
//! `crates/keitora-service/tests/acceptance_t3_4a.rs`; the desktop app's
//! mirror and generated bindings in
//! `apps/desktop/src-tauri/tests/acceptance_t3_4a.rs` and
//! `apps/desktop/tests/acceptance/t3-4a-session-state.spec.ts`.
//!
//! # The change these tests expect (`keitora_ipc::SessionState`)
//!
//! ```text
//! pub struct SessionState {
//!     pub phase: Phase,
//!     pub cycle: u32,
//!     pub remaining_ms: u64,
//!     pub paused: bool,
//!     pub lock: Option<LockKind>,
//!     pub blocklist_id: Option<String>,
//!     /// The preset the session was started with; `None` when idle.
//!     pub preset: Option<keitora_core::engine::PomodoroPreset>,
//!     /// When the session started, by the service's wall clock, in
//!     /// milliseconds since the Unix epoch; `None` when idle.
//!     pub started_at_unix_ms: Option<u64>,
//!     /// Active time left in the whole session, current phase included,
//!     /// in milliseconds; `None` when idle.
//!     pub session_remaining_ms: Option<u64>,
//! }
//! ```
//!
//! On the wire a state is `{ "phase", "cycle", "remaining_ms", "paused",
//! "lock", "blocklist_id", "preset", "started_at_unix_ms",
//! "session_remaining_ms" }`, in `Response::State` and in
//! `Event::StateChanged` alike.
//!
//! The golden frames `res_state` and `evt_state_changed` in
//! `tests/acceptance/wire_v1.json` and the matching sample in
//! `acceptance_t2_3.rs` carry the new fields too, changed in the same commit
//! as this file. So do the states that older acceptance tests build
//! (`keitora-service`'s T-2.4, T-2.5 and T-2.7 files, the desktop app's
//! T-3.1 files): there the new fields are either filled in or, where a test
//! compares what the engine reports with a state it builds, cleared before
//! the comparison, since this file and the service's own T-3.4a file check
//! them.
//!
//! # Decisions taken for this task (QA, standing authorization)
//!
//! - **Written as `null`, never omitted.** Encoding writes every field of a
//!   state, `null` for an empty option, as it already does for `lock` and
//!   `blocklist_id` and as T-2.8 did for `InstalledApp`. So an idle state
//!   carries the three new keys with `null`.
//! - **Optional when read** (ADR-0014: "optional fields may be absent or
//!   `null`"). A state without the new keys, as a service built before
//!   T-3.4a writes it, still decodes, with the three fields `None`: an older
//!   service doesn't break a newer client. No old field changes name, type
//!   or meaning, so an older client, which ignores unknown fields, reads a
//!   newer service's state as before. Protocol `v` stays 1.
//! - **Checked like every preset.** A state's `preset` is read through
//!   `keitora-core`'s checks: a preset out of range, or one missing a value,
//!   is rejected (`malformed` or `validation`, either is accepted here), not
//!   clamped. A new field of the wrong JSON type (text, a negative number, a
//!   fraction) is `malformed`. Unknown fields inside the preset are ignored,
//!   as at every level.
//! - **No cross-field rule in the decoder.** The decoder doesn't check that
//!   the three fields agree with `phase` (for example `null` exactly when
//!   idle), as it doesn't for `lock` and `blocklist_id` today: what the
//!   service puts in them is the service's contract, tested there.
//!
//! # Criteria covered
//!
//! - **P1** `SessionState` has the three new public fields, as options:
//!   `a_state_has_the_three_new_fields_as_options`.
//! - **P2** an idle state writes the three as `null`, in `State` and in
//!   `StateChanged`: `an_idle_state_writes_the_new_fields_as_null`.
//! - **P3** a session's state writes the preset as the protocol's preset
//!   object and both times as whole milliseconds, next to the old fields:
//!   `a_session_state_writes_its_preset_start_and_session_remaining`,
//!   `state_changed_carries_the_same_new_fields_as_state`.
//! - **P4** round trip of every combination, in both messages:
//!   `every_combination_of_the_new_fields_round_trips_in_state_and_state_changed`,
//!   `the_largest_values_round_trip_exactly`.
//! - **P5** additive change: `v` stays 1, the old fields keep their names
//!   and values, nothing else is added or removed:
//!   `the_change_keeps_protocol_version_1`,
//!   `the_old_fields_keep_their_names_and_values`.
//! - **P6** backward compatibility: a state without the new fields, or with
//!   them `null`, decodes with them `None`:
//!   `a_state_without_the_new_fields_still_decodes_with_them_as_none`,
//!   `null_new_fields_decode_as_none`.
//! - **P7** what is read is checked: an invalid preset and new fields of the
//!   wrong type are rejected, unknown fields in the preset are ignored:
//!   `a_state_with_an_invalid_preset_is_rejected`,
//!   `new_fields_of_the_wrong_type_are_malformed`,
//!   `unknown_fields_in_the_state_s_preset_are_ignored`.
//!
//! The crate stays pure (no clock, no `std::process`): T-2.3's
//! `the_crate_stays_pure` and the crate's `clippy.toml` keep checking it; the
//! new fields are values the service puts in, never read from a clock here.

#![cfg(test)]

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_ipc::{
    Envelope, Event, Message, MessageId, PROTOCOL_VERSION, Phase, ProtocolError, Response,
    SessionState, decode, encode,
};
use serde_json::{Value, json};

/// The id of every frame in this file.
const ID: &str = "t-3-4a";

/// The wall time of the sample session's start: 2027-01-15T08:00:00Z.
const STARTED_AT_MS: u64 = 1_800_000_000_000;

/// The old fields of a state, as every client before T-3.4a reads them.
const OLD_KEYS: [&str; 6] = [
    "phase",
    "cycle",
    "remaining_ms",
    "paused",
    "lock",
    "blocklist_id",
];

/// The fields T-3.4a adds.
const NEW_KEYS: [&str; 3] = ["preset", "started_at_unix_ms", "session_remaining_ms"];

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// A valid preset.
fn preset(
    focus_min: u32,
    short_break_min: u32,
    long_break_min: u32,
    cycles: u32,
) -> PomodoroPreset {
    PomodoroPreset::new(focus_min, short_break_min, long_break_min, cycles)
        .expect("test setup: a valid preset")
}

/// The state of a strict session in the focus of its second cycle of four,
/// with 1 234 567 ms left in the focus: then a short break, a focus, a short
/// break, a focus and the long break (75 minutes) are left after it.
fn focus_state() -> SessionState {
    SessionState {
        phase: Phase::Focus,
        cycle: 2,
        remaining_ms: 1_234_567,
        paused: false,
        lock: Some(LockKind::UntilTimerEnds),
        blocklist_id: Some("work".to_owned()),
        preset: Some(preset(25, 5, 15, 4)),
        started_at_unix_ms: Some(STARTED_AT_MS),
        session_remaining_ms: Some(1_234_567 + 75 * 60_000),
    }
}

/// The state of an engine with no session, as the service reports it.
fn idle_state() -> SessionState {
    SessionState {
        phase: Phase::Idle,
        cycle: 0,
        remaining_ms: 0,
        paused: false,
        lock: None,
        blocklist_id: None,
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
    }
}

/// `focus_state()` as JSON, every field written.
fn focus_state_json() -> Value {
    json!({
        "phase": "focus",
        "cycle": 2,
        "remaining_ms": 1_234_567,
        "paused": false,
        "lock": { "kind": "until_timer_ends" },
        "blocklist_id": "work",
        "preset": {
            "focus_min": 25,
            "short_break_min": 5,
            "long_break_min": 15,
            "cycles": 4
        },
        "started_at_unix_ms": 1_800_000_000_000_u64,
        "session_remaining_ms": 5_734_567
    })
}

/// `focus_state_json()` without the new fields: a state as a service built
/// before T-3.4a writes it.
fn old_focus_state_json() -> Value {
    json!({
        "phase": "focus",
        "cycle": 2,
        "remaining_ms": 1_234_567,
        "paused": false,
        "lock": { "kind": "until_timer_ends" },
        "blocklist_id": "work"
    })
}

/// `Response::State` with `state`, in an envelope.
fn state_response(state: SessionState) -> Envelope {
    Envelope::new(
        MessageId::new(ID).expect("a valid id"),
        Message::Response(Response::State { state }),
    )
}

/// `Event::StateChanged` with `state`, in an envelope.
fn state_event(state: SessionState) -> Envelope {
    Envelope::new(
        MessageId::new(ID).expect("a valid id"),
        Message::Event(Event::StateChanged { state }),
    )
}

/// A `state` response frame carrying `state`.
fn response_frame(state: Value) -> Value {
    json!({
        "v": 1,
        "id": ID,
        "kind": "response",
        "payload": { "type": "state", "state": state }
    })
}

/// A `state_changed` event frame carrying `state`.
fn event_frame(state: Value) -> Value {
    json!({
        "v": 1,
        "id": ID,
        "kind": "event",
        "payload": { "type": "state_changed", "state": state }
    })
}

/// A frame as the bytes `decode` takes: one line, without its `\n`.
fn bytes(frame: &Value) -> Vec<u8> {
    serde_json::to_vec(frame).expect("serializes")
}

/// The JSON of an encoded frame, without its `\n`.
fn wire(envelope: &Envelope) -> Value {
    let line = encode(envelope).expect("encodes");
    assert_eq!(line.last(), Some(&b'\n'), "a frame ends with a newline");
    let without = line
        .split_last()
        .map(|(_, rest)| rest)
        .expect("a non-empty frame");
    serde_json::from_slice(without).expect("a frame is JSON")
}

/// The state an encoded `State` response or `StateChanged` event carries.
fn wire_state(envelope: &Envelope) -> Value {
    wire(envelope)["payload"]["state"].clone()
}

/// The state a frame decodes to, from a `State` response or a
/// `StateChanged` event.
fn decoded_state(frame: &Value) -> SessionState {
    let envelope = decode(&bytes(frame)).unwrap_or_else(|error| panic!("{frame}: {error:?}"));
    match envelope.message() {
        Message::Response(Response::State { state })
        | Message::Event(Event::StateChanged { state }) => state.clone(),
        other => panic!("{frame} should decode as a state, got {other:?}"),
    }
}

/// The error a frame is rejected with.
fn rejection(frame: &Value) -> ProtocolError {
    match decode(&bytes(frame)) {
        Ok(envelope) => panic!("{frame} should be rejected, decoded {envelope:?}"),
        Err(error) => error.error().clone(),
    }
}

/// `focus_state_json()` with `key` set to `value`.
fn focus_state_json_with(key: &str, value: Value) -> Value {
    let mut state = focus_state_json();
    state
        .as_object_mut()
        .expect("a state is an object")
        .insert(key.to_owned(), value);
    state
}

// ---------------------------------------------------------------------------
// P1–P3: the new fields and their wire shape
// ---------------------------------------------------------------------------

#[test]
fn a_state_has_the_three_new_fields_as_options() {
    let state = focus_state();
    let preset_field: &Option<PomodoroPreset> = &state.preset;
    let started_at: &Option<u64> = &state.started_at_unix_ms;
    let session_remaining: &Option<u64> = &state.session_remaining_ms;
    assert_eq!(preset_field.as_ref(), Some(&preset(25, 5, 15, 4)));
    assert_eq!(*started_at, Some(STARTED_AT_MS));
    assert_eq!(*session_remaining, Some(5_734_567));

    let idle = idle_state();
    assert_eq!(idle.preset, None);
    assert_eq!(idle.started_at_unix_ms, None);
    assert_eq!(idle.session_remaining_ms, None);
}

#[test]
fn an_idle_state_writes_the_new_fields_as_null() {
    for (what, envelope) in [
        ("State", state_response(idle_state())),
        ("StateChanged", state_event(idle_state())),
    ] {
        let state = wire_state(&envelope);
        let object = state.as_object().expect("a state is an object");
        for key in NEW_KEYS {
            assert_eq!(
                object.get(key),
                Some(&Value::Null),
                "{what}: an idle state writes `{key}` as null, never omits it: {state}"
            );
        }
        assert_eq!(
            state,
            json!({
                "phase": "idle",
                "cycle": 0,
                "remaining_ms": 0,
                "paused": false,
                "lock": null,
                "blocklist_id": null,
                "preset": null,
                "started_at_unix_ms": null,
                "session_remaining_ms": null
            }),
            "{what}: the whole idle state"
        );
    }
}

#[test]
fn a_session_state_writes_its_preset_start_and_session_remaining() {
    let state = wire_state(&state_response(focus_state()));
    assert_eq!(state, focus_state_json());
    assert!(
        state["started_at_unix_ms"].is_u64() && state["session_remaining_ms"].is_u64(),
        "times are whole milliseconds, JSON integers: {state}"
    );
}

#[test]
fn state_changed_carries_the_same_new_fields_as_state() {
    let paused_break = SessionState {
        phase: Phase::ShortBreak,
        cycle: 1,
        remaining_ms: 60_000,
        paused: true,
        lock: Some(LockKind::RandomText { len: 12 }),
        blocklist_id: Some("social".to_owned()),
        preset: Some(preset(50, 10, 20, 3)),
        started_at_unix_ms: Some(STARTED_AT_MS + 1),
        session_remaining_ms: Some(60_000 + (50 + 10 + 50 + 20) * 60_000),
    };
    for state in [focus_state(), paused_break, idle_state()] {
        assert_eq!(
            wire_state(&state_event(state.clone())),
            wire_state(&state_response(state.clone())),
            "StateChanged and State write a state the same way: {state:?}"
        );
    }
    assert_eq!(wire_state(&state_event(focus_state())), focus_state_json());
}

// ---------------------------------------------------------------------------
// P4: round trip
// ---------------------------------------------------------------------------

#[test]
fn every_combination_of_the_new_fields_round_trips_in_state_and_state_changed() {
    for preset_field in [None, Some(preset(25, 5, 15, 4)), Some(preset(1, 30, 60, 1))] {
        for started_at in [None, Some(0), Some(STARTED_AT_MS)] {
            for session_remaining in [None, Some(1), Some(5_734_567)] {
                let state = SessionState {
                    preset: preset_field.clone(),
                    started_at_unix_ms: started_at,
                    session_remaining_ms: session_remaining,
                    ..focus_state()
                };
                for envelope in [state_response(state.clone()), state_event(state.clone())] {
                    let line = encode(&envelope).expect("encodes");
                    let without = line.split_last().map(|(_, rest)| rest).expect("a frame");
                    assert_eq!(
                        decode(without).expect("what was encoded decodes"),
                        envelope,
                        "round trip of {state:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_largest_values_round_trip_exactly() {
    // The longest session the core allows: 8 focuses of 120 minutes, 7 short
    // breaks of 30 and a long break of 60, 1 230 minutes.
    let longest = SessionState {
        phase: Phase::Focus,
        cycle: 1,
        remaining_ms: 120 * 60_000,
        preset: Some(preset(120, 30, 60, 8)),
        // 9999-12-31T23:59:59.999Z.
        started_at_unix_ms: Some(253_402_300_799_999),
        session_remaining_ms: Some(1_230 * 60_000),
        ..focus_state()
    };
    // 2^53 - 1, the largest integer a TypeScript `number` holds exactly,
    // and the largest `u64`: the protocol itself doesn't cap them.
    let beyond_typescript = SessionState {
        started_at_unix_ms: Some(9_007_199_254_740_991),
        session_remaining_ms: Some(u64::MAX),
        ..focus_state()
    };
    for state in [longest, beyond_typescript] {
        let frame = wire(&state_response(state.clone()));
        assert_eq!(decoded_state(&frame), state, "{frame}");
    }
}

// ---------------------------------------------------------------------------
// P5–P6: an additive change
// ---------------------------------------------------------------------------

#[test]
fn the_change_keeps_protocol_version_1() {
    assert_eq!(PROTOCOL_VERSION, 1, "T-3.4a is an additive change");
    for envelope in [state_response(focus_state()), state_event(idle_state())] {
        assert_eq!(wire(&envelope)["v"], json!(1));
    }
}

#[test]
fn the_old_fields_keep_their_names_and_values() {
    for (state, old) in [
        (focus_state(), old_focus_state_json()),
        (
            idle_state(),
            json!({
                "phase": "idle",
                "cycle": 0,
                "remaining_ms": 0,
                "paused": false,
                "lock": null,
                "blocklist_id": null
            }),
        ),
    ] {
        let written = wire_state(&state_response(state));
        let object = written.as_object().expect("a state is an object");
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        let mut expected: Vec<&str> = OLD_KEYS.iter().chain(NEW_KEYS.iter()).copied().collect();
        expected.sort_unstable();
        assert_eq!(
            keys, expected,
            "a state has the old fields and the three new ones, nothing else"
        );
        for key in OLD_KEYS {
            assert_eq!(
                object.get(key),
                old.get(key),
                "`{key}` is written exactly as before T-3.4a"
            );
        }
    }
}

#[test]
fn a_state_without_the_new_fields_still_decodes_with_them_as_none() {
    let expected = SessionState {
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
        ..focus_state()
    };
    assert_eq!(
        decoded_state(&response_frame(old_focus_state_json())),
        expected,
        "a State from a service built before T-3.4a"
    );
    assert_eq!(
        decoded_state(&event_frame(old_focus_state_json())),
        expected,
        "a StateChanged from a service built before T-3.4a"
    );

    // Each new field on its own may be missing.
    for key in NEW_KEYS {
        let mut state = focus_state_json();
        state
            .as_object_mut()
            .expect("a state is an object")
            .remove(key);
        let decoded = decoded_state(&response_frame(state));
        let mut expected = focus_state();
        match key {
            "preset" => expected.preset = None,
            "started_at_unix_ms" => expected.started_at_unix_ms = None,
            "session_remaining_ms" => expected.session_remaining_ms = None,
            other => panic!("not a new field: {other}"),
        }
        assert_eq!(decoded, expected, "a state without `{key}`");
    }
}

#[test]
fn null_new_fields_decode_as_none() {
    let mut state = old_focus_state_json();
    for key in NEW_KEYS {
        state
            .as_object_mut()
            .expect("a state is an object")
            .insert(key.to_owned(), Value::Null);
    }
    let expected = SessionState {
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
        ..focus_state()
    };
    assert_eq!(decoded_state(&response_frame(state.clone())), expected);
    assert_eq!(decoded_state(&event_frame(state)), expected);
}

// ---------------------------------------------------------------------------
// P7: what is read is checked
// ---------------------------------------------------------------------------

#[test]
fn a_state_with_an_invalid_preset_is_rejected() {
    let invalid_presets = [
        json!({ "focus_min": 0, "short_break_min": 5, "long_break_min": 15, "cycles": 4 }),
        json!({ "focus_min": 121, "short_break_min": 5, "long_break_min": 15, "cycles": 4 }),
        json!({ "focus_min": 25, "short_break_min": 31, "long_break_min": 15, "cycles": 4 }),
        json!({ "focus_min": 25, "short_break_min": 5, "long_break_min": 61, "cycles": 4 }),
        json!({ "focus_min": 25, "short_break_min": 5, "long_break_min": 15, "cycles": 0 }),
        json!({ "focus_min": 25, "short_break_min": 5, "long_break_min": 15, "cycles": 9 }),
        json!({ "focus_min": 25, "short_break_min": 5, "long_break_min": 15 }),
        json!({ "focus_min": -25, "short_break_min": 5, "long_break_min": 15, "cycles": 4 }),
    ];
    for invalid in invalid_presets {
        for frame in [
            response_frame(focus_state_json_with("preset", invalid.clone())),
            event_frame(focus_state_json_with("preset", invalid.clone())),
        ] {
            let error = rejection(&frame);
            assert!(
                matches!(
                    error,
                    ProtocolError::Malformed | ProtocolError::Validation { .. }
                ),
                "a state with the preset {invalid} is malformed or a validation error, got {error:?}"
            );
        }
    }
}

#[test]
fn new_fields_of_the_wrong_type_are_malformed() {
    let wrong = [
        ("preset", json!("classic")),
        ("preset", json!(25)),
        ("started_at_unix_ms", json!(-1)),
        ("started_at_unix_ms", json!(1.5)),
        ("started_at_unix_ms", json!("2027-01-15T08:00:00Z")),
        ("started_at_unix_ms", json!(true)),
        ("session_remaining_ms", json!(-1)),
        ("session_remaining_ms", json!(0.5)),
        ("session_remaining_ms", json!("1:45:00")),
        ("session_remaining_ms", json!({ "ms": 5 })),
    ];
    for (key, value) in wrong {
        for frame in [
            response_frame(focus_state_json_with(key, value.clone())),
            event_frame(focus_state_json_with(key, value.clone())),
        ] {
            assert_eq!(
                rejection(&frame),
                ProtocolError::Malformed,
                "`{key}`: {value} is not a valid value"
            );
        }
    }
}

#[test]
fn unknown_fields_in_the_state_s_preset_are_ignored() {
    let state = focus_state_json_with(
        "preset",
        json!({
            "focus_min": 25,
            "short_break_min": 5,
            "long_break_min": 15,
            "cycles": 4,
            "name": "Classic",
            "auto_start": true
        }),
    );
    assert_eq!(decoded_state(&response_frame(state.clone())), focus_state());
    assert_eq!(decoded_state(&event_frame(state)), focus_state());
}
