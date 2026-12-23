// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.6, native messaging host part: the host forwards
//! the extension's heartbeat, `report_extension`, to the service, as it
//! forwards `get_state`, `get_blocklist` and `subscribe` (T-4.1), and still
//! refuses everything else, `get_extension_status` included. Test depth:
//! critical.
//!
//! The protocol part is in `crates/keitora-ipc/tests/acceptance_t4_6.rs`;
//! the service's side, end to end through this host, in
//! `crates/keitora-service/tests/acceptance_t4_6.rs`.
//!
//! # Criteria and the tests that cover them
//!
//! - **N1** `report_extension` reaches the service decoded and re-encoded by
//!   keitora-ipc, as one frame with only `site_access` in it (a `browser`
//!   or any other field the extension adds never reaches the pipe), and the
//!   service's answer comes back:
//!   `report_extension_is_forwarded_re_encoded_and_answered`.
//! - **N2** a `report_extension` that doesn't decode (no boolean
//!   `site_access`) gets the decoder's error and never reaches the service:
//!   `a_report_that_does_not_decode_never_reaches_the_service`.
//! - **N3** `get_extension_status`, which only the desktop app may ask, is
//!   answered `not_permitted` by the host and never reaches the service, and
//!   the stream goes on:
//!   `get_extension_status_is_answered_not_permitted_and_never_reaches_the_service`.
//!
//! It reuses T-4.1's fake service and browser side
//! (`acceptance_nmh/fake_service.rs`, `acceptance_nmh/native.rs`).

#![cfg(test)]

#[path = "acceptance_nmh/fake_service.rs"]
#[expect(dead_code, reason = "this file uses part of the fake service")]
mod fake_service;
#[path = "acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses part of the browser's side")]
mod native;

use std::path::Path;

use keitora_ipc::{Message, Request, decode};
use serde_json::{Value, json};

use self::fake_service::{FakeService, unique_pipe_name};
use self::native::{Host, PIPE_ENV};

fn host_binary() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_keitora-nmh"))
}

/// A fake service on a pipe of its own and a host connected to it.
fn bridge(test: &str) -> (FakeService, Host) {
    let pipe = unique_pipe_name(test);
    let service = FakeService::start(&pipe);
    let host = Host::spawn(host_binary(), |command| {
        command.env(PIPE_ENV, &pipe);
    });
    (service, host)
}

fn request(id: &str, payload: Value) -> Value {
    json!({ "v": 1, "id": id, "kind": "request", "payload": payload })
}

/// The payloads of the frames the service received, as JSON, in order.
fn received_payloads(service: &FakeService) -> Vec<Value> {
    service
        .frames()
        .iter()
        .map(|frame| {
            let value: Value = serde_json::from_slice(frame).expect("a JSON frame");
            value["payload"].clone()
        })
        .collect()
}

#[test]
fn report_extension_is_forwarded_re_encoded_and_answered() {
    let (service, mut host) = bridge("t46-report");

    for (index, site_access) in [true, false].into_iter().enumerate() {
        let id = format!("ext-report-{index}");
        let mut message = request(
            &id,
            json!({
                "type": "report_extension",
                "site_access": site_access,
                "browser": "edge",
                "zq_extra": { "nested": [1, 2, 3] }
            }),
        );
        message["zq_outer"] = json!("dropped");
        // Spread over several lines: nothing the extension writes may add a
        // line to the pipe.
        let body = serde_json::to_vec_pretty(&message).expect("serializes");
        host.send_body(&body);

        let answer = host.response_to(&id);
        assert_eq!(
            answer,
            json!({ "v": 1, "id": id, "kind": "response", "payload": { "type": "ok" } }),
            "the service's answer comes back"
        );
    }

    let frames = service.frames();
    assert_eq!(frames.len(), 2, "one frame per report");
    for (frame, site_access) in frames.iter().zip([true, false]) {
        assert!(!frame.contains(&b'\n'), "each report is one line");
        let envelope = decode(frame).expect("a valid frame");
        assert_eq!(
            envelope.message(),
            &Message::Request(Request::ReportExtension { site_access })
        );
    }
    assert_eq!(
        received_payloads(&service),
        vec![
            json!({ "type": "report_extension", "site_access": true }),
            json!({ "type": "report_extension", "site_access": false }),
        ],
        "only site_access reaches the service: never a browser the extension names"
    );
    host.assert_stderr_clean(&["zq_extra", "nested"]);
}

#[test]
fn a_report_that_does_not_decode_never_reaches_the_service() {
    let (service, mut host) = bridge("t46-bad-report");

    for (index, payload) in [
        json!({ "type": "report_extension" }),
        json!({ "type": "report_extension", "site_access": "yes" }),
        json!({ "type": "report_extension", "site_access": null }),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("ext-bad-{index}");
        let message = request(&id, payload.clone());
        host.send(&message);
        let answer = host.response_to(&id);
        assert_eq!(answer["payload"]["type"], "error", "{payload}: {answer}");
        assert_eq!(
            answer["payload"]["error"]["code"], "malformed",
            "{payload}: {answer}"
        );
    }
    assert_eq!(
        service.bytes_received(),
        0,
        "no report that fails to decode reached the service"
    );
    host.assert_stderr_clean(&[]);
}

#[test]
fn get_extension_status_is_answered_not_permitted_and_never_reaches_the_service() {
    let (service, mut host) = bridge("t46-status");

    host.send(&request(
        "ext-status",
        json!({ "type": "get_extension_status" }),
    ));
    assert_eq!(
        host.response_to("ext-status"),
        json!({
            "v": 1, "id": "ext-status", "kind": "response",
            "payload": { "type": "error", "error": { "code": "not_permitted" } }
        })
    );
    assert_eq!(service.bytes_received(), 0, "the service never saw it");

    // The stream goes on, and a report still gets through.
    host.send(&request(
        "ext-after",
        json!({ "type": "report_extension", "site_access": true }),
    ));
    assert_eq!(
        host.response_to("ext-after")["payload"]["type"],
        "ok",
        "a report after the refusal is forwarded"
    );
    assert_eq!(
        received_payloads(&service),
        vec![json!({ "type": "report_extension", "site_access": true })]
    );
    host.assert_stderr_clean(&[]);
}
