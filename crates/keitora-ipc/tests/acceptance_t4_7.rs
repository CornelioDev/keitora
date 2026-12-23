// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.7, protocol part: Brave, which reads Chrome's
//! native messaging hosts and so runs the extension, is a third supported
//! browser (decision D7). Test depth: critical.
//!
//! What the service does with it is tested end to end in
//! `crates/keitora-service/tests/acceptance_t4_7.rs`.
//!
//! # The change these tests expect (`keitora_ipc`, exported at the root)
//!
//! ```text
//! /// A supported browser. On the wire "chrome" | "edge" | "brave".
//! pub enum Browser { Chrome, Edge, Brave }
//! impl Browser {
//!     /// Every supported browser, in the order the service lists them.
//!     pub const ALL: [Browser; 3] = [Chrome, Edge, Brave];
//! }
//! ```
//!
//! Additive (ADR-0014): `v` stays 1, and the messages that carry browsers
//! (`extension_status`, `extension_status_changed`) keep their shape.
//!
//! # Criteria covered
//!
//! - **P1** Brave is `"brave"` on the wire, both ways:
//!   `brave_is_brave_on_the_wire`.
//! - **P2** the supported browsers are Chrome, Edge, then Brave, the order
//!   in which the service lists them:
//!   `the_supported_browsers_are_chrome_edge_then_brave`.
//! - **P3** `extension_status` and `extension_status_changed` carry Brave
//!   like the others, and round trip:
//!   `the_status_response_and_event_carry_brave`.
//! - **P4** a browser the protocol doesn't know is still not a browser:
//!   `an_unknown_browser_is_malformed`.
//! - **P5** the change is additive: `the_protocol_version_stays_1`.

#![cfg(test)]

use keitora_ipc::{
    Browser, BrowserStatus, Envelope, Event, ExtensionState, Message, MessageId, PROTOCOL_VERSION,
    Response, decode, encode,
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

/// Chrome, Edge and Brave with these statuses, in that order.
fn three(
    chrome: ExtensionState,
    edge: ExtensionState,
    brave: ExtensionState,
) -> Vec<BrowserStatus> {
    vec![
        BrowserStatus {
            browser: Browser::Chrome,
            status: chrome,
        },
        BrowserStatus {
            browser: Browser::Edge,
            status: edge,
        },
        BrowserStatus {
            browser: Browser::Brave,
            status: brave,
        },
    ]
}

#[test]
fn brave_is_brave_on_the_wire() {
    assert_eq!(
        serde_json::to_value(Browser::Brave).expect("serializes"),
        json!("brave")
    );
    assert_eq!(
        serde_json::from_value::<Browser>(json!("brave")).expect("deserializes"),
        Browser::Brave
    );
    // The others keep their names.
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
fn the_supported_browsers_are_chrome_edge_then_brave() {
    assert_eq!(
        Browser::ALL,
        [Browser::Chrome, Browser::Edge, Browser::Brave]
    );
}

#[test]
fn the_status_response_and_event_carry_brave() {
    let browsers = three(
        ExtensionState::Inactive,
        ExtensionState::Active,
        ExtensionState::NoSiteAccess,
    );
    let expected_browsers = json!([
        { "browser": "chrome", "status": "inactive" },
        { "browser": "edge", "status": "active" },
        { "browser": "brave", "status": "no_site_access" }
    ]);

    let response = envelope(
        "t47-status",
        Message::Response(Response::ExtensionStatus {
            browsers: browsers.clone(),
        }),
    );
    assert_eq!(
        wire(&response),
        json!({
            "v": 1, "id": "t47-status", "kind": "response",
            "payload": { "type": "extension_status", "browsers": expected_browsers }
        })
    );
    assert_eq!(round_trip(&response), response);

    let event = envelope(
        "t47-event",
        Message::Event(Event::ExtensionStatusChanged {
            browsers: browsers.clone(),
        }),
    );
    assert_eq!(
        wire(&event),
        json!({
            "v": 1, "id": "t47-event", "kind": "event",
            "payload": { "type": "extension_status_changed", "browsers": expected_browsers }
        })
    );
    assert_eq!(round_trip(&event), event);

    // As the service writes it, read by another peer's decoder.
    let written = br#"{"v":1,"id":"t47-ev2","kind":"event","payload":{"type":"extension_status_changed","browsers":[{"browser":"chrome","status":"inactive"},{"browser":"edge","status":"active"},{"browser":"brave","status":"no_site_access"}]}}"#;
    assert_eq!(
        decode(written).expect("decodes"),
        envelope(
            "t47-ev2",
            Message::Event(Event::ExtensionStatusChanged { browsers })
        )
    );
}

#[test]
fn an_unknown_browser_is_malformed() {
    let written = br#"{"v":1,"id":"t47-unknown","kind":"event","payload":{"type":"extension_status_changed","browsers":[{"browser":"firefox","status":"active"}]}}"#;
    assert!(
        decode(written).is_err(),
        "firefox is not a browser the protocol knows"
    );
}

#[test]
fn the_protocol_version_stays_1() {
    assert_eq!(PROTOCOL_VERSION, 1);
}
