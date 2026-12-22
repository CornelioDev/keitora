// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.6, protocol part: the extension's heartbeat
//! (`report_extension`), the browsers' extension status
//! (`get_extension_status`, `extension_status`) and its event
//! (`extension_status_changed`). Test depth: critical.
//!
//! What the service does with them is tested end to end in
//! `crates/keitora-service/tests/acceptance_t4_6.rs`, the native messaging
//! host's forwarding in `crates/keitora-nmh/tests/acceptance_t4_6.rs`.
//!
//! # The change these tests expect (`keitora_ipc`, exported at the root)
//!
//! ```text
//! pub enum Request {
//!     …,
//!     /// The extension's heartbeat: whether it has site access on every
//!     /// http and https site. The service tells which browser sent it from
//!     /// the pipe client's process tree, never from the message.
//!     ReportExtension { site_access: bool },
//!     /// The extension status of each supported browser.
//!     GetExtensionStatus,
//! }
//! pub enum Response { …, ExtensionStatus { browsers: Vec<BrowserStatus> } }
//! pub enum Event { …, ExtensionStatusChanged { browsers: Vec<BrowserStatus> } }
//!
//! /// A supported browser. On the wire "chrome" | "edge".
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
//! pub enum Browser { Chrome, Edge }
//!
//! /// What the service knows of a browser's extension.
//! /// On the wire "active" | "no_site_access" | "inactive".
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
//! pub enum ExtensionState { Active, NoSiteAccess, Inactive }
//!
//! /// One browser and its status. On the wire { "browser", "status" }.
//! #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
//! pub struct BrowserStatus { pub browser: Browser, pub status: ExtensionState }
//! ```
//!
//! Additive (ADR-0014): `v` stays 1. The golden fixture
//! `tests/acceptance/wire_v1.json` is left unchanged, as in T-4.1 (its list
//! is pinned by `acceptance_t2_3.rs`, and `keitora-nmh`'s T-4.1 tests treat
//! every golden request but three as one the host refuses), so the wire
//! shapes are pinned here.
//!
//! # Criteria covered
//!
//! - **P1** `report_extension` carries only `site_access`, a boolean:
//!   `report_extension_carries_only_site_access`.
//! - **P2** a client can't name the browser it reports for: any field next
//!   to `site_access`, such as `browser`, is dropped when decoded:
//!   `a_report_cannot_name_its_browser`.
//! - **P3** a report without `site_access`, or with one that isn't a
//!   boolean, is `malformed`:
//!   `a_report_without_a_boolean_site_access_is_malformed`.
//! - **P4** `get_extension_status` has no field:
//!   `get_extension_status_has_no_field`.
//! - **P5** `extension_status` and `extension_status_changed` carry
//!   `browsers`, a list of `{ browser, status }` with the wire names above,
//!   and round trip: `the_status_response_and_event_carry_each_browser`,
//!   `every_browser_and_status_round_trips`.
//! - **P6** the change is additive: `the_protocol_version_stays_1`.

#![cfg(test)]

use keitora_ipc::{
    Browser, BrowserStatus, Envelope, Event, ExtensionState, Message, MessageId, PROTOCOL_VERSION,
    ProtocolError, Request, Response, decode, encode,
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

/// A request frame with `payload`, as another peer would write it.
fn request_line(id: &str, payload: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({ "v": 1, "id": id, "kind": "request", "payload": payload }))
        .expect("JSON serializes")
}

fn both(chrome: ExtensionState, edge: ExtensionState) -> Vec<BrowserStatus> {
    vec![
        BrowserStatus {
            browser: Browser::Chrome,
            status: chrome,
        },
        BrowserStatus {
            browser: Browser::Edge,
            status: edge,
        },
    ]
}

#[test]
fn report_extension_carries_only_site_access() {
    for site_access in [true, false] {
        let report = envelope(
            "t46-report",
            Message::Request(Request::ReportExtension { site_access }),
        );
        assert_eq!(
            wire(&report),
            json!({
                "v": 1, "id": "t46-report", "kind": "request",
                "payload": { "type": "report_extension", "site_access": site_access }
            })
        );
        assert_eq!(round_trip(&report), report);
    }
}

#[test]
fn a_report_cannot_name_its_browser() {
    let line = request_line(
        "t46-named",
        &json!({
            "type": "report_extension",
            "site_access": true,
            "browser": "edge",
            "pid": 4242,
            "exe": "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"
        }),
    );

    let decoded = decode(&line).expect("unknown fields are ignored, as everywhere");

    assert_eq!(
        decoded,
        envelope(
            "t46-named",
            Message::Request(Request::ReportExtension { site_access: true })
        )
    );
    let again = wire(&decoded);
    assert_eq!(
        again["payload"],
        json!({ "type": "report_extension", "site_access": true }),
        "nothing but site_access survives a re-encoding"
    );
}

#[test]
fn a_report_without_a_boolean_site_access_is_malformed() {
    for payload in [
        json!({ "type": "report_extension" }),
        json!({ "type": "report_extension", "site_access": null }),
        json!({ "type": "report_extension", "site_access": "true" }),
        json!({ "type": "report_extension", "site_access": 1 }),
        json!({ "type": "report_extension", "site_access": { "granted": true } }),
    ] {
        let rejected = decode(&request_line("t46-bad", &payload))
            .expect_err("a report needs a boolean site_access");
        assert_eq!(rejected.error(), &ProtocolError::Malformed, "{payload}");
        assert_eq!(
            rejected.id().map(MessageId::as_str),
            Some("t46-bad"),
            "the error answers the request's id: {payload}"
        );
    }
}

#[test]
fn get_extension_status_has_no_field() {
    let request = envelope("t46-get", Message::Request(Request::GetExtensionStatus));
    assert_eq!(
        wire(&request),
        json!({
            "v": 1, "id": "t46-get", "kind": "request",
            "payload": { "type": "get_extension_status" }
        })
    );
    assert_eq!(round_trip(&request), request);
}

#[test]
fn the_status_response_and_event_carry_each_browser() {
    let browsers = both(ExtensionState::Active, ExtensionState::NoSiteAccess);
    let expected_browsers = json!([
        { "browser": "chrome", "status": "active" },
        { "browser": "edge", "status": "no_site_access" }
    ]);

    let response = envelope(
        "t46-status",
        Message::Response(Response::ExtensionStatus {
            browsers: browsers.clone(),
        }),
    );
    assert_eq!(
        wire(&response),
        json!({
            "v": 1, "id": "t46-status", "kind": "response",
            "payload": { "type": "extension_status", "browsers": expected_browsers }
        })
    );

    let event = envelope(
        "t46-event",
        Message::Event(Event::ExtensionStatusChanged { browsers }),
    );
    assert_eq!(
        wire(&event),
        json!({
            "v": 1, "id": "t46-event", "kind": "event",
            "payload": { "type": "extension_status_changed", "browsers": expected_browsers }
        })
    );

    // As another peer would write it, with fields a newer version adds.
    let written = br#"{"v":1,"id":"t46-ev2","kind":"event","payload":{"type":"extension_status_changed","zq":1,"browsers":[{"browser":"chrome","status":"inactive","zq":2},{"browser":"edge","status":"active"}]}}"#;
    assert_eq!(
        decode(written).expect("decodes"),
        envelope(
            "t46-ev2",
            Message::Event(Event::ExtensionStatusChanged {
                browsers: both(ExtensionState::Inactive, ExtensionState::Active),
            })
        )
    );
}

#[test]
fn every_browser_and_status_round_trips() {
    let states = [
        ExtensionState::Active,
        ExtensionState::NoSiteAccess,
        ExtensionState::Inactive,
    ];
    let names = ["active", "no_site_access", "inactive"];
    for (state, name) in states.iter().zip(names) {
        assert_eq!(
            serde_json::to_value(state).expect("serializes"),
            json!(name)
        );
        for other in states {
            let browsers = both(*state, other);
            let response = envelope(
                "t46-rt",
                Message::Response(Response::ExtensionStatus {
                    browsers: browsers.clone(),
                }),
            );
            assert_eq!(round_trip(&response), response);
            let event = envelope(
                "t46-rt-ev",
                Message::Event(Event::ExtensionStatusChanged { browsers }),
            );
            assert_eq!(round_trip(&event), event);
        }
    }
    assert_eq!(
        serde_json::to_value(Browser::Chrome).expect("serializes"),
        json!("chrome")
    );
    assert_eq!(
        serde_json::to_value(Browser::Edge).expect("serializes"),
        json!("edge")
    );
}

#[test]
fn the_protocol_version_stays_1() {
    assert_eq!(PROTOCOL_VERSION, 1);
}
