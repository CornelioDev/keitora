// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.6, desktop app's IPC client: the app reads each
//! browser's extension status from the service and passes on its changes,
//! for the sidebar and the Settings page
//! (`apps/desktop/tests/acceptance/t4-6-extension-status.spec.ts`). Test
//! depth: critical for the command (docs/workflow.md: Tauri commands),
//! standard for the screens.
//!
//! # Criteria covered
//!
//! - **D1** A command `get_extension_status`, with no argument, sends
//!   `GetExtensionStatus` and resolves with what the response carries: the
//!   list `browsers`, as `[{ "browser", "status" }, …]`
//!   (keitora-ipc's `BrowserStatus`), like `get_state` resolves with the
//!   state:
//!   `get_extension_status_resolves_with_each_browser_s_status`.
//! - **D2** `extension_status_changed` reaches the frontend as the
//!   `service-event` `{ "type": "extension_status_changed", "browsers": … }`,
//!   like every service event (T-3.1, AC-5):
//!   `extension_status_changed_reaches_the_frontend_with_its_flat_payload`.
//! - **D3** The app has no command that reports for a browser: only the
//!   extension's host may (`report_extension`), and the service refuses it
//!   from the app anyway:
//!   `the_app_has_no_command_that_reports_for_a_browser`.
//!
//! The commands run on Tauri's mock runtime (`acceptance_desktop/mock_app.rs`,
//! which gains `MockApp::start_listening` here), against the fake service of
//! `keitora-nmh`'s acceptance tests (`acceptance_nmh/fake_service.rs`): a
//! pipe of this test process that answers as each test says. `bindings.ts`
//! gains `getExtensionStatus` (`acceptance_t3_1.rs` checks it is current).

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file uses part of the mock app")]
mod mock_app;

#[path = "../../../../crates/keitora-nmh/tests/acceptance_nmh/fake_service.rs"]
#[expect(dead_code, reason = "this file uses part of the fake service")]
mod fake_service;

use std::time::{Duration, Instant};

use keitora_desktop_lib::{ClientConfig, SERVICE_EVENT, ServerIdentity, configure};
use keitora_ipc::{
    Browser, BrowserStatus, Envelope, Event, ExtensionState, Message, MessageId, Request, Response,
    decode, encode,
};
use serde_json::{Value, json};
use tauri::Builder;
use tauri::test::{MockRuntime, mock_builder};

use self::fake_service::{FakeService, default_answer, unique_pipe_name};
use self::mock_app::{MockApp, WAIT};

/// The app as `run()` builds it, trusting a server of this user: the fake.
fn trusting(pipe: &str) -> Builder<MockRuntime> {
    configure(
        mock_builder(),
        ClientConfig::new(pipe.to_owned(), ServerIdentity::CurrentUser),
    )
}

fn browsers() -> Vec<BrowserStatus> {
    vec![
        BrowserStatus {
            browser: Browser::Chrome,
            status: ExtensionState::Active,
        },
        BrowserStatus {
            browser: Browser::Edge,
            status: ExtensionState::NoSiteAccess,
        },
    ]
}

fn browsers_json() -> Value {
    json!([
        { "browser": "chrome", "status": "active" },
        { "browser": "edge", "status": "no_site_access" }
    ])
}

fn line(envelope: &Envelope) -> Vec<u8> {
    encode(envelope).expect("encodes")
}

/// The requests the fake service received, in order.
fn requests(service: &FakeService) -> Vec<Request> {
    service
        .frames()
        .iter()
        .filter_map(|frame| match decode(frame).ok()?.message() {
            Message::Request(request) => Some(request.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn get_extension_status_resolves_with_each_browser_s_status() {
    let pipe = unique_pipe_name("t46-desktop-status");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request.message() {
        Message::Request(Request::GetExtensionStatus) => vec![line(&Envelope::new(
            request.id().clone(),
            Message::Response(Response::ExtensionStatus {
                browsers: browsers(),
            }),
        ))],
        _ => default_answer(request),
    });
    let app = MockApp::start(trusting(&pipe));

    assert_eq!(
        app.invoke("get_extension_status", json!({})),
        Ok(browsers_json())
    );
    assert!(
        requests(&service).contains(&Request::GetExtensionStatus),
        "the command asked the service"
    );
}

#[test]
fn extension_status_changed_reaches_the_frontend_with_its_flat_payload() {
    let pipe = unique_pipe_name("t46-desktop-event");
    let service = FakeService::start(&pipe);
    // The event follows the subscription on its own connection.
    service.answer_with(|request| {
        let mut lines = default_answer(request);
        if matches!(request.message(), Message::Request(Request::Subscribe)) {
            lines.push(line(&Envelope::new(
                MessageId::new("t46-ev-1").expect("a valid id"),
                Message::Event(Event::ExtensionStatusChanged {
                    browsers: browsers(),
                }),
            )));
        }
        lines
    });

    let (_app, events) = MockApp::start_listening(trusting(&pipe), SERVICE_EVENT);

    let start = Instant::now();
    let mut seen = Vec::new();
    loop {
        let left = WAIT.saturating_sub(start.elapsed());
        let payload = events.recv_timeout(left).unwrap_or_else(|_| {
            panic!("no extension_status_changed reached the frontend; events seen: {seen:?}")
        });
        if payload["type"] == "extension_status_changed" {
            assert_eq!(
                payload,
                json!({ "type": "extension_status_changed", "browsers": browsers_json() })
            );
            break;
        }
        seen.push(payload);
    }
}

#[test]
fn the_app_has_no_command_that_reports_for_a_browser() {
    let pipe = unique_pipe_name("t46-desktop-no-report");
    let service = FakeService::start(&pipe);
    let app = MockApp::start(trusting(&pipe));

    for command in ["report_extension", "set_extension_status"] {
        assert!(
            app.invoke(command, json!({ "siteAccess": true, "site_access": true }))
                .is_err(),
            "there should be no `{command}` command"
        );
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !requests(&service)
            .iter()
            .any(|request| matches!(request, Request::ReportExtension { .. })),
        "no report reached the service"
    );
}
