// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.18, desktop app's IPC client: the interface
//! asks the service which open programs a session would close, to warn the
//! user before it starts (`apps/desktop/tests/acceptance/t6-18-close-warning.spec.ts`).
//! Test depth: critical for the command (docs/workflow.md: Tauri commands).
//!
//! # Criteria covered
//!
//! - **D1** a command `list_apps_to_close`, with the argument `blocklistId`,
//!   sends one `ListAppsToClose` and resolves with the names, as an array of
//!   texts in the service's order:
//!   `list_apps_to_close_resolves_with_the_names_the_service_answers`.
//! - **D2** the service's error reaches the interface unchanged, so that it
//!   can start the session without the warning:
//!   `an_error_of_the_service_reaches_the_interface_unchanged`.
//! - **D3** an id that isn't one is refused by the app, and nothing is sent:
//!   `an_invalid_id_is_refused_without_asking_the_service`.
//!
//! No new capability: `t3-1-permissions.spec.ts` checks the list. That
//! `bindings.ts` is current, with `listAppsToClose`, is checked by
//! `acceptance_t3_1.rs` and `t3-1-bindings.spec.ts`.
//!
//! The commands run on Tauri's mock runtime (`acceptance_desktop/mock_app.rs`),
//! against the fake service of `keitora-nmh`'s acceptance tests
//! (`acceptance_nmh/fake_service.rs`): a pipe of this test process.

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file uses part of the mock app")]
mod mock_app;

#[path = "../../../../crates/keitora-nmh/tests/acceptance_nmh/fake_service.rs"]
#[expect(dead_code, reason = "this file uses part of the fake service")]
mod fake_service;

use keitora_desktop_lib::{ClientConfig, ServerIdentity, configure};
use keitora_ipc::{Envelope, Message, ProtocolError, Request, Response, decode, encode};
use serde_json::{Value, json};
use tauri::test::mock_builder;

use self::fake_service::{FakeService, default_answer, unique_pipe_name};
use self::mock_app::MockApp;

/// A fake service that answers `ListAppsToClose` with `answer`, and the app
/// connected to it.
fn app_with(test: &str, answer: Response) -> (FakeService, MockApp) {
    let pipe = unique_pipe_name(test);
    let service = FakeService::start(&pipe);
    service.answer_with(move |request| match request.message() {
        Message::Request(Request::ListAppsToClose { .. }) => {
            let response = Envelope::new(request.id().clone(), Message::Response(answer.clone()));
            vec![encode(&response).expect("encodes")]
        }
        _ => default_answer(request),
    });
    let app = MockApp::start(configure(
        mock_builder(),
        ClientConfig::new(pipe, ServerIdentity::CurrentUser),
    ));
    (service, app)
}

/// The ids of the blocklists the app asked about, in order.
fn asked(service: &FakeService) -> Vec<String> {
    service
        .frames()
        .iter()
        .filter_map(|frame| match decode(frame).ok()?.message() {
            Message::Request(Request::ListAppsToClose { blocklist_id }) => {
                Some(blocklist_id.clone())
            }
            _ => None,
        })
        .collect()
}

fn ask(app: &MockApp, blocklist_id: &str) -> Result<Value, Value> {
    app.invoke("list_apps_to_close", json!({ "blocklistId": blocklist_id }))
}

#[test]
fn list_apps_to_close_resolves_with_the_names_the_service_answers() {
    let (service, app) = app_with(
        "t618-names",
        Response::AppsToClose {
            names: vec!["Zoom".to_owned(), "Editor de Ñandú".to_owned()],
        },
    );

    assert_eq!(ask(&app, "work"), Ok(json!(["Zoom", "Editor de Ñandú"])));
    assert_eq!(asked(&service), ["work"], "one request, with the id");
}

#[test]
fn an_error_of_the_service_reaches_the_interface_unchanged() {
    for (error, code) in [
        (ProtocolError::Internal, "internal"),
        (ProtocolError::NotFound, "not_found"),
    ] {
        let (_service, app) = app_with("t618-error", Response::Error { error });
        assert_eq!(ask(&app, "work"), Err(json!({ "code": code })));
    }
}

#[test]
fn an_invalid_id_is_refused_without_asking_the_service() {
    let (service, app) = app_with("t618-invalid", Response::AppsToClose { names: Vec::new() });

    let refused = ask(&app, "../work").expect_err("not an id");
    assert_eq!(refused["code"], "validation", "{refused}");
    assert_eq!(refused["field"], "blocklist_id", "{refused}");
    assert_eq!(ask(&app, "work"), Ok(json!([])), "a valid id is asked");
    assert_eq!(asked(&service), ["work"], "the invalid id was never sent");
}
