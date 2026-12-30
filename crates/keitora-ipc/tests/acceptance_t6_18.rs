// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.18, protocol part: the desktop app asks which
//! open programs a session with a blocklist would close at once, to warn
//! the user before it starts. Test depth: critical.
//!
//! What the service answers is tested in
//! `crates/keitora-service/tests/acceptance_t6_18.rs` and
//! `acceptance_t6_18_service.rs`.
//!
//! # The API these tests expect
//!
//! ```text
//! Request::ListAppsToClose { blocklist_id: String }
//! Response::AppsToClose { names: Vec<String> }
//! ```
//!
//! On the wire, `{"type":"list_apps_to_close","blocklist_id":"work"}` and
//! `{"type":"apps_to_close","names":["Discord"]}`. Additive to protocol v1
//! (ADR-0014): `v` stays 1. The list isn't paged: a blocklist has at most
//! 500 targets, and there are few unsupported browsers.
//!
//! # Criteria covered
//!
//! - **P1** the request and its answer travel under those names, and `v`
//!   stays 1:
//!   `the_request_and_its_answer_have_their_wire_form_and_round_trip`.
//! - **P2** the blocklist's id is checked like every other id, and a
//!   request without a text id is malformed:
//!   `a_blocklist_id_that_is_not_an_id_is_refused`,
//!   `a_request_without_a_text_id_is_malformed`.
//! - **P3** an answer whose names aren't a list of texts is malformed:
//!   `an_answer_without_a_list_of_texts_is_malformed`.
//! - **P4** the longest answer the service can give fits in a frame:
//!   `the_longest_answer_fits_in_a_frame`.

#![cfg(test)]

use keitora_core::model::{MAX_ID_LEN, MAX_NAME_LEN, MAX_TARGETS};
use keitora_ipc::{
    Envelope, Message, MessageId, PROTOCOL_VERSION, ProtocolError, Request, Response, decode,
    encode,
};
use serde_json::{Value, json};

fn envelope(message: Message) -> Envelope {
    Envelope::new(MessageId::new("t618").expect("a valid id"), message)
}

/// The frame `envelope` encodes to, without its line ending.
fn frame(envelope: &Envelope) -> Vec<u8> {
    let mut frame = encode(envelope).expect("encodes");
    assert_eq!(frame.pop(), Some(b'\n'), "a frame ends in a newline");
    frame
}

/// A frame of `kind` that carries `payload`.
fn raw(kind: &str, payload: &Value) -> Value {
    json!({ "v": 1, "id": "t618", "kind": kind, "payload": payload })
}

/// Decodes the frame `value`; an error is why it was rejected.
fn decode_json(value: &Value) -> Result<Envelope, ProtocolError> {
    decode(&serde_json::to_vec(value).expect("serializes")).map_err(|error| error.error().clone())
}

fn answer(names: &[&str]) -> Message {
    Message::Response(Response::AppsToClose {
        names: names.iter().map(|&name| name.to_owned()).collect(),
    })
}

#[test]
fn the_request_and_its_answer_have_their_wire_form_and_round_trip() {
    let cases = [
        (
            "request",
            Message::Request(Request::ListAppsToClose {
                blocklist_id: "work".to_owned(),
            }),
            json!({ "type": "list_apps_to_close", "blocklist_id": "work" }),
        ),
        (
            "response",
            answer(&["Discord", "Editor de Ñandú"]),
            json!({ "type": "apps_to_close", "names": ["Discord", "Editor de Ñandú"] }),
        ),
        (
            "response",
            answer(&[]),
            json!({ "type": "apps_to_close", "names": [] }),
        ),
    ];
    for (kind, message, payload) in cases {
        let sent = envelope(message);
        let bytes = frame(&sent);
        let written: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(written, raw(kind, &payload));
        assert_eq!(decode(&bytes).expect("decodes"), sent, "{payload}");
    }
    assert_eq!(PROTOCOL_VERSION, 1, "the change is additive");
}

#[test]
fn a_blocklist_id_that_is_not_an_id_is_refused() {
    let too_long = "a".repeat(MAX_ID_LEN + 1);
    for bad in ["", "../work", "wörk", "a b", too_long.as_str()] {
        let refused = decode_json(&raw(
            "request",
            &json!({ "type": "list_apps_to_close", "blocklist_id": bad }),
        ));
        assert!(
            matches!(
                &refused,
                Err(ProtocolError::Validation { field, .. }) if field == "blocklist_id"
            ),
            "{bad:?}: {refused:?}"
        );
    }
}

#[test]
fn a_request_without_a_text_id_is_malformed() {
    for payload in [
        json!({ "type": "list_apps_to_close" }),
        json!({ "type": "list_apps_to_close", "blocklist_id": null }),
        json!({ "type": "list_apps_to_close", "blocklist_id": ["work"] }),
    ] {
        assert_eq!(
            decode_json(&raw("request", &payload)),
            Err(ProtocolError::Malformed),
            "{payload}"
        );
    }
}

#[test]
fn an_answer_without_a_list_of_texts_is_malformed() {
    for payload in [
        json!({ "type": "apps_to_close" }),
        json!({ "type": "apps_to_close", "names": "Discord" }),
        json!({ "type": "apps_to_close", "names": ["Discord", 7] }),
    ] {
        assert_eq!(
            decode_json(&raw("response", &payload)),
            Err(ProtocolError::Malformed),
            "{payload}"
        );
    }
}

#[test]
fn the_longest_answer_fits_in_a_frame() {
    // A quote takes two bytes in JSON.
    let name = "\"".repeat(MAX_NAME_LEN);
    let longest = envelope(Message::Response(Response::AppsToClose {
        names: vec![name; MAX_TARGETS],
    }));
    assert_eq!(decode(&frame(&longest)).expect("decodes"), longest);
}
