// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance test for T-6.18, native messaging host part: the browser's
//! extension can't ask which open programs a session would close
//! (`list_apps_to_close`); only the desktop app may. Test depth: critical.
//!
//! # Criterion covered
//!
//! - **N1** the host answers the request `not_permitted` under its id, the
//!   service never sees it, and the stream goes on:
//!   `list_apps_to_close_is_answered_not_permitted_and_never_reaches_the_service`.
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

use serde_json::json;

use self::fake_service::{FakeService, unique_pipe_name};
use self::native::{Host, PIPE_ENV};

#[test]
fn list_apps_to_close_is_answered_not_permitted_and_never_reaches_the_service() {
    let pipe = unique_pipe_name("t618-apps");
    let service = FakeService::start(&pipe);
    let mut host = Host::spawn(Path::new(env!("CARGO_BIN_EXE_keitora-nmh")), |command| {
        command.env(PIPE_ENV, &pipe);
    });

    host.send(&json!({
        "v": 1, "id": "ext-apps", "kind": "request",
        "payload": { "type": "list_apps_to_close", "blocklist_id": "work" }
    }));
    assert_eq!(
        host.response_to("ext-apps"),
        json!({
            "v": 1, "id": "ext-apps", "kind": "response",
            "payload": { "type": "error", "error": { "code": "not_permitted" } }
        })
    );
    assert_eq!(service.bytes_received(), 0, "the service never saw it");

    host.send(&json!({
        "v": 1, "id": "ext-after", "kind": "request",
        "payload": { "type": "get_state" }
    }));
    assert_eq!(
        host.response_to("ext-after")["payload"]["type"],
        "state",
        "a request after the refusal is forwarded"
    );
    host.assert_stderr_clean(&[]);
}
