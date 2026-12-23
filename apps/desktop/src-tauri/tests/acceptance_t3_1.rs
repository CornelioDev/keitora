// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.1: the `src-tauri` IPC client. Tauri commands
//! forward to the pipe, service events are re-emitted to the frontend, and
//! the TypeScript bindings are generated with `tauri-specta`.
//!
//! The roadmap gives no acceptance line for this task, so the criteria come
//! from its text, the contract T-3.2 fixed for it (ADR-0016,
//! `apps/desktop/src/services/ipc.ts`), `docs/architecture.md` ("IPC
//! protocol"), ADR-0014, `docs/threat-model.md`, issue #7 (clients check that
//! the pipe's server is `SYSTEM`) and the roadmap's notes (a reconnecting
//! client doesn't leak pipe connections). The frontend half (generated
//! bindings, capabilities, CSP) is in `apps/desktop/tests/acceptance/`
//! (`t3-1-*.spec.ts`).
//!
//! - AC-1 Every request of the protocol but `Subscribe` has a Tauri command,
//!   named in `snake_case` as the request, taking the request's fields in
//!   `camelCase`, that sends exactly that request over the pipe and resolves
//!   with what the response carries: the state, the settings, the blocklist,
//!   a page `{ items, next_offset }`, or `null` for `Ok`. A change is sent
//!   once.
//!   - `get_state_returns_the_state_the_service_reports`
//!   - `start_session_forwards_the_blocklist_preset_and_lock`
//!   - `stop_session_forwards_the_typed_text_or_none`
//!   - `pause_resume_and_skip_break_forward_one_request_each`
//!   - `list_blocklists_forwards_the_page_and_returns_items_and_next_offset`
//!   - `get_blocklist_returns_the_blocklist_with_its_targets`
//!   - `upsert_and_delete_blocklist_forward_the_blocklist_and_the_id`
//!   - `get_and_update_settings_forward_and_return_the_settings`
//!   - `list_installed_apps_returns_the_page_of_apps`
//!   - `get_history_forwards_the_range_and_the_page`
//!   - `get_block_events_returns_the_page_of_events`
//! - AC-2 A command the service refuses rejects with the service's
//!   `ProtocolError` object, unchanged (`{ "code": …, … }`), so
//!   `strict_session_locked` stays distinguishable.
//!   - `service_errors_reject_the_command_with_the_error_object_unchanged`
//! - AC-3 A value the protocol rejects rejects the command with the same
//!   `validation` error the service gives for it, wherever it is checked; an
//!   argument of the wrong type or a missing one is rejected and no request
//!   is applied.
//!   - `out_of_range_arguments_reject_with_the_service_s_validation_error`
//!   - `arguments_of_the_wrong_type_are_rejected_and_nothing_is_applied`
//! - AC-4 The frontend can't choose a time or the clock: anything it adds to
//!   a command's arguments is dropped, and there is no command other than
//!   the protocol's requests.
//!   - `start_session_drops_any_time_the_frontend_adds`
//!   - `no_command_exists_beyond_the_protocol_requests`
//! - AC-5 The app subscribes to the service's events when it starts and
//!   re-emits each one, in order, as the Tauri event `service-event` with
//!   the event's flat payload (`{ "type": "state_changed", "state": … }`).
//!   - `the_app_subscribes_to_events_when_it_starts`
//!   - `every_service_event_is_re_emitted_in_order_with_its_flat_payload`
//!   - `state_changed_reaches_the_frontend_in_the_shape_it_expects`
//! - AC-6 What comes from the pipe is checked with `keitora-ipc` before it
//!   reaches the frontend (ADR-0016 L2, ADR-0014): an invalid event is never
//!   re-emitted, unknown fields are dropped, an oversized frame is skipped,
//!   and an invalid or unexpected response rejects the command; the client
//!   goes on working after each.
//!   - `invalid_events_are_never_re_emitted_and_valid_ones_still_are`
//!   - `unknown_fields_in_an_event_are_not_passed_to_the_frontend`
//!   - `an_oversized_frame_is_skipped_and_events_keep_flowing`
//!   - `an_invalid_or_unexpected_response_rejects_the_command`
//! - AC-7 When nobody serves the pipe, a command rejects within 5 s with
//!   `{ "code": "service_unavailable" }`; once the service is up, commands
//!   work and the subscription is made within 15 s, with no restart of the
//!   app.
//!   - `commands_reject_with_service_unavailable_when_the_service_is_not_running`
//!   - `the_client_connects_once_the_service_starts`
//! - AC-8 A connection lost before the answer rejects the command with
//!   `service_unavailable` and the request is not sent again; a lost
//!   subscription is made again within 15 s; a request never answered
//!   rejects with `service_unavailable`, but not before the 10 s the
//!   service itself may wait for its engine.
//!   - `a_request_whose_connection_drops_rejects_and_is_not_sent_again`
//!   - `a_dropped_subscription_is_made_again_and_events_flow_again`
//!   - `a_request_the_service_never_answers_times_out_after_the_service_s_own_wait`
//! - AC-9 A reconnecting client doesn't leak pipe connections: after many
//!   commands, dropped connections and new subscriptions, at most two stay
//!   open and no pipe instance is left held.
//!   - `reconnecting_does_not_leak_pipe_connections`
//! - AC-10 The client talks only to the real service (#7): the installed
//!   configuration uses `\\.\pipe\keitora` and requires the server to run as
//!   `SYSTEM`; a server under any other account is refused with
//!   `{ "code": "service_untrusted" }` and is sent nothing, neither a
//!   request nor a subscription.
//!   - `the_installed_service_configuration_uses_the_service_pipe_and_requires_system`
//!   - `a_server_that_is_not_system_is_refused_and_sent_nothing`
//! - AC-11 The TypeScript bindings are generated by `tauri-specta`, and a
//!   check fails when the committed ones are stale.
//!   - `committed_bindings_are_what_the_rust_code_generates`
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// The Tauri event the frontend listens to: "service-event".
//! pub const SERVICE_EVENT: &str;
//!
//! /// Who the pipe's server must be.
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum ServerIdentity {
//!     /// The installed service: the server's process runs as `SYSTEM`.
//!     LocalSystem,
//!     /// The server's process runs as the same user as the app
//!     /// (`keitora-service --console` in development, and these tests).
//!     CurrentUser,
//! }
//!
//! /// Where the client connects and whom it trusts. Never chosen by the
//! /// frontend: no command takes a pipe name or an identity.
//! impl ClientConfig {                       // #[derive(Debug, Clone)]
//!     /// `\\.\pipe\keitora`, served by `SYSTEM`. Release builds use this.
//!     pub fn installed_service() -> ClientConfig;
//!     pub fn new(pipe_name: String, server: ServerIdentity) -> ClientConfig;
//!     pub fn pipe_name(&self) -> &str;
//!     pub fn server_identity(&self) -> ServerIdentity;
//! }
//!
//! /// Registers the commands and the event forwarding on `builder`; the
//! /// subscription starts when the app starts, in its setup (`Builder::setup`
//! /// or a plugin's). `run()` calls it with the real builder.
//! pub fn configure<R: tauri::Runtime>(builder: tauri::Builder<R>, config: ClientConfig)
//!     -> tauri::Builder<R>;
//!
//! /// Writes the `tauri-specta` bindings, exactly as committed in
//! /// `apps/desktop/src/services/bindings.ts`, to `path`.
//! pub fn export_bindings(path: &std::path::Path) -> Result<(), E>;   // E: Debug
//! ```
//!
//! The tests drive the commands through Tauri's mock runtime
//! (`tauri::test`): they build the app with `configure(mock_builder(), …)`,
//! run its setup once (`App::run_iteration`), and invoke the commands from a
//! window labeled `main`. So `keitora-desktop` needs, as dev-dependencies, `tauri`
//! with the `test` feature, `keitora-ipc`, `keitora-core`, `serde_json`, and
//! `tokio` with `rt`, `net`, `io-util`, `sync`, `macros` and `time`.
//!
//! # The fake service
//!
//! The service binary can't be started from this crate's tests (its path is
//! only known to `keitora-service`'s own tests, through
//! `CARGO_BIN_EXE_keitora-service`, so the T-2.9 harness doesn't compile
//! here), and the cases above need a server that misbehaves on purpose. So
//! each test serves a pipe of its own, with a unique name, from this test
//! process: it reads frames with `keitora-ipc`'s `FrameReader` and `decode`,
//! answers a frame it can't decode with the error the real service gives,
//! answers `Subscribe` with `Subscribed`, and answers every other request as
//! the test says. Being this process, it runs as the user running the tests,
//! which is how the tests tell `CurrentUser` from `LocalSystem` (they don't
//! run as `SYSTEM`).

#![cfg(test)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::Blocklist;
use keitora_desktop_lib::{
    ClientConfig, SERVICE_EVENT, ServerIdentity, configure, export_bindings,
};
use keitora_ipc::{
    BlockEvent, BlocklistSummary, Envelope, Event, FrameReader, HistoryEntry, HistoryRange,
    InstalledApp, LockReason, MAX_FRAME_LEN, Message, MessageId, Outcome, PageRequest, Phase,
    ProtocolError, Request, Response, SessionState, Settings, TargetKind, ValidatedBlocklist,
    ValidationKind, decode, encode,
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
use tokio::sync::{mpsc as async_mpsc, oneshot};

/// How long a test waits for something that should happen.
const WAIT: Duration = Duration::from_secs(20);

/// How long something must not happen to count as not happening.
const OBSERVE: Duration = Duration::from_secs(2);

/// A command with no service to talk to fails within this (AC-7).
const UNAVAILABLE_LIMIT: Duration = Duration::from_secs(5);

/// The client (re)connects within this once the service is up (AC-7, AC-8).
const RECONNECT_LIMIT: Duration = Duration::from_secs(15);

/// How long the service itself may hold a request while its engine starts
/// (docs/architecture.md, "Service binary"); the client waits at least this.
const SERVICE_ENGINE_WAIT: Duration = Duration::from_secs(10);

/// A request with no answer fails within this (AC-8).
const NO_ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// The most connections a client keeps open at rest: one for events and one
/// for requests (AC-9).
const MAX_OPEN_AT_REST: usize = 2;

/// The most instances of a fake pipe that may exist at once. Each instance
/// lives until every handle to it is closed, the client's included, so a
/// client that leaks handles soon makes the next instance impossible to
/// create (AC-9).
const MAX_FAKE_INSTANCES: usize = 6;

// ---------------------------------------------------------------------------
// Fixtures: the JSON the frontend sends and receives (services/types.ts)
// ---------------------------------------------------------------------------

fn preset_json(focus: u32, short_break: u32, long_break: u32, cycles: u32) -> Value {
    json!({
        "focus_min": focus,
        "short_break_min": short_break,
        "long_break_min": long_break,
        "cycles": cycles,
    })
}

fn classic_preset_json() -> Value {
    preset_json(25, 5, 15, 4)
}

fn preset(focus: u32, short_break: u32, long_break: u32, cycles: u32) -> PomodoroPreset {
    serde_json::from_value(preset_json(focus, short_break, long_break, cycles))
        .expect("the fixture preset is valid")
}

fn classic_preset() -> PomodoroPreset {
    preset(25, 5, 15, 4)
}

fn focus_state() -> SessionState {
    SessionState {
        phase: Phase::Focus,
        cycle: 1,
        remaining_ms: 1_500_000,
        paused: false,
        lock: Some(LockKind::UntilTimerEnds),
        blocklist_id: Some("work".to_owned()),
        // Added by T-3.4a (acceptance_t3_4a.rs): the session's preset, its
        // start time and the time left in the whole session (this focus,
        // then three short breaks, three focuses and the long break).
        preset: Some(classic_preset()),
        started_at_unix_ms: Some(1_800_000_000_000),
        session_remaining_ms: Some(7_800_000),
    }
}

/// `focus_state()` written out as `services/types.ts` describes
/// `SessionState`.
fn focus_state_json() -> Value {
    json!({
        "phase": "focus",
        "cycle": 1,
        "remaining_ms": 1_500_000,
        "paused": false,
        "lock": { "kind": "until_timer_ends" },
        "blocklist_id": "work",
        "preset": classic_preset_json(),
        "started_at_unix_ms": 1_800_000_000_000_u64,
        "session_remaining_ms": 7_800_000,
    })
}

fn blocklist_json() -> Value {
    json!({
        "id": "work",
        "name": "Work",
        "color": "#3366ff",
        "targets": [
            { "kind": "site", "pattern": "youtube.com" },
            { "kind": "app", "name": "Steam", "ids": { "windows_exe": "steam.exe" } },
        ],
        "exceptions": ["youtube.com/feed/subscriptions"],
        "block_during_breaks": false,
    })
}

fn validated_blocklist() -> ValidatedBlocklist {
    let blocklist: Blocklist =
        serde_json::from_value(blocklist_json()).expect("the fixture blocklist parses");
    ValidatedBlocklist::new(blocklist).expect("the fixture blocklist is valid")
}

fn page(offset: u32, limit: u32) -> PageRequest {
    PageRequest::new(offset, limit).expect("the fixture page is valid")
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("protocol values serialize")
}

/// What the service answers to a request whose payload is `payload`, when
/// its decoder rejects it: the error object, as the client receives it.
fn service_rejection(payload: Value) -> Value {
    let frame = serde_json::to_vec(&json!({
        "v": 1,
        "id": "check",
        "kind": "request",
        "payload": payload,
    }))
    .expect("JSON serializes");
    let rejected = decode(&frame).expect_err("the service's decoder should reject this request");
    to_json(rejected.error())
}

/// Whether a request only reads; the others change something.
fn is_read(request: &Request) -> bool {
    matches!(
        request,
        Request::GetState
            | Request::ListBlocklists { .. }
            | Request::GetBlocklist { .. }
            | Request::GetSettings
            | Request::ListInstalledApps { .. }
            | Request::GetHistory { .. }
            | Request::GetBlockEvents { .. }
            | Request::Subscribe
    )
}

fn unique_pipe_name(test: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\keitora-t3-1-{}-{test}-{n}", std::process::id())
}

fn wait_until(what: &str, limit: Duration, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < limit,
            "{what} didn't happen within {limit:?}"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

fn code_of(error: &Value) -> &str {
    error
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            panic!("a rejected command should give an object with a string `code`, got {error}")
        })
}

// ---------------------------------------------------------------------------
// The app under test, on Tauri's mock runtime
// ---------------------------------------------------------------------------

struct TestApp {
    /// Kept alive for the whole test: dropping it would end the app.
    _app: App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
    events: Receiver<Value>,
}

impl TestApp {
    /// Builds the app as `run()` does, but on the mock runtime, and starts
    /// it: its setup (`Builder::setup` and plugin setups) runs, as when the
    /// real event loop starts.
    fn start(config: ClientConfig) -> Self {
        let mut app = configure(mock_builder(), config)
            .build(mock_context(noop_assets()))
            .expect("the app builds");
        let (sender, events) = mpsc::channel();
        app.listen_any(SERVICE_EVENT, move |event| {
            let payload: Value =
                serde_json::from_str(event.payload()).expect("a service-event payload is JSON");
            let _ = sender.send(payload);
        });
        // The mock runtime has no event loop, so `build` alone never runs the
        // app's setup; one iteration does, and nothing else.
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

    /// An app that trusts a server run by the same user: the fake service.
    fn trusting(pipe: &str) -> Self {
        Self::start(ClientConfig::new(
            pipe.to_owned(),
            ServerIdentity::CurrentUser,
        ))
    }

    /// Invokes `command` as the frontend does, and fails the test if it
    /// doesn't settle within `limit`.
    fn invoke_within(&self, limit: Duration, command: &str, args: Value) -> Result<Value, Value> {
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
            .recv_timeout(limit)
            .unwrap_or_else(|_| panic!("the command `{command}` didn't settle within {limit:?}"))
    }

    fn invoke(&self, command: &str, args: Value) -> Result<Value, Value> {
        self.invoke_within(WAIT, command, args)
    }

    fn next_event(&self, limit: Duration) -> Value {
        self.events.recv_timeout(limit).unwrap_or_else(|_| {
            panic!("no `{SERVICE_EVENT}` event reached the frontend within {limit:?}")
        })
    }

    /// Every event that reaches the frontend during `window`.
    fn events_during(&self, window: Duration) -> Vec<Value> {
        let start = Instant::now();
        let mut received = Vec::new();
        while let Some(left) = window.checked_sub(start.elapsed()) {
            match self.events.recv_timeout(left) {
                Ok(payload) => received.push(payload),
                Err(_) => break,
            }
        }
        received
    }

    /// Pushes `event` to the current subscribers until the frontend gets an
    /// event, then gathers what else arrives for a while. A client that
    /// reconnects after bad input may have lost what was pushed to its old
    /// connection, so the push is repeated.
    fn push_until_re_emitted(&self, service: &FakeService, event: &Event) -> Vec<Value> {
        let start = Instant::now();
        let mut received = Vec::new();
        while received.is_empty() {
            assert!(
                start.elapsed() < WAIT,
                "no event reached the frontend within {WAIT:?} while the service kept sending a valid one"
            );
            service.push_event(event);
            if let Ok(payload) = self.events.recv_timeout(Duration::from_millis(500)) {
                received.push(payload);
            }
        }
        received.extend(self.events_during(OBSERVE));
        received
    }
}

// ---------------------------------------------------------------------------
// The fake service
// ---------------------------------------------------------------------------

/// How the fake service answers one request.
enum Reply {
    /// A response, encoded by `keitora-ipc`.
    Respond(Response),
    /// A response whose payload is this raw JSON, possibly invalid.
    RawPayload(String),
    /// No answer at all; the connection stays open.
    Silent,
    /// Closes the connection instead of answering.
    Close,
}

type Handler = Arc<dyn Fn(&Request) -> Reply + Send + Sync>;

/// What a connection's task is told to do.
enum Out {
    Line(Vec<u8>),
    Close,
}

struct Connection {
    sender: async_mpsc::UnboundedSender<Out>,
    subscribed: bool,
}

#[derive(Default)]
struct Counters {
    /// Every valid request but `Subscribe`, in order.
    requests: Vec<Request>,
    subscriptions: usize,
    open: usize,
    max_open: usize,
    bytes_received: usize,
    instance_creation_failures: usize,
}

struct Shared {
    counters: Mutex<Counters>,
    connections: Mutex<HashMap<u64, Connection>>,
    next_connection: AtomicU64,
    handler: Mutex<Handler>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn connected(&self, sender: async_mpsc::UnboundedSender<Out>) -> u64 {
        let id = self.next_connection.fetch_add(1, Ordering::Relaxed);
        lock(&self.connections).insert(
            id,
            Connection {
                sender,
                subscribed: false,
            },
        );
        let mut counters = lock(&self.counters);
        counters.open = counters.open.checked_add(1).expect("few connections");
        counters.max_open = counters.max_open.max(counters.open);
        id
    }

    fn disconnected(&self, id: u64) {
        lock(&self.connections).remove(&id);
        let mut counters = lock(&self.counters);
        counters.open = counters.open.checked_sub(1).expect("one close per open");
    }

    fn received(&self, bytes: usize) {
        let mut counters = lock(&self.counters);
        counters.bytes_received = counters
            .bytes_received
            .checked_add(bytes)
            .expect("few bytes");
    }

    fn subscribed(&self, id: u64) {
        if let Some(connection) = lock(&self.connections).get_mut(&id) {
            connection.subscribed = true;
        }
        let mut counters = lock(&self.counters);
        counters.subscriptions = counters
            .subscriptions
            .checked_add(1)
            .expect("few subscriptions");
    }

    fn creation_failed(&self) {
        let mut counters = lock(&self.counters);
        counters.instance_creation_failures = counters
            .instance_creation_failures
            .checked_add(1)
            .expect("few failures");
    }

    /// What to write back for one frame, as the real service would.
    fn answer(&self, connection: u64, frame: &[u8]) -> Answer {
        let envelope = match decode(frame) {
            Ok(envelope) => envelope,
            Err(rejected) => {
                return Answer::Write(
                    encode(&rejected.into_response()).expect("an error response encodes"),
                );
            }
        };
        let Message::Request(request) = envelope.message() else {
            return Answer::Nothing;
        };
        if matches!(request, Request::Subscribe) {
            self.subscribed(connection);
            return Answer::Write(response_line(envelope.id(), Response::Subscribed));
        }
        lock(&self.counters).requests.push(request.clone());
        let handler = Arc::clone(&lock(&self.handler));
        match handler(request) {
            Reply::Respond(response) => Answer::Write(response_line(envelope.id(), response)),
            Reply::RawPayload(payload) => {
                Answer::Write(raw_line(envelope.id().as_str(), "response", &payload))
            }
            Reply::Silent => Answer::Nothing,
            Reply::Close => Answer::Close,
        }
    }
}

enum Answer {
    Write(Vec<u8>),
    Nothing,
    Close,
}

fn response_line(id: &MessageId, response: Response) -> Vec<u8> {
    encode(&Envelope::new(id.clone(), Message::Response(response))).expect("a response encodes")
}

fn event_line(event: &Event) -> Vec<u8> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let id = MessageId::new(&format!("ev-{n}")).expect("a valid id");
    encode(&Envelope::new(id, Message::Event(event.clone()))).expect("an event encodes")
}

/// A frame written by hand: `payload` is raw JSON, valid or not.
fn raw_line(id: &str, kind: &str, payload: &str) -> Vec<u8> {
    let id = serde_json::to_string(id).expect("a string serializes");
    format!("{{\"v\":1,\"id\":{id},\"kind\":\"{kind}\",\"payload\":{payload}}}\n").into_bytes()
}

fn pipe_options() -> ServerOptions {
    let mut options = ServerOptions::new();
    options.max_instances(MAX_FAKE_INSTANCES);
    options
}

async fn create_instance(name: &str, shared: &Shared) -> NamedPipeServer {
    loop {
        match pipe_options().create(name) {
            Ok(server) => return server,
            Err(_) => {
                shared.creation_failed();
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

async fn accept_loop(name: String, shared: Arc<Shared>, first: NamedPipeServer) {
    let mut server = first;
    loop {
        let connected = server.connect().await;
        if connected.is_ok() {
            tokio::spawn(serve(server, Arc::clone(&shared)));
        }
        server = create_instance(&name, &shared).await;
    }
}

async fn serve(mut pipe: NamedPipeServer, shared: Arc<Shared>) {
    let (sender, mut outbox) = async_mpsc::unbounded_channel();
    let id = shared.connected(sender);
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    'connection: loop {
        tokio::select! {
            read = pipe.read(&mut buffer) => {
                let count = match read {
                    Ok(0) | Err(_) => break 'connection,
                    Ok(count) => count,
                };
                shared.received(count);
                let chunk = buffer.get(..count).expect("a read fits its buffer");
                for frame in reader.push(chunk) {
                    let answer = match frame {
                        Ok(frame) => shared.answer(id, &frame),
                        Err(error) => Answer::Write(response_line(
                            &MessageId::new("unknown").expect("a valid id"),
                            Response::Error { error },
                        )),
                    };
                    match answer {
                        Answer::Write(line) => {
                            if pipe.write_all(&line).await.is_err() {
                                break 'connection;
                            }
                        }
                        Answer::Nothing => {}
                        Answer::Close => {
                            let _ = pipe.disconnect();
                            break 'connection;
                        }
                    }
                }
            }
            out = outbox.recv() => match out {
                Some(Out::Line(line)) => {
                    if pipe.write_all(&line).await.is_err() {
                        break 'connection;
                    }
                }
                Some(Out::Close) | None => {
                    let _ = pipe.disconnect();
                    break 'connection;
                }
            },
        }
    }
    shared.disconnected(id);
}

/// A server of the protocol on a pipe of its own, run by this test process.
struct FakeService {
    shared: Arc<Shared>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeService {
    /// Serves `name` until dropped. Every request but `Subscribe` is
    /// answered `Ok` until [`FakeService::answer_with`] says otherwise.
    fn start(name: &str) -> Self {
        let default_handler: Handler = Arc::new(|_: &Request| Reply::Respond(Response::Ok));
        let shared = Arc::new(Shared {
            counters: Mutex::new(Counters::default()),
            connections: Mutex::new(HashMap::new()),
            next_connection: AtomicU64::new(0),
            handler: Mutex::new(default_handler),
        });
        let (ready_sender, ready) = mpsc::channel();
        let (shutdown, shutdown_signal) = oneshot::channel::<()>();
        let pipe_name = name.to_owned();
        let thread_shared = Arc::clone(&shared);
        let thread = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the fake service");
            runtime.block_on(async move {
                let first = match pipe_options().create(&pipe_name) {
                    Ok(server) => server,
                    Err(error) => {
                        let _ = ready_sender.send(Err(error));
                        return;
                    }
                };
                let _ = ready_sender.send(Ok(()));
                let acceptor = tokio::spawn(accept_loop(pipe_name, thread_shared, first));
                let _ = shutdown_signal.await;
                acceptor.abort();
            });
            // Dropping the runtime drops every connection, closing its pipe.
        });
        ready
            .recv()
            .expect("the fake service's thread reports")
            .unwrap_or_else(|error| panic!("couldn't serve the pipe {name}: {error}"));
        Self {
            shared,
            shutdown: Some(shutdown),
            thread: Some(thread),
        }
    }

    fn answer_with(&self, handler: impl Fn(&Request) -> Reply + Send + Sync + 'static) {
        *lock(&self.shared.handler) = Arc::new(handler);
    }

    /// Every valid request received but `Subscribe`, in order.
    fn requests(&self) -> Vec<Request> {
        lock(&self.shared.counters).requests.clone()
    }

    /// The requests received that change something.
    fn changes(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| !is_read(request))
            .collect()
    }

    fn subscriptions(&self) -> usize {
        lock(&self.shared.counters).subscriptions
    }

    fn open_connections(&self) -> usize {
        lock(&self.shared.counters).open
    }

    fn max_open_connections(&self) -> usize {
        lock(&self.shared.counters).max_open
    }

    fn bytes_received(&self) -> usize {
        lock(&self.shared.counters).bytes_received
    }

    fn instance_creation_failures(&self) -> usize {
        lock(&self.shared.counters).instance_creation_failures
    }

    fn wait_for_subscriptions(&self, count: usize, limit: Duration) {
        wait_until(
            &format!("subscription number {count} to the service's events"),
            limit,
            || self.subscriptions() >= count,
        );
    }

    fn send_to_subscribers(&self, out: impl Fn() -> Out) {
        for connection in lock(&self.shared.connections).values() {
            if connection.subscribed {
                let _ = connection.sender.send(out());
            }
        }
    }

    fn push_event(&self, event: &Event) {
        let line = event_line(event);
        self.send_to_subscribers(|| Out::Line(line.clone()));
    }

    fn push_raw_line(&self, line: &[u8]) {
        self.send_to_subscribers(|| Out::Line(line.to_vec()));
    }

    /// Closes every subscribed connection from the service's side.
    fn drop_subscribers(&self) {
        self.send_to_subscribers(|| Out::Close);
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

// ---------------------------------------------------------------------------
// AC-1: every request has a command that forwards it
// ---------------------------------------------------------------------------

#[test]
fn get_state_returns_the_state_the_service_reports() {
    let pipe = unique_pipe_name("get-state");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::GetState => Reply::Respond(Response::State {
            state: focus_state(),
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke("get_state", json!({})),
        Ok(focus_state_json()),
        "get_state should resolve with the state itself, as services/types.ts describes it"
    );
    assert!(
        service.requests().contains(&Request::GetState),
        "get_state should send GetState over the pipe"
    );
    assert_eq!(
        service.changes(),
        vec![],
        "reading the state changes nothing"
    );
}

#[test]
fn start_session_forwards_the_blocklist_preset_and_lock() {
    let pipe = unique_pipe_name("start-session");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    let answer = app.invoke(
        "start_session",
        json!({
            "blocklistId": "work",
            "preset": classic_preset_json(),
            "lock": { "kind": "until_timer_ends" },
        }),
    );

    assert_eq!(
        answer,
        Ok(Value::Null),
        "a request answered `Ok` resolves with null"
    );
    assert_eq!(
        service.changes(),
        vec![Request::StartSession {
            blocklist_id: "work".to_owned(),
            preset: classic_preset(),
            lock: LockKind::UntilTimerEnds,
        }],
        "start_session should send exactly one StartSession with what the user chose"
    );
}

#[test]
fn stop_session_forwards_the_typed_text_or_none() {
    let pipe = unique_pipe_name("stop-session");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke("stop_session", json!({ "text": "x7Kq9" })),
        Ok(Value::Null)
    );
    assert_eq!(
        app.invoke("stop_session", json!({ "text": null })),
        Ok(Value::Null)
    );

    assert_eq!(
        service.changes(),
        vec![
            Request::StopSession {
                text: Some("x7Kq9".to_owned()),
            },
            Request::StopSession { text: None },
        ],
        "stop_session should send the typed text, or none when it is null"
    );
}

#[test]
fn pause_resume_and_skip_break_forward_one_request_each() {
    let pipe = unique_pipe_name("pause-resume-skip");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    for command in ["pause_session", "resume_session", "skip_break"] {
        assert_eq!(
            app.invoke(command, json!({})),
            Ok(Value::Null),
            "{command} should resolve with null when the service answers Ok"
        );
    }

    assert_eq!(
        service.changes(),
        vec![
            Request::PauseSession,
            Request::ResumeSession,
            Request::SkipBreak
        ]
    );
}

#[test]
fn list_blocklists_forwards_the_page_and_returns_items_and_next_offset() {
    let pipe = unique_pipe_name("list-blocklists");
    let service = FakeService::start(&pipe);
    let items = vec![
        BlocklistSummary {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            color: "#3366ff".to_owned(),
        },
        BlocklistSummary {
            id: "social".to_owned(),
            name: "Social".to_owned(),
            color: "#ff3366".to_owned(),
        },
    ];
    let answer_items = items.clone();
    service.answer_with(move |request| match request {
        Request::ListBlocklists { .. } => Reply::Respond(Response::Blocklists {
            items: answer_items.clone(),
            next_offset: Some(2),
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    let answer = app.invoke(
        "list_blocklists",
        json!({ "page": { "offset": 0, "limit": 2 } }),
    );

    assert_eq!(
        answer,
        Ok(json!({ "items": to_json(&items), "next_offset": 2 })),
        "list_blocklists should resolve with the page: {{ items, next_offset }}"
    );
    assert!(
        service
            .requests()
            .contains(&Request::ListBlocklists { page: page(0, 2) }),
        "list_blocklists should send the page it was given"
    );
}

#[test]
fn get_blocklist_returns_the_blocklist_with_its_targets() {
    let pipe = unique_pipe_name("get-blocklist");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::GetBlocklist { .. } => Reply::Respond(Response::Blocklist {
            blocklist: validated_blocklist(),
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke("get_blocklist", json!({ "id": "work" })),
        Ok(blocklist_json()),
        "get_blocklist should resolve with the blocklist itself"
    );
    assert!(
        service.requests().contains(&Request::GetBlocklist {
            id: "work".to_owned()
        }),
        "get_blocklist should send the id"
    );
}

#[test]
fn upsert_and_delete_blocklist_forward_the_blocklist_and_the_id() {
    let pipe = unique_pipe_name("upsert-delete");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke("upsert_blocklist", json!({ "blocklist": blocklist_json() })),
        Ok(Value::Null)
    );
    assert_eq!(
        app.invoke("delete_blocklist", json!({ "id": "work" })),
        Ok(Value::Null)
    );

    assert_eq!(
        service.changes(),
        vec![
            Request::UpsertBlocklist {
                blocklist: validated_blocklist(),
            },
            Request::DeleteBlocklist {
                id: "work".to_owned(),
            },
        ]
    );
}

#[test]
fn get_and_update_settings_forward_and_return_the_settings() {
    let pipe = unique_pipe_name("settings");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::GetSettings => Reply::Respond(Response::Settings {
            settings: Settings {
                default_preset: classic_preset(),
                block_system_tools: false,
            },
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke("get_settings", json!({})),
        Ok(json!({ "default_preset": classic_preset_json() })),
        "get_settings should resolve with the settings themselves"
    );
    assert_eq!(
        app.invoke(
            "update_settings",
            json!({ "settings": { "default_preset": preset_json(50, 10, 20, 3) } }),
        ),
        Ok(Value::Null)
    );

    assert_eq!(
        service.changes(),
        vec![Request::UpdateSettings {
            settings: Settings {
                default_preset: preset(50, 10, 20, 3),
                block_system_tools: false,
            },
        }]
    );
}

#[test]
fn list_installed_apps_returns_the_page_of_apps() {
    let pipe = unique_pipe_name("installed-apps");
    let service = FakeService::start(&pipe);
    let items = vec![
        InstalledApp {
            name: "Steam".to_owned(),
            windows_exe: Some("steam.exe".to_owned()),
            path: Some(r"C:\Program Files (x86)\Steam\steam.exe".to_owned()),
            running: true,
        },
        InstalledApp {
            name: "Notes".to_owned(),
            windows_exe: None,
            path: None,
            running: false,
        },
    ];
    let answer_items = items.clone();
    service.answer_with(move |request| match request {
        Request::ListInstalledApps { .. } => Reply::Respond(Response::InstalledApps {
            items: answer_items.clone(),
            next_offset: None,
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke(
            "list_installed_apps",
            json!({ "page": { "offset": 0, "limit": 50 } }),
        ),
        Ok(json!({ "items": to_json(&items), "next_offset": null }))
    );
    assert!(
        service
            .requests()
            .contains(&Request::ListInstalledApps { page: page(0, 50) })
    );
}

#[test]
fn get_history_forwards_the_range_and_the_page() {
    let pipe = unique_pipe_name("history");
    let service = FakeService::start(&pipe);
    let items = vec![HistoryEntry {
        started_at_unix_ms: 1_765_000_000_000,
        blocklist_id: "work".to_owned(),
        preset: classic_preset(),
        lock: LockKind::UntilTimerEnds,
        outcome: Outcome::Completed,
        focus_ms: 6_000_000,
    }];
    let answer_items = items.clone();
    service.answer_with(move |request| match request {
        Request::GetHistory { .. } => Reply::Respond(Response::History {
            items: answer_items.clone(),
            next_offset: Some(20),
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke(
            "get_history",
            json!({ "range": "week", "page": { "offset": 0, "limit": 20 } }),
        ),
        Ok(json!({ "items": to_json(&items), "next_offset": 20 }))
    );
    assert!(service.requests().contains(&Request::GetHistory {
        range: HistoryRange::Week,
        page: page(0, 20),
    }));
}

#[test]
fn get_block_events_returns_the_page_of_events() {
    let pipe = unique_pipe_name("block-events");
    let service = FakeService::start(&pipe);
    let items = vec![BlockEvent {
        at_unix_ms: 1_765_000_000_000,
        kind: TargetKind::App,
        target: "Steam".to_owned(),
    }];
    let answer_items = items.clone();
    service.answer_with(move |request| match request {
        Request::GetBlockEvents { .. } => Reply::Respond(Response::BlockEvents {
            items: answer_items.clone(),
            next_offset: None,
        }),
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    assert_eq!(
        app.invoke(
            "get_block_events",
            json!({ "page": { "offset": 0, "limit": 100 } }),
        ),
        Ok(json!({ "items": to_json(&items), "next_offset": null }))
    );
    assert!(
        service
            .requests()
            .contains(&Request::GetBlockEvents { page: page(0, 100) })
    );
}

// ---------------------------------------------------------------------------
// AC-2: the service's errors reach the frontend unchanged
// ---------------------------------------------------------------------------

#[test]
fn service_errors_reject_the_command_with_the_error_object_unchanged() {
    let pipe = unique_pipe_name("errors");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    let errors = [
        ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        },
        ProtocolError::NotFound,
        ProtocolError::InvalidState,
        ProtocolError::Internal,
        ProtocolError::Validation {
            field: "blocklist.color".to_owned(),
            kind: ValidationKind::NotAColor,
        },
    ];
    for error in errors {
        let refusal = error.clone();
        service.answer_with(move |_| {
            Reply::Respond(Response::Error {
                error: refusal.clone(),
            })
        });
        assert_eq!(
            app.invoke("stop_session", json!({ "text": null })),
            Err(to_json(&error)),
            "the command should reject with the service's error object, unchanged"
        );
    }

    service.answer_with(|_| {
        Reply::Respond(Response::Error {
            error: ProtocolError::StrictSessionLocked {
                reason: LockReason::UntilTimerEnds,
            },
        })
    });
    assert_eq!(
        app.invoke("pause_session", json!({})),
        Err(json!({ "code": "strict_session_locked", "reason": "until_timer_ends" })),
        "a strict session's refusal reaches the frontend as services/types.ts's ServiceError"
    );
}

// ---------------------------------------------------------------------------
// AC-3: invalid arguments
// ---------------------------------------------------------------------------

#[test]
fn out_of_range_arguments_reject_with_the_service_s_validation_error() {
    let pipe = unique_pipe_name("out-of-range");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    let long_text = "a".repeat(1025);
    let mut bad_color = blocklist_json();
    *bad_color.get_mut("color").expect("the fixture has a color") = json!("blue");

    // (command, its arguments, the same request's payload on the wire)
    let cases = [
        (
            "list_blocklists",
            json!({ "page": { "offset": 0, "limit": 0 } }),
            json!({ "type": "list_blocklists", "page": { "offset": 0, "limit": 0 } }),
        ),
        (
            "list_installed_apps",
            json!({ "page": { "offset": 0, "limit": 101 } }),
            json!({ "type": "list_installed_apps", "page": { "offset": 0, "limit": 101 } }),
        ),
        (
            "stop_session",
            json!({ "text": long_text }),
            json!({ "type": "stop_session", "text": long_text }),
        ),
        (
            "start_session",
            json!({
                "blocklistId": "work",
                "preset": preset_json(0, 5, 15, 4),
                "lock": { "kind": "none" },
            }),
            json!({
                "type": "start_session",
                "blocklist_id": "work",
                "preset": preset_json(0, 5, 15, 4),
                "lock": { "kind": "none" },
            }),
        ),
        (
            "start_session",
            json!({
                "blocklistId": "work",
                "preset": classic_preset_json(),
                "lock": { "kind": "random_text", "len": 0 },
            }),
            json!({
                "type": "start_session",
                "blocklist_id": "work",
                "preset": classic_preset_json(),
                "lock": { "kind": "random_text", "len": 0 },
            }),
        ),
        (
            "upsert_blocklist",
            json!({ "blocklist": bad_color }),
            json!({ "type": "upsert_blocklist", "blocklist": bad_color }),
        ),
        (
            "get_blocklist",
            json!({ "id": "not an id!" }),
            json!({ "type": "get_blocklist", "id": "not an id!" }),
        ),
    ];

    for (command, args, payload) in cases {
        let expected = service_rejection(payload);
        assert_eq!(
            code_of(&expected),
            "validation",
            "the fixture is a range error"
        );
        assert_eq!(
            app.invoke(command, args),
            Err(expected),
            "{command} with an out-of-range value should reject with the service's validation error"
        );
    }
    assert_eq!(service.changes(), vec![], "no invalid request is applied");
}

#[test]
fn arguments_of_the_wrong_type_are_rejected_and_nothing_is_applied() {
    let pipe = unique_pipe_name("wrong-type");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    assert_eq!(
        app.invoke("pause_session", json!({})),
        Ok(Value::Null),
        "control: the commands exist and the service answers"
    );

    let cases = [
        ("list_blocklists", json!({ "page": "all" })),
        ("list_blocklists", json!({})),
        (
            "start_session",
            json!({
                "blocklistId": 7,
                "preset": classic_preset_json(),
                "lock": { "kind": "none" },
            }),
        ),
        (
            "start_session",
            json!({
                "blocklistId": "work",
                "preset": classic_preset_json(),
                "lock": { "kind": "forever" },
            }),
        ),
        (
            "start_session",
            json!({ "blocklistId": "work", "preset": classic_preset_json() }),
        ),
        ("stop_session", json!({ "text": 12 })),
        ("update_settings", json!({ "settings": {} })),
        (
            "get_history",
            json!({ "range": "century", "page": { "offset": 0, "limit": 10 } }),
        ),
        ("get_blocklist", json!({})),
        ("upsert_blocklist", json!({ "blocklist": "work" })),
    ];

    for (command, args) in cases {
        let answer = app.invoke(command, args.clone());
        assert!(
            answer.is_err(),
            "{command} with {args} should be rejected, got {answer:?}"
        );
    }
    assert_eq!(
        service.changes(),
        vec![Request::PauseSession],
        "no malformed request is applied"
    );
    assert!(
        !service.requests().iter().any(|request| matches!(
            request,
            Request::ListBlocklists { .. }
                | Request::GetHistory { .. }
                | Request::GetBlocklist { .. }
        )),
        "a malformed read is never sent as a valid request"
    );
}

// ---------------------------------------------------------------------------
// AC-4: no time, no clock
// ---------------------------------------------------------------------------

#[test]
fn start_session_drops_any_time_the_frontend_adds() {
    let pipe = unique_pipe_name("no-time");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);

    let answer = app.invoke(
        "start_session",
        json!({
            "blocklistId": "work",
            "preset": classic_preset_json(),
            "lock": { "kind": "until_timer_ends" },
            "startedAt": 0,
            "endsAt": "2026-01-01T00:00:00Z",
            "remainingMs": 1,
            "clock": "fake",
        }),
    );

    assert_eq!(answer, Ok(Value::Null));
    assert_eq!(
        service.changes(),
        vec![Request::StartSession {
            blocklist_id: "work".to_owned(),
            preset: classic_preset(),
            lock: LockKind::UntilTimerEnds,
        }],
        "only what the user chose reaches the service; no time does"
    );
}

#[test]
fn no_command_exists_beyond_the_protocol_requests() {
    let pipe = unique_pipe_name("no-extra-commands");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    assert_eq!(
        app.invoke("pause_session", json!({})),
        Ok(Value::Null),
        "control: the commands exist and the service answers"
    );

    for command in [
        "subscribe",
        "set_clock",
        "advance_clock",
        "set_time",
        "end_session",
        "shorten_session",
        "extend_session",
        "set_remaining",
        "set_pipe_name",
        "connect",
        "send_raw",
        "emit_service_event",
    ] {
        assert!(
            app.invoke(command, json!({})).is_err(),
            "there should be no `{command}` command"
        );
    }
    assert_eq!(
        service.changes(),
        vec![Request::PauseSession],
        "only the control reached the service"
    );
}

// ---------------------------------------------------------------------------
// AC-5: events reach the frontend
// ---------------------------------------------------------------------------

#[test]
fn the_app_subscribes_to_events_when_it_starts() {
    assert_eq!(
        SERVICE_EVENT, "service-event",
        "the frontend listens to `service-event` (services/ipc.ts)"
    );
    let pipe = unique_pipe_name("subscribes");
    let service = FakeService::start(&pipe);
    let _app = TestApp::trusting(&pipe);

    service.wait_for_subscriptions(1, WAIT);
    thread::sleep(OBSERVE);
    assert_eq!(
        service.subscriptions(),
        1,
        "one subscription is enough while its connection stays up"
    );
}

#[test]
fn every_service_event_is_re_emitted_in_order_with_its_flat_payload() {
    let pipe = unique_pipe_name("events");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    let events = [
        Event::StateChanged {
            state: focus_state(),
        },
        Event::TargetBlocked {
            event: BlockEvent {
                at_unix_ms: 1_765_000_000_000,
                kind: TargetKind::App,
                target: "Steam".to_owned(),
            },
        },
        Event::BlocklistChanged {
            id: "work".to_owned(),
        },
        Event::SessionEnded {
            outcome: Outcome::Completed,
        },
    ];
    for event in &events {
        service.push_event(event);
    }

    for event in &events {
        assert_eq!(
            app.next_event(WAIT),
            to_json(event),
            "each event reaches the frontend in order, with its flat payload"
        );
    }
    assert_eq!(
        app.events_during(OBSERVE),
        Vec::<Value>::new(),
        "and nothing else"
    );
}

#[test]
fn state_changed_reaches_the_frontend_in_the_shape_it_expects() {
    let pipe = unique_pipe_name("state-changed-shape");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    service.push_event(&Event::StateChanged {
        state: focus_state(),
    });

    assert_eq!(
        app.next_event(WAIT),
        json!({ "type": "state_changed", "state": focus_state_json() }),
        "services/types.ts: {{ type: \"state_changed\"; state: SessionState }}"
    );
}

// ---------------------------------------------------------------------------
// AC-6: what comes from the pipe is checked
// ---------------------------------------------------------------------------

#[test]
fn invalid_events_are_never_re_emitted_and_valid_ones_still_are() {
    let pipe = unique_pipe_name("invalid-events");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    let mut bogus_phase = focus_state_json();
    *bogus_phase.get_mut("phase").expect("a phase") = json!("bogus");
    let mut negative_time = focus_state_json();
    *negative_time
        .get_mut("remaining_ms")
        .expect("a remaining time") = json!(-5);
    let mut no_phase = focus_state_json();
    no_phase
        .as_object_mut()
        .expect("an object")
        .remove("phase")
        .expect("a phase");
    let bad_lines = [
        b"this is not json\n".to_vec(),
        format!(
            "{{\"v\":2,\"id\":\"ev-v2\",\"kind\":\"event\",\"payload\":{}}}\n",
            json!({ "type": "state_changed", "state": focus_state_json() })
        )
        .into_bytes(),
        raw_line(
            "ev-bogus",
            "event",
            &json!({ "type": "state_changed", "state": bogus_phase }).to_string(),
        ),
        raw_line(
            "ev-negative-time",
            "event",
            &json!({ "type": "state_changed", "state": negative_time }).to_string(),
        ),
        raw_line(
            "ev-no-phase",
            "event",
            &json!({ "type": "state_changed", "state": no_phase }).to_string(),
        ),
        raw_line(
            "ev-unknown",
            "event",
            &json!({ "type": "phase_changed", "phase": "focus" }).to_string(),
        ),
        raw_line(
            "ev-blocked",
            "event",
            &json!({ "type": "target_blocked", "event": { "kind": "app" } }).to_string(),
        ),
    ];
    for line in &bad_lines {
        service.push_raw_line(line);
    }

    let valid = Event::BlocklistChanged {
        id: "work".to_owned(),
    };
    let received = app.push_until_re_emitted(&service, &valid);
    for payload in &received {
        assert_eq!(
            payload,
            &to_json(&valid),
            "only valid events reach the frontend; an invalid one was re-emitted"
        );
    }
}

#[test]
fn unknown_fields_in_an_event_are_not_passed_to_the_frontend() {
    let pipe = unique_pipe_name("unknown-fields");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    let mut state = focus_state_json();
    state
        .as_object_mut()
        .expect("an object")
        .insert("mood".to_owned(), json!("<img src=x onerror=alert(1)>"));
    service.push_raw_line(&raw_line(
        "ev-extra",
        "event",
        &json!({ "type": "state_changed", "state": state, "future": true }).to_string(),
    ));

    assert_eq!(
        app.next_event(WAIT),
        json!({ "type": "state_changed", "state": focus_state_json() }),
        "a newer service's extra fields are dropped: the frontend gets the protocol's shape only"
    );
}

#[test]
fn an_oversized_frame_is_skipped_and_events_keep_flowing() {
    let pipe = unique_pipe_name("oversized");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    let mut huge = vec![b'a'; MAX_FRAME_LEN + 1024];
    huge.push(b'\n');
    service.push_raw_line(&huge);

    let valid = Event::SessionEnded {
        outcome: Outcome::Stopped,
    };
    let received = app.push_until_re_emitted(&service, &valid);
    for payload in &received {
        assert_eq!(payload, &to_json(&valid));
    }
}

#[test]
fn an_invalid_or_unexpected_response_rejects_the_command() {
    let pipe = unique_pipe_name("bad-responses");
    let service = FakeService::start(&pipe);
    // The answer depends on the id asked for, so it doesn't matter whether
    // the client sends requests of its own.
    service.answer_with(|request| match request {
        Request::GetBlocklist { id } => match id.as_str() {
            "invalid-blocklist" => {
                let mut invalid = blocklist_json();
                *invalid.get_mut("color").expect("a color") = json!("blue");
                Reply::RawPayload(json!({ "type": "blocklist", "blocklist": invalid }).to_string())
            }
            "wrong-response" => Reply::Respond(Response::Settings {
                settings: Settings {
                    default_preset: classic_preset(),
                    block_system_tools: false,
                },
            }),
            "not-a-response" => Reply::RawPayload("[1, 2, 3]".to_owned()),
            "unknown-error" => Reply::RawPayload(
                json!({ "type": "error", "error": { "code": "you_lose" } }).to_string(),
            ),
            "unknown-type" => Reply::RawPayload(json!({ "type": "jackpot" }).to_string()),
            _ => Reply::Respond(Response::Blocklist {
                blocklist: validated_blocklist(),
            }),
        },
        Request::GetState => {
            let mut bogus = focus_state_json();
            *bogus.get_mut("phase").expect("a phase") = json!("bogus");
            Reply::RawPayload(json!({ "type": "state", "state": bogus }).to_string())
        }
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    for id in [
        "invalid-blocklist",
        "wrong-response",
        "not-a-response",
        "unknown-error",
        "unknown-type",
    ] {
        let answer = app.invoke("get_blocklist", json!({ "id": id }));
        let error = match answer {
            Ok(value) => panic!(
                "{id}: an invalid or unexpected response should reject the command, but it resolved with {value}"
            ),
            Err(error) => error,
        };
        assert!(
            !code_of(&error).is_empty(),
            "{id}: the rejection has a code"
        );
    }
    let bogus_state = app.invoke("get_state", json!({}));
    assert!(
        bogus_state.is_err(),
        "a state with an unknown phase is rejected, got {bogus_state:?}"
    );

    assert_eq!(
        app.invoke("get_blocklist", json!({ "id": "work" })),
        Ok(blocklist_json()),
        "the client keeps working after bad responses"
    );
}

// ---------------------------------------------------------------------------
// AC-7: no service
// ---------------------------------------------------------------------------

#[test]
fn commands_reject_with_service_unavailable_when_the_service_is_not_running() {
    let pipe = unique_pipe_name("no-service");
    let app = TestApp::trusting(&pipe);

    for (command, args) in [
        ("get_state", json!({})),
        (
            "start_session",
            json!({
                "blocklistId": "work",
                "preset": classic_preset_json(),
                "lock": { "kind": "until_timer_ends" },
            }),
        ),
    ] {
        let start = Instant::now();
        let answer = app.invoke(command, args);
        let error = answer.expect_err("with no service, a command fails");
        assert_eq!(
            code_of(&error),
            "service_unavailable",
            "{command}: the frontend can tell the service is not running"
        );
        assert!(
            start.elapsed() < UNAVAILABLE_LIMIT,
            "{command}: failing took {:?}, more than {UNAVAILABLE_LIMIT:?}",
            start.elapsed()
        );
    }
}

#[test]
fn the_client_connects_once_the_service_starts() {
    let pipe = unique_pipe_name("late-service");
    let app = TestApp::trusting(&pipe);
    thread::sleep(OBSERVE);

    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::GetState => Reply::Respond(Response::State {
            state: focus_state(),
        }),
        _ => Reply::Respond(Response::Ok),
    });

    service.wait_for_subscriptions(1, RECONNECT_LIMIT);
    let start = Instant::now();
    loop {
        if app.invoke("get_state", json!({})) == Ok(focus_state_json()) {
            break;
        }
        assert!(
            start.elapsed() < RECONNECT_LIMIT,
            "commands should work once the service is up, with no restart of the app"
        );
        thread::sleep(Duration::from_millis(200));
    }
    service.push_event(&Event::BlocklistChanged {
        id: "work".to_owned(),
    });
    assert_eq!(
        app.next_event(WAIT),
        json!({ "type": "blocklist_changed", "id": "work" })
    );
}

// ---------------------------------------------------------------------------
// AC-8: lost connections and silence
// ---------------------------------------------------------------------------

#[test]
fn a_request_whose_connection_drops_rejects_and_is_not_sent_again() {
    let pipe = unique_pipe_name("dropped-request");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::StartSession { .. } => Reply::Close,
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    let answer = app.invoke(
        "start_session",
        json!({
            "blocklistId": "work",
            "preset": classic_preset_json(),
            "lock": { "kind": "until_timer_ends" },
        }),
    );
    let error = answer.expect_err("a request whose connection drops fails");
    assert_eq!(code_of(&error), "service_unavailable");

    thread::sleep(OBSERVE);
    let sent = service
        .requests()
        .into_iter()
        .filter(|request| matches!(request, Request::StartSession { .. }))
        .count();
    assert_eq!(
        sent, 1,
        "a request whose outcome is unknown is never sent again on its own"
    );
    assert_eq!(
        app.invoke("pause_session", json!({})),
        Ok(Value::Null),
        "the next command works"
    );
}

#[test]
fn a_dropped_subscription_is_made_again_and_events_flow_again() {
    let pipe = unique_pipe_name("dropped-subscription");
    let service = FakeService::start(&pipe);
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    for round in 2..=3 {
        service.drop_subscribers();
        service.wait_for_subscriptions(round, RECONNECT_LIMIT);
        let event = Event::BlocklistChanged {
            id: format!("list-{round}"),
        };
        service.push_event(&event);
        assert_eq!(app.next_event(WAIT), to_json(&event));
    }
}

#[test]
fn a_request_the_service_never_answers_times_out_after_the_service_s_own_wait() {
    let pipe = unique_pipe_name("silent");
    let service = FakeService::start(&pipe);
    service.answer_with(|request| match request {
        Request::GetState => Reply::Silent,
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);

    let start = Instant::now();
    let limit = NO_ANSWER_LIMIT.checked_add(WAIT).expect("a small duration");
    let answer = app.invoke_within(limit, "get_state", json!({}));
    let waited = start.elapsed();
    service.answer_with(|request| match request {
        Request::GetState => Reply::Respond(Response::State {
            state: focus_state(),
        }),
        _ => Reply::Respond(Response::Ok),
    });

    let error = answer.expect_err("a request with no answer fails in the end");
    assert_eq!(code_of(&error), "service_unavailable");
    assert!(
        waited >= SERVICE_ENGINE_WAIT,
        "gave up after {waited:?}: the service may take {SERVICE_ENGINE_WAIT:?} to answer while its engine starts"
    );
    assert!(
        waited <= NO_ANSWER_LIMIT,
        "waited {waited:?} for an answer, more than {NO_ANSWER_LIMIT:?}"
    );
    assert_eq!(
        app.invoke("get_state", json!({})),
        Ok(focus_state_json()),
        "the client keeps working after a timeout"
    );
}

// ---------------------------------------------------------------------------
// AC-9: no leaked connections
// ---------------------------------------------------------------------------

#[test]
fn reconnecting_does_not_leak_pipe_connections() {
    let pipe = unique_pipe_name("leak");
    let service = FakeService::start(&pipe);
    let calls = AtomicUsize::new(0);
    service.answer_with(move |request| match request {
        Request::GetState => {
            if calls.fetch_add(1, Ordering::SeqCst) % 5 == 4 {
                Reply::Close
            } else {
                Reply::Respond(Response::State {
                    state: focus_state(),
                })
            }
        }
        _ => Reply::Respond(Response::Ok),
    });
    let app = TestApp::trusting(&pipe);
    service.wait_for_subscriptions(1, WAIT);

    for round in 1..=3 {
        for _ in 0..10 {
            let _ = app.invoke("get_state", json!({}));
        }
        service.drop_subscribers();
        service.wait_for_subscriptions(round + 1, RECONNECT_LIMIT);
    }
    // Every fifth `get_state` drops its connection; these five include one.
    for _ in 0..5 {
        let _ = app.invoke("get_state", json!({}));
    }
    assert_eq!(
        app.invoke("pause_session", json!({})),
        Ok(Value::Null),
        "the client still works after the drops; if it can't connect, it may be keeping handles to old connections, which use up the pipe's instances"
    );

    wait_until(
        &format!("the client closing all but {MAX_OPEN_AT_REST} connections"),
        WAIT,
        || service.open_connections() <= MAX_OPEN_AT_REST,
    );
    assert_eq!(
        service.instance_creation_failures(),
        0,
        "the pipe ran out of instances: the client keeps handles to connections it no longer uses"
    );
    assert!(
        service.max_open_connections() < MAX_FAKE_INSTANCES,
        "the client had {} connections open at once",
        service.max_open_connections()
    );
}

// ---------------------------------------------------------------------------
// AC-10: only the real service
// ---------------------------------------------------------------------------

#[test]
fn the_installed_service_configuration_uses_the_service_pipe_and_requires_system() {
    let config = ClientConfig::installed_service();

    assert_eq!(config.pipe_name(), r"\\.\pipe\keitora");
    assert_eq!(config.server_identity(), ServerIdentity::LocalSystem);
}

#[test]
fn a_server_that_is_not_system_is_refused_and_sent_nothing() {
    let pipe = unique_pipe_name("untrusted");
    let service = FakeService::start(&pipe);
    let app = TestApp::start(ClientConfig::new(pipe.clone(), ServerIdentity::LocalSystem));

    for (command, args) in [
        ("get_state", json!({})),
        ("upsert_blocklist", json!({ "blocklist": blocklist_json() })),
        ("stop_session", json!({ "text": "x7Kq9" })),
    ] {
        let answer = app.invoke(command, args);
        let error = answer.expect_err("a server that isn't the service is refused");
        assert_eq!(
            code_of(&error),
            "service_untrusted",
            "{command}: the frontend can tell the pipe is served by something else"
        );
    }

    thread::sleep(OBSERVE);
    assert_eq!(
        service.bytes_received(),
        0,
        "nothing, not even a subscription, is written to a server that isn't SYSTEM"
    );
    assert_eq!(service.subscriptions(), 0);
    assert_eq!(service.requests(), vec![]);
    service.push_event(&Event::SessionEnded {
        outcome: Outcome::Stopped,
    });
    assert_eq!(app.events_during(OBSERVE), Vec::<Value>::new());
}

// ---------------------------------------------------------------------------
// AC-11: the bindings
// ---------------------------------------------------------------------------

#[test]
fn committed_bindings_are_what_the_rust_code_generates() {
    let committed_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("src")
        .join("services")
        .join("bindings.ts");
    let generated_dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("acceptance_t3_1");
    std::fs::create_dir_all(&generated_dir).expect("a folder for the generated bindings");
    let generated_path = generated_dir.join(format!("bindings-{}.ts", std::process::id()));

    export_bindings(&generated_path).expect("the bindings export");

    let generated = std::fs::read_to_string(&generated_path)
        .expect("export_bindings writes the file")
        .replace("\r\n", "\n");
    let committed = std::fs::read_to_string(&committed_path)
        .unwrap_or_else(|error| {
            panic!(
                "the generated bindings should be committed at {}: {error}",
                committed_path.display()
            )
        })
        .replace("\r\n", "\n");
    assert!(
        generated == committed,
        "apps/desktop/src/services/bindings.ts is stale: regenerate it from the Rust code"
    );
    assert!(
        committed.contains("tauri-specta"),
        "the bindings are generated by tauri-specta"
    );
    for command in [
        "get_state",
        "start_session",
        "stop_session",
        "pause_session",
        "resume_session",
        "skip_break",
        "list_blocklists",
        "get_blocklist",
        "upsert_blocklist",
        "delete_blocklist",
        "get_settings",
        "update_settings",
        "list_installed_apps",
        "get_history",
        "get_block_events",
    ] {
        assert!(
            committed.contains(&format!("\"{command}\"")),
            "the bindings should have the command {command}"
        );
    }
}
