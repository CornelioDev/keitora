// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.17, protocol part: the extension asks to add one
//! site to a blocklist. Test depth: critical.
//!
//! The other parts are in `crates/keitora-service/tests/acceptance_t6_17.rs`
//! (what the service does) and `acceptance_t6_17_service.rs` (end to end),
//! `crates/keitora-nmh/tests/acceptance_t6_17.rs` (what the host forwards),
//! and `extension/tests/acceptance/t6-17-*.spec.ts`.
//!
//! # The API these tests expect
//!
//! ```text
//! Request::AddSite { blocklist_id: String, site: SitePattern }
//! Response::SiteAdded { already_blocked: bool }
//! ```
//!
//! On the wire,
//! `{"type":"add_site","blocklist_id":"work","site":"news.example"}` and
//! `{"type":"site_added","already_blocked":false}`. Additive to protocol v1:
//! `v` stays 1.
//!
//! # Criteria covered
//!
//! - **P1** the request and its answer travel under those names, and `v`
//!   stays 1:
//!   `the_request_and_its_answer_have_their_wire_form_and_round_trip`.
//! - **P2** the blocklist's id is checked like every other id:
//!   `a_blocklist_id_that_is_not_an_id_is_refused`.
//! - **P3** the site is a bare host the matcher can use, a domain or an IP
//!   address, and nothing else:
//!   `every_kind_of_bare_host_is_accepted_as_written`,
//!   `a_site_that_is_not_a_bare_host_is_refused`.
//! - **P4** it can only add a site: nothing else in the message is read or
//!   kept, `a_request_carries_the_blocklist_and_the_site_and_nothing_else`.
//! - **P5** a message without its fields, or with others in their place, is
//!   malformed: `a_message_without_its_fields_is_malformed`.

#![cfg(test)]

use keitora_core::model::{MAX_ID_LEN, MAX_PATTERN_LEN, SitePattern};
use keitora_ipc::{
    Envelope, Message, MessageId, PROTOCOL_VERSION, ProtocolError, Request, Response,
    ValidationKind, decode, encode,
};
use serde_json::{Value, json};

fn envelope(message: Message) -> Envelope {
    Envelope::new(MessageId::new("t617").expect("a valid id"), message)
}

/// The frame `envelope` encodes to, without its line ending.
fn frame(envelope: &Envelope) -> Vec<u8> {
    let mut frame = encode(envelope).expect("encodes");
    assert_eq!(frame.pop(), Some(b'\n'), "a frame ends in a newline");
    frame
}

/// A frame of `kind` that carries `payload`.
fn raw(kind: &str, payload: &Value) -> Value {
    json!({ "v": 1, "id": "t617", "kind": kind, "payload": payload })
}

/// Decodes the frame `value`; an error is why it was rejected.
fn decode_json(value: &Value) -> Result<Envelope, ProtocolError> {
    decode(&serde_json::to_vec(value).expect("serializes")).map_err(|error| error.error().clone())
}

/// The payload that adds `site` to `work`.
fn adding(site: &str) -> Value {
    json!({ "type": "add_site", "blocklist_id": "work", "site": site })
}

/// The request that adds `site` to `work`.
fn add_site(site: &str) -> Envelope {
    envelope(Message::Request(Request::AddSite {
        blocklist_id: "work".to_owned(),
        site: SitePattern::new(site),
    }))
}

#[test]
fn the_request_and_its_answer_have_their_wire_form_and_round_trip() {
    let answer =
        |already_blocked| envelope(Message::Response(Response::SiteAdded { already_blocked }));
    let cases = [
        ("request", add_site("news.example"), adding("news.example")),
        (
            "response",
            answer(false),
            json!({ "type": "site_added", "already_blocked": false }),
        ),
        (
            "response",
            answer(true),
            json!({ "type": "site_added", "already_blocked": true }),
        ),
    ];
    for (kind, sent, payload) in cases {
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
            &json!({ "type": "add_site", "blocklist_id": bad, "site": "news.example" }),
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
fn every_kind_of_bare_host_is_accepted_as_written() {
    for site in [
        "news.example",
        "localhost",
        "münchen.example",
        "xn--mnchen-3ya.example",
        "127.0.0.1",
        "[::1]",
    ] {
        assert_eq!(
            decode_json(&raw("request", &adding(site))),
            Ok(add_site(site)),
            "{site}"
        );
    }
}

#[test]
fn a_site_that_is_not_a_bare_host_is_refused() {
    let too_long = "a".repeat(MAX_PATTERN_LEN + 1);
    let refused = [
        ("", ValidationKind::Empty),
        (too_long.as_str(), ValidationKind::TooLong),
        ("news\n.example", ValidationKind::ControlCharacter),
        // Patterns a blocklist may hold, but not one host.
        ("news.example/", ValidationKind::NotASitePattern),
        ("news.example/live", ValidationKind::NotASitePattern),
        ("news.example\\live", ValidationKind::NotASitePattern),
        ("*.news.example", ValidationKind::NotASitePattern),
        // Patterns the matcher can't use.
        ("*", ValidationKind::NotASitePattern),
        ("news.*", ValidationKind::NotASitePattern),
        (".", ValidationKind::NotASitePattern),
        ("news..example", ValidationKind::NotASitePattern),
        ("https://news.example", ValidationKind::NotASitePattern),
        ("news.example:8443", ValidationKind::NotASitePattern),
        ("user@news.example", ValidationKind::NotASitePattern),
        ("news.example?q=1", ValidationKind::NotASitePattern),
        ("news.example#top", ValidationKind::NotASitePattern),
        ("[::1", ValidationKind::NotASitePattern),
    ];
    for (site, kind) in refused {
        assert_eq!(
            decode_json(&raw("request", &adding(site))),
            Err(ProtocolError::Validation {
                field: "site".to_owned(),
                kind
            }),
            "{site:?}"
        );
    }
}

#[test]
fn a_request_carries_the_blocklist_and_the_site_and_nothing_else() {
    let mut payload = adding("news.example");
    for (field, value) in [
        ("path", json!("/live")),
        ("url", json!("https://news.example/live?token=1")),
        ("name", json!("Renamed")),
        ("exceptions", json!(["news.example"])),
        ("targets", json!([])),
        ("remove", json!("other.example")),
        ("blocklist", json!({ "id": "work", "targets": [] })),
    ] {
        payload[field] = value;
    }
    let decoded = decode_json(&raw("request", &payload)).expect("unknown fields are ignored");
    assert_eq!(decoded, add_site("news.example"));

    let sent: Value = serde_json::from_slice(&frame(&decoded)).expect("JSON");
    assert_eq!(sent, raw("request", &adding("news.example")));
}

#[test]
fn a_message_without_its_fields_is_malformed() {
    for (kind, payload) in [
        (
            "request",
            json!({ "type": "add_site", "blocklist_id": "work" }),
        ),
        (
            "request",
            json!({ "type": "add_site", "site": "news.example" }),
        ),
        (
            "request",
            json!({ "type": "add_site", "id": "work", "site": "news.example" }),
        ),
        (
            "request",
            json!({ "type": "add_site", "blocklist_id": "work", "site": null }),
        ),
        (
            "request",
            json!({ "type": "add_site", "blocklist_id": "work", "site": ["news.example"] }),
        ),
        (
            "request",
            json!({ "type": "add_site", "blocklist_id": "work",
                    "site": { "kind": "site", "pattern": "news.example" } }),
        ),
        ("response", json!({ "type": "site_added" })),
        (
            "response",
            json!({ "type": "site_added", "already_blocked": "no" }),
        ),
    ] {
        assert_eq!(
            decode_json(&raw(kind, &payload)),
            Err(ProtocolError::Malformed),
            "{payload}"
        );
    }
}
