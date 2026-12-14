// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.4a, desktop client part: the session state the
//! frontend receives, from `get_state` and from the `service-event`
//! `state_changed`, carries the three fields `keitora-ipc`'s `SessionState`
//! gained: `preset`, `started_at_unix_ms` and `session_remaining_ms`. The
//! protocol part is in `crates/keitora-ipc/tests/acceptance_t3_4a.rs`, what
//! the service puts in them in `crates/keitora-service/tests/`, and the
//! generated TypeScript types in
//! `apps/desktop/tests/acceptance/t3-4a-session-state.spec.ts`.
//!
//! # What these tests expect
//!
//! No new command and no new public item: the `wire` module's mirror of
//! `SessionState` gains the three fields, with the protocol's names and JSON
//! (`preset` as the preset object, both times as whole milliseconds, each
//! `null` when the service has none), and the committed bindings are
//! generated again (T-3.1's `committed_bindings_are_what_the_rust_code_generates`
//! keeps checking they aren't stale). The client still decodes everything
//! with `keitora-ipc` first, so a state from a service built before T-3.4a,
//! without the new fields, reaches the frontend with them `null`: the
//! frontend always gets every field, never an absent one.
//!
//! The fake service here is a reduced copy of T-3.1's: a pipe of its own per
//! test, served by this process, that answers `GetState` with a frame the
//! test chooses and sends the test's events right after `Subscribed`.
//!
//! # Criteria covered
//!
//! - **D1** `get_state` resolves with the new fields as the service reports
//!   them, next to the old ones, unchanged (round trip through
//!   `keitora-ipc` and the `wire` mirror):
//!   `get_state_resolves_with_the_session_s_preset_start_and_session_remaining`.
//! - **D2** they are `null`, present, when the service reports none (idle):
//!   `get_state_resolves_with_null_new_fields_when_idle`.
//! - **D3** a state from an older service, without them, reaches the
//!   frontend with them `null`:
//!   `a_state_without_the_new_fields_reaches_the_frontend_with_them_null`.
//! - **D4** `state_changed` re-emits them in the same shape:
//!   `state_changed_reaches_the_frontend_with_the_new_fields`.

#![cfg(test)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_desktop_lib::{ClientConfig, SERVICE_EVENT, ServerIdentity, configure};
use keitora_ipc::{
    Envelope, Event, FrameReader, Message, MessageId, Phase, Request, Response, SessionState,
    decode, encode,
};
use serde_json::{Value, json};
use tauri::Listener as _;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::oneshot;

/// How long a test waits for something that should happen.
const WAIT: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A strict session in the focus of its second cycle of four, with 20
/// minutes of the focus left, started on 2027-01-15T08:00:00Z: then a short
/// break, a focus, a short break, a focus and the long break (75 minutes).
fn session_state() -> SessionState {
    SessionState {
        phase: Phase::Focus,
        cycle: 2,
        remaining_ms: 1_200_000,
        paused: false,
        lock: Some(LockKind::UntilTimerEnds),
        blocklist_id: Some("work".to_owned()),
        preset: Some(PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset")),
        started_at_unix_ms: Some(1_800_000_000_000),
        session_remaining_ms: Some(5_700_000),
    }
}

/// `session_state()` as the frontend receives it.
fn session_state_json() -> Value {
    json!({
        "phase": "focus",
        "cycle": 2,
        "remaining_ms": 1_200_000,
        "paused": false,
        "lock": { "kind": "until_timer_ends" },
        "blocklist_id": "work",
        "preset": {
            "focus_min": 25,
            "short_break_min": 5,
            "long_break_min": 15,
            "cycles": 4
        },
        "started_at_unix_ms": 1_800_000_000_000_u64,
        "session_remaining_ms": 5_700_000
    })
}

/// The state of a service with no session.
fn idle_state() -> SessionState {
    SessionState {
        phase: Phase::Idle,
        cycle: 0,
        remaining_ms: 0,
        paused: false,
        lock: None,
        blocklist_id: None,
        preset: None,
        started_at_unix_ms: None,
        session_remaining_ms: None,
    }
}

/// `idle_state()` as the frontend receives it: every field present.
fn idle_state_json() -> Value {
    json!({
        "phase": "idle",
        "cycle": 0,
        "remaining_ms": 0,
        "paused": false,
        "lock": null,
        "blocklist_id": null,
        "preset": null,
        "started_at_unix_ms": null,
        "session_remaining_ms": null
    })
}

/// The JSON of `envelope`'s payload, as `keitora-ipc` writes it.
fn payload_of(envelope: &Envelope) -> String {
    let line = encode(envelope).expect("encodes");
    let frame: Value = serde_json::from_slice(&line).expect("a frame is JSON");
    frame["payload"].to_string()
}

/// The payload of a `State` response carrying `state`.
fn state_payload(state: SessionState) -> String {
    payload_of(&Envelope::new(
        MessageId::new("fixture").expect("a valid id"),
        Message::Response(Response::State { state }),
    ))
}

/// The payload of a `StateChanged` event carrying `state`.
fn state_changed_payload(state: SessionState) -> String {
    payload_of(&Envelope::new(
        MessageId::new("fixture").expect("a valid id"),
        Message::Event(Event::StateChanged { state }),
    ))
}

/// A frame written by hand around `payload`, raw JSON.
fn raw_line(id: &str, kind: &str, payload: &str) -> Vec<u8> {
    let id = serde_json::to_string(id).expect("a string serializes");
    format!("{{\"v\":1,\"id\":{id},\"kind\":\"{kind}\",\"payload\":{payload}}}\n").into_bytes()
}

fn unique_pipe_name(test: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\keitora-t3-4a-{}-{test}-{n}", std::process::id())
}

// ---------------------------------------------------------------------------
// The app under test, on Tauri's mock runtime (as in acceptance_t3_1.rs)
// ---------------------------------------------------------------------------

struct TestApp {
    /// Kept alive for the whole test: dropping it would end the app.
    _app: App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
    events: Receiver<Value>,
}

impl TestApp {
    /// The app as `run()` builds it, on the mock runtime, started, trusting
    /// a server run by the same user: the fake service.
    fn trusting(pipe: &str) -> Self {
        let config = ClientConfig::new(pipe.to_owned(), ServerIdentity::CurrentUser);
        let mut app = configure(mock_builder(), config)
            .build(mock_context(noop_assets()))
            .expect("the app builds");
        let (sender, events) = mpsc::channel();
        app.listen_any(SERVICE_EVENT, move |event| {
            let payload: Value =
                serde_json::from_str(event.payload()).expect("a service-event payload is JSON");
            let _ = sender.send(payload);
        });
        #[expect(
            deprecated,
            reason = "the mock runtime's only way to run the app's setup without blocking"
        )]
        app.run_iteration(|_, _| {});
        let webview = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
            .build()
            .expect("the main window builds");
        Self {
            _app: app,
            webview,
            events,
        }
    }

    /// Invokes `command` as the frontend does.
    fn invoke(&self, command: &str, args: Value) -> Result<Value, Value> {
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

    fn next_event(&self) -> Value {
        self.events.recv_timeout(WAIT).unwrap_or_else(|_| {
            panic!("no `{SERVICE_EVENT}` event reached the frontend within {WAIT:?}")
        })
    }
}

// ---------------------------------------------------------------------------
// The fake service
// ---------------------------------------------------------------------------

/// What the fake service sends.
struct Script {
    /// The payload of its answer to `GetState`, raw JSON.
    state: String,
    /// The payloads of the events it sends after `Subscribed`, raw JSON.
    events: Vec<String>,
}

/// A server of the protocol on a pipe of its own, run by this test process.
struct FakeService {
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeService {
    fn start(name: &str, script: Script) -> Self {
        let script = Arc::new(Mutex::new(script));
        let (ready_sender, ready) = mpsc::channel();
        let (shutdown, shutdown_signal) = oneshot::channel::<()>();
        let pipe_name = name.to_owned();
        let thread = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the fake service");
            runtime.block_on(async move {
                let first = match ServerOptions::new().create(&pipe_name) {
                    Ok(server) => server,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                let _ = ready_sender.send(Ok(()));
                let acceptor = tokio::spawn(accept_loop(pipe_name, script, first));
                let _ = shutdown_signal.await;
                acceptor.abort();
            });
        });
        ready
            .recv()
            .expect("the fake service's thread reports")
            .unwrap_or_else(|error| panic!("couldn't serve the pipe {name}: {error}"));
        Self {
            shutdown: Some(shutdown),
            thread: Some(thread),
        }
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn accept_loop(name: String, script: Arc<Mutex<Script>>, first: NamedPipeServer) {
    let mut server = first;
    loop {
        if server.connect().await.is_ok() {
            tokio::spawn(serve(server, Arc::clone(&script)));
        }
        server = loop {
            match ServerOptions::new().create(&name) {
                Ok(server) => break server,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
    }
}

/// Answers one connection: `Subscribe` with `Subscribed` and the script's
/// events, `GetState` with the script's state, anything else with `Ok`.
async fn serve(mut pipe: NamedPipeServer, script: Arc<Mutex<Script>>) {
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(count) => count,
        };
        let chunk = buffer.get(..count).expect("a read fits its buffer");
        for frame in reader.push(chunk) {
            let Ok(frame) = frame else { return };
            let Ok(envelope) = decode(&frame) else { return };
            let Message::Request(request) = envelope.message() else {
                continue;
            };
            let id = envelope.id().as_str().to_owned();
            let lines = {
                let script = script.lock().unwrap_or_else(PoisonError::into_inner);
                match request {
                    Request::Subscribe => {
                        let mut lines = vec![raw_line(&id, "response", r#"{"type":"subscribed"}"#)];
                        for (n, event) in script.events.iter().enumerate() {
                            lines.push(raw_line(&format!("ev-{n}"), "event", event));
                        }
                        lines
                    }
                    Request::GetState => vec![raw_line(&id, "response", &script.state)],
                    _ => vec![raw_line(&id, "response", r#"{"type":"ok"}"#)],
                }
            };
            for line in lines {
                if pipe.write_all(&line).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// The app's answer to `get_state` from a service that answers with
/// `state_payload`.
fn get_state_from(test: &str, state_payload: String) -> Result<Value, Value> {
    let pipe = unique_pipe_name(test);
    let _service = FakeService::start(
        &pipe,
        Script {
            state: state_payload,
            events: Vec::new(),
        },
    );
    let app = TestApp::trusting(&pipe);
    app.invoke("get_state", json!({}))
}

// ---------------------------------------------------------------------------
// D1–D4
// ---------------------------------------------------------------------------

#[test]
fn get_state_resolves_with_the_session_s_preset_start_and_session_remaining() {
    assert_eq!(
        get_state_from("session", state_payload(session_state())),
        Ok(session_state_json()),
        "the frontend gets the preset, the start time and the remaining session time, next to \
         the old fields"
    );
}

#[test]
fn get_state_resolves_with_null_new_fields_when_idle() {
    let state = get_state_from("idle", state_payload(idle_state()))
        .expect("get_state resolves with the state");
    for key in ["preset", "started_at_unix_ms", "session_remaining_ms"] {
        assert_eq!(
            state.get(key),
            Some(&Value::Null),
            "`{key}` is present and null when idle: {state}"
        );
    }
    assert_eq!(state, idle_state_json());
}

#[test]
fn a_state_without_the_new_fields_reaches_the_frontend_with_them_null() {
    let old_service_state = json!({
        "type": "state",
        "state": {
            "phase": "focus",
            "cycle": 2,
            "remaining_ms": 1_200_000,
            "paused": false,
            "lock": { "kind": "until_timer_ends" },
            "blocklist_id": "work"
        }
    });
    let mut expected = session_state_json();
    for key in ["preset", "started_at_unix_ms", "session_remaining_ms"] {
        expected[key] = Value::Null;
    }
    assert_eq!(
        get_state_from("old-service", old_service_state.to_string()),
        Ok(expected),
        "a service built before T-3.4a still works, and the frontend gets every field"
    );
}

#[test]
fn state_changed_reaches_the_frontend_with_the_new_fields() {
    let pipe = unique_pipe_name("state-changed");
    let _service = FakeService::start(
        &pipe,
        Script {
            state: state_payload(idle_state()),
            events: vec![
                state_changed_payload(session_state()),
                state_changed_payload(idle_state()),
            ],
        },
    );
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.next_event(),
        json!({ "type": "state_changed", "state": session_state_json() }),
        "a session's state_changed carries the new fields"
    );
    assert_eq!(
        app.next_event(),
        json!({ "type": "state_changed", "state": idle_state_json() }),
        "an idle state_changed carries them as null"
    );
}
