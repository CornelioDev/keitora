// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.18, service part, end to end: which browsers the
//! warning before a session names, and that it names exactly what the
//! session then closes. Test depth: critical. The rest is in
//! `acceptance_t6_18.rs`.
//!
//! They run the real `keitora-service --console` with T-2.9's harness and
//! T-4.6's fake browsers, because only there do the browsers and the system
//! tools have the test's prefix instead of their real names. So they need
//! `\\.\pipe\keitora` free.
//!
//! # Criteria covered
//!
//! - **E1** while the blocklist has a website, the running browsers the
//!   extension can't run in (T-4.7) are listed after the apps, by their
//!   display name, or, when an app target blocks one, only as that target.
//!   Not the supported browsers, which get the extension's grace, nor the
//!   system tools (T-5.6). What is listed is what the session then closes:
//!   `the_unsupported_browsers_are_listed_after_the_apps_and_the_session_closes_what_was_listed`.
//! - **E2** with a blocklist of apps only, no browser is listed:
//!   `no_browser_is_listed_when_the_blocklist_has_no_website`.

#![cfg(test)]
// `--console` exists only in builds with debug assertions (T-2.1).
#![cfg(debug_assertions)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses only part of the browser's side")]
mod native;

#[path = "acceptance_t4_6/browsers.rs"]
#[expect(dead_code, reason = "this file uses part of the fake browsers")]
mod browsers;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::{Request, Response, Settings, ValidatedBlocklist};

use self::browsers::{
    block_events, browser_exe, grace_setting, service, settings, site_blocklist, start_session,
    wait_for_block_event,
};
use self::harness::{
    Client, Dummy, Sandbox, app_blocklist, block_on, browser_prefix, dummy_name, file_name,
    one_at_a_time,
};

/// The name of this suite's folder under Cargo's temporary folder.
const SUITE: &str = "acceptance_t6_18_service";

/// The development setting that renames the system tools (T-5.6).
const TOOL_PREFIX_ENV: &str = "KEITORA_DEV_SYSTEM_TOOL_EXE_PREFIX";

/// A grace no test reaches: Chrome without its extension keeps running.
const LONG_GRACE: Duration = Duration::from_secs(120);

/// An app target named `name`, matched by the file name of `program`.
fn app(name: &str, program: &Path) -> Target {
    Target::App {
        name: name.to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some(file_name(program)),
            ..AppIdentifiers::default()
        },
    }
}

/// Stores `blocklist` and asks what a session with it would close.
async fn apps_to_close(client: &mut Client, blocklist: &Blocklist) -> Vec<String> {
    let validated = ValidatedBlocklist::new(blocklist.clone()).expect("a valid blocklist");
    assert_eq!(
        client
            .call(Request::UpsertBlocklist {
                blocklist: validated
            })
            .await,
        Response::Ok
    );
    match client
        .call(Request::ListAppsToClose {
            blocklist_id: blocklist.id.clone(),
        })
        .await
    {
        Response::AppsToClose { names } => names,
        other => panic!("list_apps_to_close answered {other:?}"),
    }
}

#[test]
fn the_unsupported_browsers_are_listed_after_the_apps_and_the_session_closes_what_was_listed() {
    let _turn = one_at_a_time();
    let sandbox = Sandbox::new(SUITE, "browsers");
    block_on(async {
        let _service = service(
            &sandbox,
            &settings(&[
                grace_setting(LONG_GRACE),
                (TOOL_PREFIX_ENV, browser_prefix()),
            ]),
        )
        .await;
        let mut client = Client::connect().await;
        assert_eq!(
            client
                .call(Request::UpdateSettings {
                    settings: Settings {
                        default_preset: PomodoroPreset::default(),
                        block_system_tools: true,
                    },
                })
                .await,
            Response::Ok
        );

        let game = sandbox.dummy(&dummy_name("t618-game"));
        let vivaldi = browser_exe(&sandbox, "vivaldi.exe");
        let firefox = browser_exe(&sandbox, "firefox.exe");
        let mut blocklist = site_blocklist();
        blocklist.targets.push(app("My game", &game));
        blocklist.targets.push(app("My browser", &vivaldi));
        let _closed = [&firefox, &firefox, &vivaldi, &game].map(|path| Dummy::launch(path));
        let mut chrome = Dummy::launch(&browser_exe(&sandbox, "chrome.exe"));
        let _task_manager = Dummy::launch(&browser_exe(&sandbox, "taskmgr.exe"));

        let names = apps_to_close(&mut client, &blocklist).await;
        assert_eq!(names, ["My game", "My browser", "Mozilla Firefox"]);

        start_session(&mut client, blocklist, LockKind::None).await;
        for name in &names {
            wait_for_block_event(&mut client, name).await;
        }
        chrome.assert_left_running("Chrome gets the extension's grace");
        let closed: BTreeSet<String> = block_events(&mut client)
            .await
            .into_iter()
            .map(|event| event.target)
            .collect();
        assert_eq!(
            closed,
            names.into_iter().collect::<BTreeSet<String>>(),
            "the session closed exactly what the warning named"
        );
    });
}

#[test]
fn no_browser_is_listed_when_the_blocklist_has_no_website() {
    let _turn = one_at_a_time();
    let sandbox = Sandbox::new(SUITE, "apps_only");
    block_on(async {
        let _service = service(&sandbox, &settings(&[])).await;
        let mut client = Client::connect().await;
        let _firefox = Dummy::launch(&browser_exe(&sandbox, "firefox.exe"));

        let blocklist = app_blocklist("apps", "Apps", &[&dummy_name("t618-never")]);
        assert_eq!(
            apps_to_close(&mut client, &blocklist).await,
            Vec::<String>::new()
        );
    });
}
