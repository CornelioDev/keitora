// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance test for T-6.17, end to end: the extension's requests go
//! through the real native messaging host (`keitora-nmh.exe`) and the real
//! pipe `\\.\pipe\keitora` to a `keitora-service --console`. Test depth:
//! critical. The rules are in `acceptance_t6_17.rs`.
//!
//! - **E1** the extension lists the blocklists, adds a site to one and is told
//!   it changed; the desktop app sees the site; adding it again says it is
//!   already there; replacing the blocklist stays refused:
//!   `the_extension_adds_a_site_through_the_real_host_and_service`.
//!
//! It starts no session, so the service touches no browser and no policy.
//! Like `acceptance_t4_1.rs`, it needs `\\.\pipe\keitora` free and
//! `keitora-nmh.exe` built (`cargo build -p keitora-nmh`, which `cargo test
//! --workspace` does).

#![cfg(test)]
// The harness is for builds with debug assertions (T-2.9).
#![cfg(debug_assertions)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(
    dead_code,
    reason = "this file uses the console service and its client, not the dummy programs"
)]
mod harness;
#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses only part of the browser's side")]
mod native;

use std::path::Path;

use keitora_core::model::{SitePattern, Target};
use keitora_ipc::{Request, Response, ValidatedBlocklist};
use serde_json::{Value, json};

use self::harness::{
    Client, ConsoleService, Sandbox, WAIT, app_blocklist, block_on, dummy_name, one_at_a_time,
    wait_for_engine,
};
use self::native::Host;

/// Sends `payload` under `id`, as the extension does, and returns the payload
/// of its answer.
fn ask(host: &mut Host, id: &str, payload: &Value) -> Value {
    host.send(&json!({ "v": 1, "id": id, "kind": "request", "payload": payload }));
    host.response_to(id)["payload"].clone()
}

#[test]
fn the_extension_adds_a_site_through_the_real_host_and_service() {
    let _turn = one_at_a_time();
    let sandbox = Sandbox::new("acceptance_t6_17_service", "adds_a_site");
    block_on(async {
        let service = ConsoleService::start(&sandbox).await;
        wait_for_engine(WAIT).await;
        let mut client = Client::connect().await;
        let mut work = app_blocklist("work", "Work", &[&dummy_name("never-started")]);
        assert_eq!(
            client
                .call(Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(work.clone()).expect("a valid blocklist"),
                })
                .await,
            Response::Ok
        );
        let nmh =
            Path::new(env!("CARGO_BIN_EXE_keitora-service")).with_file_name("keitora-nmh.exe");
        let mut host = Host::spawn(&nmh, |_| {});
        let add = json!({ "type": "add_site", "blocklist_id": "work", "site": "news.example" });

        let subscribed = ask(&mut host, "ext-sub", &json!({ "type": "subscribe" }));
        assert_eq!(subscribed["type"], "subscribed");
        let lists = ask(
            &mut host,
            "ext-lists",
            &json!({ "type": "list_blocklists", "page": { "offset": 0, "limit": 100 } }),
        );
        assert_eq!(lists["items"][0]["name"], "Work", "{lists}");
        assert_eq!(
            ask(&mut host, "ext-add", &add),
            json!({ "type": "site_added", "already_blocked": false })
        );
        let event = host.next_event(WAIT).expect("the blocklist changed");
        assert_eq!(
            event["payload"],
            json!({ "type": "blocklist_changed", "id": "work" })
        );
        assert_eq!(
            ask(&mut host, "ext-again", &add),
            json!({ "type": "site_added", "already_blocked": true })
        );

        // What only the desktop app may do.
        let refused = ask(
            &mut host,
            "ext-replace",
            &json!({ "type": "upsert_blocklist", "blocklist": {
                "id": "work", "name": "Work", "color": "#336699",
                "targets": [], "exceptions": [], "block_during_breaks": false
            } }),
        );
        assert_eq!(refused["error"]["code"], "not_permitted", "{refused}");

        work.targets.push(Target::Site {
            pattern: SitePattern::new("news.example"),
        });
        match client
            .call(Request::GetBlocklist {
                id: "work".to_owned(),
            })
            .await
        {
            Response::Blocklist { blocklist } => assert_eq!(blocklist.into_blocklist(), work),
            other => panic!("GetBlocklist answered {other:?}"),
        }
        host.assert_stderr_clean(&["news.example"]);
        drop(client);
        service.stop();
    });
}
