// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance test for T-4.1, end to end: the native messaging host
//! (`keitora-nmh.exe`) bridges a browser extension and a real
//! `keitora-service --console`, over the real pipe `\\.\pipe\keitora`. The
//! host's own criteria are tested against a fake service in
//! `crates/keitora-nmh/tests/acceptance_t4_1.rs`, which lists them; this
//! file proves the bridge works with the real thing.
//!
//! - **E2E** A debug build of the host, with no override, connects to
//!   `\\.\pipe\keitora` served by the developer's own `--console` service:
//!   `get_state`, `get_blocklist` and `subscribe` reach the service and
//!   their answers and events reach the browser as native messages; a
//!   request the host refuses (`start_session`, `list_installed_apps`) is
//!   answered `not_permitted` and changes nothing in the service; stdin
//!   closing ends the host with 0, and the service stopping ends it
//!   non-zero.
//!   - `the_host_bridges_the_extension_and_the_real_service`
//!
//! It uses T-2.9's harness for the service and `keitora-nmh`'s
//! `acceptance_nmh/native.rs` for the browser's side. The host's binary is
//! found next to the service's, in the same target folder: `cargo test
//! --workspace` builds both. Run alone, build it first:
//! `cargo build -p keitora-nmh` then
//! `cargo test -p keitora-service --test acceptance_t4_1`. It needs
//! `\\.\pipe\keitora` free (CONTRIBUTING.md, "End-to-end tests of the
//! service").

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(
    dead_code,
    reason = "this file uses the console service and its client, not the dummy programs"
)]
mod harness;

#[cfg(debug_assertions)]
#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses only part of the browser's side")]
mod native;

#[cfg(debug_assertions)]
use std::path::PathBuf;

#[cfg(debug_assertions)]
use keitora_core::engine::{LockKind, PomodoroPreset};
#[cfg(debug_assertions)]
use keitora_ipc::{Phase, Request, Response, SessionState, ValidatedBlocklist};
#[cfg(debug_assertions)]
use serde_json::{Value, json};

#[cfg(debug_assertions)]
use self::harness::{
    Client, ConsoleService, Sandbox, WAIT, app_blocklist, block_on, dummy_name, one_at_a_time,
    wait_for_engine,
};
#[cfg(debug_assertions)]
use self::native::{EXIT_LIMIT, Host};

/// The name of this suite's folder under Cargo's temporary folder.
#[cfg(debug_assertions)]
const SUITE: &str = "acceptance_t4_1";

/// `keitora-nmh.exe`, next to the service's binary.
#[cfg(debug_assertions)]
fn host_binary() -> PathBuf {
    std::path::Path::new(env!("CARGO_BIN_EXE_keitora-service")).with_file_name("keitora-nmh.exe")
}

#[cfg(debug_assertions)]
fn request(id: &str, payload: Value) -> Value {
    json!({ "v": 1, "id": id, "kind": "request", "payload": payload })
}

#[cfg(debug_assertions)]
fn not_permitted(id: &str) -> Value {
    json!({
        "v": 1, "id": id, "kind": "response",
        "payload": { "type": "error", "error": { "code": "not_permitted" } }
    })
}

#[cfg(debug_assertions)]
async fn state_of(client: &mut Client) -> SessionState {
    match client.call(Request::GetState).await {
        Response::State { state } => state,
        other => panic!("GetState answered {other:?}"),
    }
}

#[cfg(debug_assertions)]
#[test]
fn the_host_bridges_the_extension_and_the_real_service() {
    let _turn = one_at_a_time();
    let sandbox = Sandbox::new(SUITE, "bridge");
    block_on(async {
        let service = ConsoleService::start(&sandbox).await;
        wait_for_engine(WAIT).await;
        let mut client = Client::connect().await;
        let never = dummy_name("never-started");
        let work = ValidatedBlocklist::new(app_blocklist("work", "Work", &[&never]))
            .expect("a valid blocklist");
        assert_eq!(
            client
                .call(Request::UpsertBlocklist { blocklist: work })
                .await,
            Response::Ok
        );

        let mut host = Host::spawn(&host_binary(), |_| {});

        host.send(&request("ext-state", json!({ "type": "get_state" })));
        let state = host.response_to("ext-state");
        assert_eq!(state["payload"]["type"], "state", "{state}");
        assert_eq!(state["payload"]["state"]["phase"], "idle", "{state}");

        host.send(&request(
            "ext-list",
            json!({ "type": "get_blocklist", "id": "work" }),
        ));
        let list = host.response_to("ext-list");
        assert_eq!(list["payload"]["type"], "blocklist", "{list}");
        assert_eq!(list["payload"]["blocklist"]["id"], "work", "{list}");

        host.send(&request("ext-sub", json!({ "type": "subscribe" })));
        assert_eq!(host.response_to("ext-sub")["payload"]["type"], "subscribed");

        // Refused by the host: the service never sees them.
        host.send(&request(
            "ext-start",
            json!({
                "type": "start_session",
                "blocklist_id": "work",
                "preset": { "focus_min": 25, "short_break_min": 5, "long_break_min": 15, "cycles": 4 },
                "lock": { "kind": "none" }
            }),
        ));
        assert_eq!(host.response_to("ext-start"), not_permitted("ext-start"));
        host.send(&request(
            "ext-apps",
            json!({ "type": "list_installed_apps", "page": { "offset": 0, "limit": 100 } }),
        ));
        assert_eq!(host.response_to("ext-apps"), not_permitted("ext-apps"));
        assert_eq!(
            state_of(&mut client).await.phase,
            Phase::Idle,
            "the refused start never reached the service"
        );

        // The service's events reach the browser.
        assert_eq!(
            client
                .call(Request::StartSession {
                    blocklist_id: "work".to_owned(),
                    preset: PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset"),
                    lock: LockKind::None,
                })
                .await,
            Response::Ok
        );
        let mut seen = Vec::new();
        loop {
            let event = host
                .next_event(WAIT)
                .unwrap_or_else(|| panic!("no state_changed to focus; events seen: {seen:?}"));
            let focus = event["payload"]["type"] == "state_changed"
                && event["payload"]["state"]["phase"] == "focus";
            seen.push(event);
            if focus {
                break;
            }
        }

        // The browser disconnects.
        host.close_stdin();
        let status = host.wait_exit(EXIT_LIMIT, "stdin closed");
        assert!(status.success(), "the host exits 0, not {status}");
        host.assert_stderr_clean(&["ext-state", "ext-list", "ext-sub", "ext-start", "ext-apps"]);

        // The service stops under a subscribed host.
        let mut second = Host::spawn(&host_binary(), |_| {});
        second.send(&request("ext-sub-2", json!({ "type": "subscribe" })));
        assert_eq!(
            second.response_to("ext-sub-2")["payload"]["type"],
            "subscribed"
        );
        drop(client);
        service.stop();
        let status = second.wait_exit(EXIT_LIMIT, "the service stopped");
        assert!(!status.success(), "the host exits non-zero, not {status}");
        second.assert_stderr_clean(&[]);
    });
}
