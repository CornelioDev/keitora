// SPDX-License-Identifier: MIT OR Apache-2.0

//! The desktop app on Tauri's mock runtime, with its main window, and a way
//! to invoke its commands as the interface does. Taken from the `TestApp`
//! of `acceptance_t3_1.rs` and `acceptance_t3_11.rs`, without the fake
//! service: those files keep their own copies (docs/workflow.md, "Shared
//! harnesses"), and later desktop acceptance tests include this module
//! instead of copying it again.
//!
//! # Reuse
//!
//! An integration test of `keitora-desktop` includes it with
//!
//! ```text
//! #[path = "acceptance_desktop/mock_app.rs"]
//! mod mock_app;
//! ```
//!
//! right after `#![cfg(test)]`. A file that doesn't use every item silences
//! `dead_code` on that declaration with `#[expect(dead_code, reason = "…")]`.
//!
//! This file is under `tests/acceptance_desktop/`, so it is an acceptance
//! test (`**/tests/acceptance*`): only the QA engineer changes it, in a
//! `test(` commit of its own.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use keitora_desktop_lib::{ClientConfig, ServerIdentity, configure};
use serde_json::Value;
use tauri::Listener as _;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, AppHandle, Builder, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

/// How long a command gets to settle.
pub(crate) const WAIT: Duration = Duration::from_secs(20);

/// A pipe name no server listens on, unique to this process and `test`.
pub(crate) fn unused_pipe_name(test: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        r"\\.\pipe\keitora-mock-app-{}-{test}-{n}",
        std::process::id()
    )
}

/// The app on the mock runtime, with its main window open.
pub(crate) struct MockApp {
    /// Kept alive for the whole test: dropping it would end the app.
    app: App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
}

impl MockApp {
    /// Builds `builder` on the mock runtime and runs its setup, as the real
    /// event loop does when it starts, then opens the main window.
    pub(crate) fn start(builder: Builder<MockRuntime>) -> Self {
        let app = builder
            .build(mock_context(noop_assets()))
            .expect("the app builds");
        Self::run_setup(app)
    }

    /// Like [`MockApp::start`], listening to the app's event `event` before
    /// its setup runs, so that nothing emitted from then on is missed: the
    /// receiver gets each one's payload, as JSON.
    pub(crate) fn start_listening(
        builder: Builder<MockRuntime>,
        event: &str,
    ) -> (Self, mpsc::Receiver<Value>) {
        let app = builder
            .build(mock_context(noop_assets()))
            .expect("the app builds");
        let (sender, payloads) = mpsc::channel();
        app.listen_any(event.to_owned(), move |emitted| {
            let payload: Value =
                serde_json::from_str(emitted.payload()).expect("an event's payload is JSON");
            let _ = sender.send(payload);
        });
        (Self::run_setup(app), payloads)
    }

    fn run_setup(mut app: App<MockRuntime>) -> Self {
        #[expect(
            deprecated,
            reason = "the mock runtime's only way to run the app's setup without blocking"
        )]
        app.run_iteration(|_, _| {});
        let webview = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
            .build()
            .expect("the main window builds");
        Self { app, webview }
    }

    /// The app as `run()` builds it, with no service running: its pipe,
    /// named after `test`, has no server, so nothing can reach a service.
    pub(crate) fn without_service(test: &str) -> Self {
        let config = ClientConfig::new(unused_pipe_name(test), ServerIdentity::CurrentUser);
        Self::start(configure(mock_builder(), config))
    }

    pub(crate) fn handle(&self) -> &AppHandle<MockRuntime> {
        self.app.handle()
    }

    /// Invokes `command` with `args` as the interface does, and returns
    /// what it resolved or rejected with.
    pub(crate) fn invoke(&self, command: &str, args: Value) -> Result<Value, Value> {
        let webview = self.webview.clone();
        let request = InvokeRequest {
            cmd: command.to_owned(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "http://tauri.localhost".parse().expect("the URL parses"),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_owned(),
        };
        let (sender, answer) = mpsc::channel();
        thread::spawn(move || {
            let response = get_ipc_response(&webview, request)
                .map(|body| body.deserialize::<Value>().expect("a command answers JSON"));
            let _ = sender.send(response);
        });
        answer
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("the command `{command}` didn't settle within {WAIT:?}"))
    }
}
