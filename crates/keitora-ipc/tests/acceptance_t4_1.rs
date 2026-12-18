// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.1, protocol part: the error code
//! `not_permitted`, which the native messaging host answers the browser
//! extension with when it refuses to forward a request (every request but
//! `get_state`, `get_blocklist` and `subscribe`). The host's own tests are
//! in `crates/keitora-nmh/tests/acceptance_t4_1.rs`.
//!
//! # The change these tests expect (`keitora_ipc::ProtocolError`)
//!
//! ```text
//! /// The request is valid, but this peer doesn't let the client make it.
//! NotPermitted,          // a unit variant; code() == "not_permitted"
//! ```
//!
//! On the wire: `{ "code": "not_permitted" }`, with no other field.
//! Additive (ADR-0014): `ProtocolError` is already `#[non_exhaustive]` and
//! `v` stays 1. The golden fixture `tests/acceptance/wire_v1.json` is left
//! unchanged (its sample list is pinned by `acceptance_t2_3.rs`), so the
//! wire shape is pinned here.
//!
//! # Criteria covered
//!
//! - **P1** `not_permitted` has its stable code and wire shape, with nothing
//!   else in the error: `not_permitted_has_its_code_and_wire_shape`.
//! - **P2** a `not_permitted` response decodes back to the same message, as
//!   a client reads it: `a_not_permitted_response_round_trips`.
//! - **P3** the change is additive: the protocol version stays 1:
//!   `the_protocol_version_stays_1`.

#![cfg(test)]

use keitora_ipc::{
    Envelope, Message, MessageId, PROTOCOL_VERSION, ProtocolError, Response, decode, encode,
};
use serde_json::{Value, json};

fn denied(id: &str) -> Envelope {
    Envelope::new(
        MessageId::new(id).expect("a valid id"),
        Message::Response(Response::Error {
            error: ProtocolError::NotPermitted,
        }),
    )
}

fn wire(envelope: &Envelope) -> Value {
    let frame = encode(envelope).expect("encodes");
    let (line, newline) = frame
        .split_last()
        .map(|(last, line)| (line, *last))
        .expect("a frame");
    assert_eq!(newline, b'\n');
    serde_json::from_slice(line).expect("JSON")
}

#[test]
fn not_permitted_has_its_code_and_wire_shape() {
    assert_eq!(ProtocolError::NotPermitted.code(), "not_permitted");
    assert_eq!(
        wire(&denied("t-denied")),
        json!({
            "v": 1, "id": "t-denied", "kind": "response",
            "payload": { "type": "error", "error": { "code": "not_permitted" } }
        })
    );
    assert!(
        !ProtocolError::NotPermitted.to_string().is_empty(),
        "it displays as an error"
    );
}

#[test]
fn a_not_permitted_response_round_trips() {
    let envelope = denied("t-denied-round-trip");
    let frame = encode(&envelope).expect("encodes");
    let line = frame.strip_suffix(b"\n").expect("ends in a newline");
    assert_eq!(decode(line).expect("decodes"), envelope);

    // As another peer would write it, with a field added by a newer version.
    let written = br#"{"v":1,"id":"t-denied-2","kind":"response","payload":{"type":"error","error":{"code":"not_permitted","zq_future":1}}}"#;
    assert_eq!(decode(written).expect("decodes"), denied("t-denied-2"));
}

#[test]
fn the_protocol_version_stays_1() {
    assert_eq!(PROTOCOL_VERSION, 1);
}
