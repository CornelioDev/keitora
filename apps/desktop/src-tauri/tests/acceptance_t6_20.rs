// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.20, Rust part: the command that opens the
//! releases page from the notice of a new version. Test depth: critical (a
//! Tauri command). The notice, the request and the setting are tested in
//! `apps/desktop/tests/acceptance/t6-20-update-notice.spec.ts`, and the CSP
//! and the capability in `t3-1-permissions.spec.ts`.
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// What `configure` does, with `open` instead of the user's browser behind
//! /// the command `open_releases_page`.
//! pub fn configure_with_releases_page<R: Runtime>(
//!     builder: Builder<R>,
//!     config: ClientConfig,
//!     open: impl Fn(&str) + Send + Sync + 'static,
//! ) -> Builder<R>;
//! ```
//!
//! and the Tauri command `open_releases_page`, with no argument, which
//! resolves with `null`. These tests never open a browser.
//!
//! # Criteria covered
//!
//! - **R1** the app offers to open the releases page, at a fixed address:
//!   - `open_releases_page_opens_the_fixed_address_and_needs_no_service`
//! - **R2** nothing from the interface, and so nothing from GitHub's answer,
//!   is used as an address:
//!   - `open_releases_page_ignores_any_address_it_is_given`
//! - **R3** the page opens only when asked:
//!   - `nothing_is_opened_when_the_app_starts`
//!
//! That the real app registers the command is checked through the committed
//! bindings (`acceptance_t3_1.rs`, `t3-1-bindings.spec.ts`).

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file uses part of the mock app")]
mod mock_app;

use std::sync::mpsc;
use std::time::Duration;

use keitora_desktop_lib::{ClientConfig, ServerIdentity, configure_with_releases_page};
use serde_json::{Value, json};
use tauri::test::mock_builder;

use self::mock_app::{MockApp, WAIT, unused_pipe_name};

const RELEASES_PAGE: &str = "https://github.com/CornelioDev/keitora/releases";

/// How long to wait for an opening that must not happen.
const QUIET: Duration = Duration::from_millis(300);

/// The app with no service, and every address it opens.
fn app(test: &str) -> (MockApp, mpsc::Receiver<String>) {
    let (sender, opened) = mpsc::channel();
    let config = ClientConfig::new(unused_pipe_name(test), ServerIdentity::CurrentUser);
    let app = MockApp::start(configure_with_releases_page(
        mock_builder(),
        config,
        move |address: &str| {
            let _ = sender.send(address.to_owned());
        },
    ));
    (app, opened)
}

/// The addresses opened by one call of the command.
fn opened_by(app: &MockApp, opened: &mpsc::Receiver<String>, args: Value) -> Vec<String> {
    let answer = app.invoke("open_releases_page", args);
    assert_eq!(answer, Ok(Value::Null));
    let first = opened.recv_timeout(WAIT).expect("the page is opened");
    let mut all = vec![first];
    while let Ok(more) = opened.recv_timeout(QUIET) {
        all.push(more);
    }
    all
}

#[test]
fn open_releases_page_opens_the_fixed_address_and_needs_no_service() {
    let (app, opened) = app("fixed");

    assert_eq!(opened_by(&app, &opened, json!({})), [RELEASES_PAGE]);
    assert_eq!(opened_by(&app, &opened, json!({})), [RELEASES_PAGE]);
}

#[test]
fn open_releases_page_ignores_any_address_it_is_given() {
    let (app, opened) = app("ignored");
    let args = json!({
        "url": "https://evil.example/",
        "address": "file:///C:/Windows/System32/cmd.exe",
        "path": "calc.exe",
        "tag": "../../../evil",
    });

    assert_eq!(opened_by(&app, &opened, args), [RELEASES_PAGE]);
}

#[test]
fn nothing_is_opened_when_the_app_starts() {
    let (_app, opened) = app("quiet");

    assert_eq!(opened.recv_timeout(QUIET).ok(), None);
}
