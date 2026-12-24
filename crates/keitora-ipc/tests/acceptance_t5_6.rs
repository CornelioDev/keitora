// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.6, protocol part: the optional setting, off by
//! default, that makes strict sessions also end Task Manager and the
//! service management tools. Test depth: critical.
//!
//! What the service does with it is tested in
//! `crates/keitora-service/tests/acceptance_t5_6.rs` (store, snapshot,
//! engine) and `acceptance_t5_6_service.rs` (end to end).
//!
//! # The change these tests expect (`keitora_ipc::Settings`)
//!
//! ```text
//! pub struct Settings {
//!     pub default_preset: PomodoroPreset,
//!     /// Whether the next strict sessions also end Task Manager and the
//!     /// service management tools. Off by default.
//!     pub block_system_tools: bool,
//! }
//! ```
//!
//! Additive to protocol v1 (ADR-0014): `v` stays 1. On the wire the field
//! is `settings.block_system_tools`, in `update_settings` and in the
//! `settings` response alike. It is written only when true, so a frame
//! with the setting off is byte for byte what it was before T-5.6 (the
//! golden frames of `acceptance/wire_v1.json` don't change); a frame
//! without it reads as false. Anything but a JSON boolean is `malformed`.
//!
//! # Criteria covered
//!
//! - **P1** the setting travels both ways, in a request and a response:
//!   `the_setting_on_travels_in_update_settings_and_the_settings_response`.
//! - **P2** off is left off the wire, so existing frames stay identical:
//!   `the_setting_off_is_left_off_the_wire`.
//! - **P3** a frame without it, from a client or service before T-5.6,
//!   reads as off, and an explicit false reads as off:
//!   `a_frame_without_the_setting_reads_as_off`,
//!   `an_explicit_false_reads_as_off`.
//! - **P4** a value that isn't a boolean is refused as malformed:
//!   `a_setting_that_is_not_a_boolean_is_malformed`.
//! - **P5** the change is additive: `the_protocol_version_stays_1`.

#![cfg(test)]

use keitora_core::engine::PomodoroPreset;
use keitora_ipc::{
    Envelope, Message, MessageId, PROTOCOL_VERSION, ProtocolError, Request, Response, Settings,
    decode, encode,
};
use serde_json::{Value, json};

fn envelope(id: &str, message: Message) -> Envelope {
    Envelope::new(MessageId::new(id).expect("a valid id"), message)
}

/// The frame `envelope` encodes to, as JSON.
fn wire(envelope: &Envelope) -> Value {
    let frame = encode(envelope).expect("encodes");
    let line = frame.strip_suffix(b"\n").expect("ends in a newline");
    serde_json::from_slice(line).expect("JSON")
}

/// Encodes then decodes `envelope`.
fn round_trip(envelope: &Envelope) -> Envelope {
    let frame = encode(envelope).expect("encodes");
    let line = frame.strip_suffix(b"\n").expect("ends in a newline");
    decode(line).expect("decodes")
}

/// Decodes the frame `value`; an error is why it was rejected.
fn decode_json(value: &Value) -> Result<Envelope, ProtocolError> {
    decode(&serde_json::to_vec(value).expect("serializes")).map_err(|error| error.error().clone())
}

/// A preset other than the default, so that a mix-up would show.
fn preset() -> PomodoroPreset {
    PomodoroPreset::new(50, 10, 20, 3).expect("a valid preset")
}

/// `preset()` as it is on the wire.
fn preset_json() -> Value {
    json!({ "focus_min": 50, "short_break_min": 10, "long_break_min": 20, "cycles": 3 })
}

fn settings(block_system_tools: bool) -> Settings {
    Settings {
        default_preset: preset(),
        block_system_tools,
    }
}

/// An `update_settings` request carrying `settings`.
fn update(settings: Settings) -> Envelope {
    envelope(
        "t56-update",
        Message::Request(Request::UpdateSettings { settings }),
    )
}

/// A `settings` response carrying `settings`.
fn answer(settings: Settings) -> Envelope {
    envelope(
        "t56-answer",
        Message::Response(Response::Settings { settings }),
    )
}

/// The raw `update_settings` frame whose settings object is `settings`.
fn raw_update(settings: Value) -> Value {
    json!({
        "v": 1, "id": "t56-raw-update", "kind": "request",
        "payload": { "type": "update_settings", "settings": settings }
    })
}

/// The raw `settings` response frame whose settings object is `settings`.
fn raw_answer(settings: Value) -> Value {
    json!({
        "v": 1, "id": "t56-raw-answer", "kind": "response",
        "payload": { "type": "settings", "settings": settings }
    })
}

/// The settings a decoded request or response carries.
fn settings_of(envelope: &Envelope) -> Settings {
    match envelope.message() {
        Message::Request(Request::UpdateSettings { settings })
        | Message::Response(Response::Settings { settings }) => settings.clone(),
        other => panic!("not settings: {other:?}"),
    }
}

#[test]
fn the_setting_on_travels_in_update_settings_and_the_settings_response() {
    for (what, sent) in [
        ("update_settings", update(settings(true))),
        ("settings", answer(settings(true))),
    ] {
        assert_eq!(
            wire(&sent)["payload"]["settings"],
            json!({ "default_preset": preset_json(), "block_system_tools": true }),
            "{what}: the setting on is written as true"
        );
        assert_eq!(round_trip(&sent), sent, "{what} round trips");
        assert!(settings_of(&round_trip(&sent)).block_system_tools, "{what}");
    }
}

#[test]
fn the_setting_off_is_left_off_the_wire() {
    for (what, sent) in [
        ("update_settings", update(settings(false))),
        ("settings", answer(settings(false))),
    ] {
        assert_eq!(
            wire(&sent)["payload"]["settings"],
            json!({ "default_preset": preset_json() }),
            "{what}: with the setting off the frame is exactly what it was before T-5.6"
        );
        assert_eq!(round_trip(&sent), sent, "{what} round trips");
    }
}

#[test]
fn a_frame_without_the_setting_reads_as_off() {
    let old = json!({ "default_preset": preset_json() });
    for (what, frame) in [
        ("update_settings", raw_update(old.clone())),
        ("settings", raw_answer(old)),
    ] {
        let decoded = decode_json(&frame)
            .unwrap_or_else(|error| panic!("{what} without the setting decodes: {error:?}"));
        assert_eq!(settings_of(&decoded), settings(false), "{what}");
    }
}

#[test]
fn an_explicit_false_reads_as_off() {
    let off = json!({ "default_preset": preset_json(), "block_system_tools": false });
    for (what, frame) in [
        ("update_settings", raw_update(off.clone())),
        ("settings", raw_answer(off)),
    ] {
        let decoded = decode_json(&frame)
            .unwrap_or_else(|error| panic!("{what} with false decodes: {error:?}"));
        assert_eq!(settings_of(&decoded), settings(false), "{what}");
    }
}

#[test]
fn a_setting_that_is_not_a_boolean_is_malformed() {
    for bad in [
        json!("true"),
        json!(1),
        json!(0),
        json!(null),
        json!([true]),
        json!({ "on": true }),
    ] {
        let value = json!({ "default_preset": preset_json(), "block_system_tools": bad });
        for (what, frame) in [
            ("update_settings", raw_update(value.clone())),
            ("settings", raw_answer(value.clone())),
        ] {
            assert_eq!(
                decode_json(&frame).map(|envelope| settings_of(&envelope)),
                Err(ProtocolError::Malformed),
                "{what} with block_system_tools = {bad}"
            );
        }
    }
}

#[test]
fn the_protocol_version_stays_1() {
    assert_eq!(PROTOCOL_VERSION, 1);
    assert_eq!(wire(&update(settings(true)))["v"], json!(1));
}
