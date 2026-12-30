// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.17, native messaging host part: `add_site` is
//! the only change to the user's data the host lets the extension ask for.
//! Test depth: critical.
//!
//! # Criteria covered
//!
//! - **N1** the host forwards `add_site` and `list_blocklists`, re-encoded
//!   with only the fields the protocol knows, and their answers come back:
//!   `the_new_requests_reach_the_service_with_only_their_known_fields`.
//!   `acceptance_t4_1.rs` forwards every allowed golden request, now with
//!   `list_blocklists`.
//! - **N2** what isn't one bare host never reaches the service:
//!   `a_site_that_is_not_a_bare_host_never_reaches_the_service`.
//! - **N3** every other way of changing a blocklist or a session stays
//!   refused: `no_other_change_reaches_the_service`. `acceptance_t4_1.rs`
//!   checks every golden request.
//!
//! They reuse T-4.1's fake service and browser side
//! (`acceptance_nmh/fake_service.rs`, `acceptance_nmh/native.rs`).

#![cfg(test)]

#[path = "acceptance_nmh/fake_service.rs"]
#[expect(dead_code, reason = "this file uses part of the fake service")]
mod fake_service;
#[path = "acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses part of the browser's side")]
mod native;

use std::path::Path;

use serde_json::{Value, json};

use self::fake_service::{FakeService, golden, line, unique_pipe_name};
use self::native::{Host, PIPE_ENV, parse};

/// A fake service on a pipe of its own and a host connected to it.
fn bridge(test: &str) -> (FakeService, Host) {
    let pipe = unique_pipe_name(test);
    let service = FakeService::start(&pipe);
    let host = Host::spawn(Path::new(env!("CARGO_BIN_EXE_keitora-nmh")), |command| {
        command.env(PIPE_ENV, &pipe);
    });
    (service, host)
}

fn message(id: &str, kind: &str, payload: &Value) -> Value {
    json!({ "v": 1, "id": id, "kind": kind, "payload": payload })
}

fn error_response(id: &str, error: &Value) -> Value {
    message(id, "response", &json!({ "type": "error", "error": error }))
}

#[test]
fn the_new_requests_reach_the_service_with_only_their_known_fields() {
    let (service, mut host) = bridge("t617-forwarded");
    service.answer_with(|request| {
        let id = request.id().as_str();
        vec![line(&match id {
            "ext-lists" => golden("res_blocklists", id),
            _ => message(
                id,
                "response",
                &json!({ "type": "site_added", "already_blocked": false }),
            ),
        })]
    });
    let requests = [
        (
            "ext-lists",
            json!({ "type": "list_blocklists", "page": { "offset": 100, "limit": 100 } }),
            golden("res_blocklists", "ext-lists"),
        ),
        (
            "ext-add",
            json!({ "type": "add_site", "blocklist_id": "work", "site": "news.example" }),
            message(
                "ext-add",
                "response",
                &json!({ "type": "site_added", "already_blocked": false }),
            ),
        ),
    ];

    for (id, payload, answer) in &requests {
        let mut sent = payload.clone();
        sent["blocklist"] = json!({ "id": "work", "targets": [] });
        sent["url"] = json!("https://news.example/zq-private");
        host.send(&message(id, "request", &sent));
        assert_eq!(&host.response_to(id), answer, "{id}");
    }

    let received: Vec<Value> = service.frames().iter().map(|frame| parse(frame)).collect();
    let expected: Vec<Value> = requests
        .iter()
        .map(|(id, payload, _)| message(id, "request", payload))
        .collect();
    assert_eq!(received, expected);
    host.assert_stderr_clean(&["news.example", "zq-private"]);
}

#[test]
fn a_site_that_is_not_a_bare_host_never_reaches_the_service() {
    let (service, mut host) = bridge("t617-not-a-host");
    for (index, site) in [
        "news.example/live",
        "*.news.example",
        "https://news.example",
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("ext-site-{index}");
        host.send(&message(
            &id,
            "request",
            &json!({ "type": "add_site", "blocklist_id": "work", "site": site }),
        ));
        assert_eq!(
            host.response_to(&id),
            error_response(
                &id,
                &json!({ "code": "validation", "field": "site", "kind": "not_a_site_pattern" })
            ),
            "{site}"
        );
    }
    assert_eq!(service.bytes_received(), 0);
    host.assert_stderr_clean(&["news.example"]);
}

#[test]
fn no_other_change_reaches_the_service() {
    let (service, mut host) = bridge("t617-other-changes");
    let mut without_a_site = golden("req_upsert_blocklist", "unused")["payload"].clone();
    without_a_site["blocklist"]["targets"] = json!([]);
    for (index, (payload, code)) in [
        (without_a_site, "not_permitted"),
        (
            json!({ "type": "delete_blocklist", "id": "work" }),
            "not_permitted",
        ),
        (
            json!({ "type": "stop_session", "text": null }),
            "not_permitted",
        ),
        // Requests that don't exist.
        (
            json!({ "type": "remove_site", "blocklist_id": "work", "site": "news.example" }),
            "malformed",
        ),
        (
            json!({ "type": "add_exception", "blocklist_id": "work", "site": "news.example" }),
            "malformed",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("ext-change-{index}");
        host.send(&message(&id, "request", &payload));
        assert_eq!(
            host.response_to(&id),
            error_response(&id, &json!({ "code": code })),
            "{payload}"
        );
    }
    assert_eq!(service.bytes_received(), 0);
}
