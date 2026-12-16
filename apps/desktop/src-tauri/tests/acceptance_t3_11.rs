// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.11, Rust part: the tray icon. Test depth:
//! critical (a new Tauri command, a Stop path to the service, the window's
//! close and the app's setup). The frontend half, which sends the localized
//! texts, is `apps/desktop/tests/acceptance/t3-11-tray-texts.spec.ts`; the
//! new command's binding is in the amended `t3-1-bindings.spec.ts`, and
//! T-3.1's `committed_bindings_are_what_the_rust_code_generates` keeps the
//! committed bindings in step with the Rust code.
//!
//! Roadmap: "Tray icon: remaining time in tooltip; menu Open / Stop (disabled
//! when strict) / Quit UI; closing the window hides to tray." The design the
//! orchestrator fixed for it: the tray is built and owned in Rust, which
//! keeps the latest `SessionState` (the event subscription, plus `GetState`
//! whenever the subscription connects) and counts the time left down
//! locally; every text comes from the interface through one local command,
//! `set_tray_texts`, as Rust has no translations; Stop is enabled only for an
//! active session with no lock; closing the window hides it, and only "Quit
//! Keitora" ends the app, never the session.
//!
//! # Criteria covered
//!
//! - **TR-1** The tooltip (and the menu's status line, the same text) says
//!   the phase and the time left in the interface's words: the template's
//!   `{phase}` and `{time}` are replaced by the phase's name and the time as
//!   the app's clock shows it (`mm:ss`, rounded up to the second, minutes
//!   past 59 not wrapped into hours). The time counts down locally from the
//!   last state and stops at `00:00`; a paused session uses the paused
//!   template with its time frozen; with no session, the idle text.
//!   - `the_tooltip_shows_the_phase_and_the_time_left_in_the_interface_s_words`
//!   - `the_time_left_counts_down_locally_from_the_last_state_and_stops_at_zero`
//!   - `a_paused_session_shows_the_paused_text_with_its_time_frozen`
//!   - `with_no_session_the_tooltip_shows_the_idle_text`
//! - **TR-2** "Stop session" is enabled only while a session is active and
//!   its lock kind is `none`: disabled when strict, for a `random_text`
//!   lock (it needs the typed text, which the tray can't ask for), with no
//!   session, and when the lock is unknown.
//!   - `stop_is_enabled_only_for_an_active_session_without_a_lock`
//! - **TR-3** `set_tray_texts` takes the interface's texts and sends nothing
//!   to the service; it validates them and refuses bad ones with the
//!   protocol's `validation` error, `{ "code": "validation", "field": …,
//!   "kind": … }`, whose `field` ends with the text's name: `empty` (an
//!   empty template too), `too_long`, `control_character`, or `invalid` for
//!   a template without `{phase}` or `{time}` (case-sensitive); a text
//!   missing or not a string is refused too. Whatever it accepts gives a
//!   tooltip that fits Windows' (127 UTF-16 units) with the time still in
//!   it. Refused texts leave the tray as it was (not observable here).
//!   - `set_tray_texts_accepts_the_interface_s_texts_and_sends_nothing_to_the_service`
//!   - `set_tray_texts_refuses_an_empty_text`
//!   - `set_tray_texts_refuses_a_text_that_is_too_long`
//!   - `set_tray_texts_refuses_control_characters`
//!   - `set_tray_texts_refuses_a_template_without_its_placeholders`
//!   - `set_tray_texts_refuses_missing_or_mistyped_texts`
//!   - `every_tooltip_the_tray_accepts_fits_in_windows_and_keeps_the_time`
//! - **TR-4** "Stop session" in the tray sends one `StopSession` with no
//!   text to the service, from Rust, only when TR-2 enables it, judged on
//!   the latest state: the one `GetState` returns when the subscription
//!   connects, then each `state_changed`, and `GetState` again when the
//!   subscription reconnects. A strict session never gets a stop from the
//!   tray.
//!   - `stop_from_the_tray_stops_a_session_without_a_lock`
//!   - `stop_from_the_tray_never_sends_a_stop_for_a_strict_session`
//!   - `stop_from_the_tray_follows_a_state_change_to_strict`
//!   - `stop_from_the_tray_sends_nothing_for_a_random_text_lock_or_with_no_session`
//!   - `the_tray_reads_the_state_again_when_its_subscription_reconnects`
//! - **TR-5** "Quit Keitora" ends the interface only: it sends nothing to
//!   the service, so the session and the blocking go on.
//!   - `quit_from_the_tray_sends_nothing_to_the_service`
//! - **TR-6** Closing the main window (`CloseRequested`, which the custom
//!   title bar's close button triggers) hides it instead of ending the app.
//!   - `closing_the_main_window_keeps_the_app_running`
//! - **TR-7** (carry-over) `configure` doesn't depend on being the only
//!   setup: the event forwarding, and the caller's own setup, both still
//!   work when the caller's builder has a `setup` of its own, before or
//!   after `configure`.
//!   - `event_forwarding_still_works_when_the_caller_adds_its_own_setup`
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// The tray's texts, in the interface's language, as `set_tray_texts`
//! /// takes them (JSON fields in snake_case, every one a string):
//! /// `open`, `stop`, `quit` (menu labels), `focus`, `short_break`,
//! /// `long_break` (phase names), `tooltip` and `tooltip_paused` (templates
//! /// with `{phase}` and `{time}`), `tooltip_idle` (plain text).
//! #[derive(Debug, Clone, serde::Deserialize, specta::Type, …)]
//! pub struct TrayTexts { … }
//!
//! /// What the tray shows for a state.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct TrayView {
//!     /// The tooltip, also the menu's status line.
//!     pub tooltip: String,
//!     /// Whether "Stop session" is enabled.
//!     pub stop_enabled: bool,
//! }
//!
//! /// The tray for `state`, `elapsed` after the app received it.
//! pub fn tray_view(state: &keitora_ipc::SessionState, texts: &TrayTexts,
//!     elapsed: std::time::Duration) -> TrayView;
//!
//! /// A tray menu item.
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub enum TrayAction { Open, Stop, Quit }
//!
//! /// What the tray menu does when the user picks `action` (the menu's
//! /// event handler calls it).
//! pub fn handle_tray_action<R: tauri::Runtime>(app: &tauri::AppHandle<R>,
//!     action: TrayAction);
//! ```
//!
//! and the Tauri command `set_tray_texts`, argument `texts` (a
//! `TrayTexts`), resolving with `null`, registered by `configure` and
//! listed in the bindings (`commands.setTrayTexts(texts)`). It is an app
//! command, so the capability stays as it is (`t3-1-permissions.spec.ts`).
//!
//! # How they run
//!
//! On Tauri's mock runtime, with a fake service on a pipe of its own per
//! test, as in `acceptance_t3_1.rs` and `acceptance_t3_4a.rs` (a reduced
//! copy: it answers `GetState` with a state the test sets, records every
//! other request, answers it `Ok`, and pushes `state_changed` events to its
//! subscribers). Tauri's mock runtime has no tray, no menu events and no
//! visible windows, so:
//!
//! - the tooltip and the Stop rule are checked on `tray_view`, and the menu
//!   items through `handle_tray_action`;
//! - TR-6 runs the app's event loop (`App::run`): the mock runtime gives
//!   `CloseRequested` only as a `RunEvent` (window listeners never fire in
//!   it), so the app must handle it where run events arrive, such as a
//!   plugin's `on_event`, which also works on the real runtime. The test
//!   ends the app by destroying its window, so the app must not prevent the
//!   exit Tauri requests when no window is left.
//! - TR-5 calls Quit while the mock runtime can't exit (its `request_exit`
//!   panics), so only "nothing reaches the service" is checked.
//!
//! What's left for the orchestrator's check of the real app: the icon is in
//! the notification area; its tooltip and status line tick every second; the
//! menu has the status line (disabled), Open, Stop and Quit, and Stop greys
//! out for strict and `random_text` sessions and when idle; a left click
//! and Open show and focus the window; the close button hides the window to
//! the tray; Quit ends the app and blocking continues; the texts follow a
//! change of language.

#![cfg(test)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_desktop_lib::{
    ClientConfig, SERVICE_EVENT, ServerIdentity, TrayAction, TrayTexts, configure,
    handle_tray_action, tray_view,
};
use keitora_ipc::{
    Envelope, Event, FrameReader, Message, MessageId, Phase, Request, Response, SessionState,
    decode, encode,
};
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{
    App, AppHandle, Builder, Listener as _, RunEvent, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc as async_mpsc, oneshot};

/// How long a test waits for something that should happen.
const WAIT: Duration = Duration::from_secs(20);

/// How long something must not happen to count as not happening.
const OBSERVE: Duration = Duration::from_secs(2);

/// How long the app gets to take in an answer or an event it has received.
const SETTLE: Duration = Duration::from_millis(500);

/// How long the mock runtime's event loop needs to handle a request to
/// close a window: it handles one message a second.
const CLOSE_OBSERVE: Duration = Duration::from_secs(3);

/// The most UTF-16 units a Windows tray tooltip shows (`szTip` holds 128,
/// the last one the terminating null).
const WINDOWS_TOOLTIP_UNITS: usize = 127;

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// The tray's texts as the English interface sends them.
fn en_texts() -> Value {
    json!({
        "open": "Open Keitora",
        "stop": "Stop session",
        "quit": "Quit Keitora",
        "focus": "Focus",
        "short_break": "Short break",
        "long_break": "Long break",
        "tooltip": "Keitora: {phase} · {time}",
        "tooltip_paused": "Keitora: {phase} · {time} (paused)",
        "tooltip_idle": "Keitora: no session",
    })
}

/// The tray's texts as the Spanish interface sends them, with the
/// placeholders in another order.
fn es_texts() -> Value {
    json!({
        "open": "Abrir Keitora",
        "stop": "Detener sesión",
        "quit": "Salir de Keitora",
        "focus": "Enfoque",
        "short_break": "Descanso corto",
        "long_break": "Descanso largo",
        "tooltip": "Keitora: quedan {time} · {phase}",
        "tooltip_paused": "Keitora: {phase} en pausa · {time}",
        "tooltip_idle": "Keitora: sin sesión",
    })
}

/// Every text `set_tray_texts` takes.
const TEXT_FIELDS: [&str; 9] = [
    "open",
    "stop",
    "quit",
    "focus",
    "short_break",
    "long_break",
    "tooltip",
    "tooltip_paused",
    "tooltip_idle",
];

/// The two texts with `{phase}` and `{time}`.
const TEMPLATES: [&str; 2] = ["tooltip", "tooltip_paused"];

fn tray_texts(value: Value) -> TrayTexts {
    serde_json::from_value(value).expect("the fixture texts are a TrayTexts")
}

/// `texts` with `field` set to `text`.
fn with(texts: &Value, field: &str, text: &str) -> Value {
    let mut changed = texts.clone();
    changed[field] = json!(text);
    changed
}

fn classic_preset() -> PomodoroPreset {
    PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset")
}

/// A session in `phase` with `remaining_ms` of it left.
fn session(phase: Phase, remaining_ms: u64, paused: bool, lock: Option<LockKind>) -> SessionState {
    SessionState {
        phase,
        cycle: 1,
        remaining_ms,
        paused,
        lock,
        blocklist_id: Some("work".to_owned()),
        preset: Some(classic_preset()),
        started_at_unix_ms: Some(1_800_000_000_000),
        session_remaining_ms: Some(remaining_ms),
    }
}

/// A 25-minute focus with nothing left of it spent, and no lock.
fn unlocked_focus() -> SessionState {
    session(Phase::Focus, 1_500_000, false, Some(LockKind::None))
}

/// A strict session in `phase`.
fn strict(phase: Phase) -> SessionState {
    session(phase, 300_000, false, Some(LockKind::UntilTimerEnds))
}

/// A focus whose early stop asks for 8 typed characters.
fn random_text_focus() -> SessionState {
    session(
        Phase::Focus,
        1_500_000,
        false,
        Some(LockKind::RandomText { len: 8 }),
    )
}

/// The state of a service with no session.
fn idle() -> SessionState {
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

fn unique_pipe_name(test: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(r"\\.\pipe\keitora-t3-11-{}-{test}-{n}", std::process::id())
}

fn trusting(pipe: &str) -> ClientConfig {
    ClientConfig::new(pipe.to_owned(), ServerIdentity::CurrentUser)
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// The app under test, on Tauri's mock runtime (as in acceptance_t3_1.rs)
// ---------------------------------------------------------------------------

struct TestApp {
    /// Kept alive for the whole test: dropping it would end the app.
    app: App<MockRuntime>,
    webview: WebviewWindow<MockRuntime>,
    events: Receiver<Value>,
}

impl TestApp {
    /// Builds `builder` on the mock runtime and runs its setup, as the real
    /// event loop does when it starts, then opens the main window.
    fn start(builder: Builder<MockRuntime>) -> Self {
        let mut app = builder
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
            app,
            webview,
            events,
        }
    }

    /// The app as `run()` builds it, trusting the fake service on `pipe`.
    fn trusting(pipe: &str) -> Self {
        Self::start(configure(mock_builder(), trusting(pipe)))
    }

    fn handle(&self) -> &AppHandle<MockRuntime> {
        self.app.handle()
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

    fn set_tray_texts(&self, texts: Value) -> Result<Value, Value> {
        self.invoke("set_tray_texts", json!({ "texts": texts }))
    }

    fn next_event(&self) -> Value {
        self.events.recv_timeout(WAIT).unwrap_or_else(|_| {
            panic!("no `{SERVICE_EVENT}` event reached the frontend within {WAIT:?}")
        })
    }

    /// Picks `action` in the tray menu.
    fn pick(&self, action: TrayAction) {
        handle_tray_action(self.handle(), action);
    }
}

/// A fake service in `state` and the app talking to it, with the English
/// texts sent, as the interface does when it starts.
fn started(test: &str, state: SessionState) -> (FakeService, TestApp) {
    let pipe = unique_pipe_name(test);
    let service = FakeService::start(&pipe, state);
    let app = TestApp::trusting(&pipe);
    assert_eq!(
        app.set_tray_texts(en_texts()),
        Ok(Value::Null),
        "the interface's English texts are accepted"
    );
    (service, app)
}

/// What `set_tray_texts` refused `texts` with, failing if it accepted them.
fn refusal(app: &TestApp, texts: Value, what: &str) -> Value {
    match app.set_tray_texts(texts) {
        Ok(answer) => panic!("set_tray_texts should refuse {what}, but resolved with {answer}"),
        Err(error) => error,
    }
}

/// Checks that `error` is the protocol's `validation` error for the text
/// `field`, of `kind`.
fn assert_validation(error: &Value, field: &str, kind: &str, what: &str) {
    assert_eq!(
        error.get("code").and_then(Value::as_str),
        Some("validation"),
        "{what}: refused with the protocol's validation error, got {error}"
    );
    let named = error.get("field").and_then(Value::as_str).unwrap_or("");
    assert!(
        named.ends_with(field),
        "{what}: the error names the text `{field}`, got {error}"
    );
    assert_eq!(
        error.get("kind").and_then(Value::as_str),
        Some(kind),
        "{what}: the error says why, got {error}"
    );
}

// ---------------------------------------------------------------------------
// The fake service (a reduced copy of acceptance_t3_1.rs's)
// ---------------------------------------------------------------------------

enum Out {
    Line(Vec<u8>),
    Close,
}

struct Shared {
    /// What `GetState` answers.
    state: Mutex<SessionState>,
    /// Every valid request but `Subscribe`, in order.
    requests: Mutex<Vec<Request>>,
    subscriptions: AtomicUsize,
    subscribers: Mutex<Vec<async_mpsc::UnboundedSender<Out>>>,
}

struct FakeService {
    shared: Arc<Shared>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeService {
    /// Serves `name` until dropped, answering `GetState` with `state`.
    fn start(name: &str, state: SessionState) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            requests: Mutex::new(Vec::new()),
            subscriptions: AtomicUsize::new(0),
            subscribers: Mutex::new(Vec::new()),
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
                let first = match ServerOptions::new().create(&pipe_name) {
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

    /// What `GetState` answers from now on.
    fn set_state(&self, state: SessionState) {
        *lock(&self.shared.state) = state;
    }

    fn requests(&self) -> Vec<Request> {
        lock(&self.shared.requests).clone()
    }

    /// The requests that change something: all but `GetState`.
    fn changes(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| !matches!(request, Request::GetState))
            .collect()
    }

    fn stops(&self) -> Vec<Request> {
        self.requests()
            .into_iter()
            .filter(|request| matches!(request, Request::StopSession { .. }))
            .collect()
    }

    /// Waits until the app has asked for the state `count` times, then gives
    /// it a moment to take in the answer.
    fn wait_for_get_state(&self, count: usize, what: &str) {
        wait_until(what, WAIT, || {
            self.requests()
                .iter()
                .filter(|request| matches!(request, Request::GetState))
                .count()
                >= count
        });
        thread::sleep(SETTLE);
    }

    fn wait_for_subscriptions(&self, count: usize) {
        wait_until(
            &format!("subscription number {count} to the service's events"),
            WAIT,
            || self.shared.subscriptions.load(Ordering::SeqCst) >= count,
        );
    }

    /// Sends `state_changed` with `state` to every subscriber, and makes it
    /// what `GetState` answers.
    fn push_state(&self, state: SessionState) {
        self.set_state(state.clone());
        let id = MessageId::new("ev-state").expect("a valid id");
        let line = encode(&Envelope::new(
            id,
            Message::Event(Event::StateChanged { state }),
        ))
        .expect("an event encodes");
        for subscriber in lock(&self.shared.subscribers).iter() {
            let _ = subscriber.send(Out::Line(line.clone()));
        }
    }

    /// Closes every subscribed connection from the service's side.
    fn drop_subscribers(&self) {
        for subscriber in lock(&self.shared.subscribers).drain(..) {
            let _ = subscriber.send(Out::Close);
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

async fn accept_loop(name: String, shared: Arc<Shared>, first: NamedPipeServer) {
    let mut server = first;
    loop {
        if server.connect().await.is_ok() {
            tokio::spawn(serve(server, Arc::clone(&shared)));
        }
        server = loop {
            match ServerOptions::new().create(&name) {
                Ok(server) => break server,
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
    }
}

fn response_line(id: &MessageId, response: Response) -> Vec<u8> {
    encode(&Envelope::new(id.clone(), Message::Response(response))).expect("a response encodes")
}

/// Answers one connection: `Subscribe` with `Subscribed` (and the events
/// pushed after it), `GetState` with the current state, anything else `Ok`.
async fn serve(mut pipe: NamedPipeServer, shared: Arc<Shared>) {
    let (sender, mut outbox) = async_mpsc::unbounded_channel();
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        tokio::select! {
            read = pipe.read(&mut buffer) => {
                let count = match read {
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
                    let response = match request {
                        Request::Subscribe => {
                            lock(&shared.subscribers).push(sender.clone());
                            shared.subscriptions.fetch_add(1, Ordering::SeqCst);
                            Response::Subscribed
                        }
                        Request::GetState => {
                            lock(&shared.requests).push(request.clone());
                            Response::State { state: lock(&shared.state).clone() }
                        }
                        other => {
                            lock(&shared.requests).push(other.clone());
                            Response::Ok
                        }
                    };
                    if pipe.write_all(&response_line(envelope.id(), response)).await.is_err() {
                        return;
                    }
                }
            }
            out = outbox.recv() => match out {
                Some(Out::Line(line)) => {
                    if pipe.write_all(&line).await.is_err() {
                        return;
                    }
                }
                Some(Out::Close) | None => {
                    let _ = pipe.disconnect();
                    return;
                }
            },
        }
    }
}

// ---------------------------------------------------------------------------
// TR-1: the tooltip
// ---------------------------------------------------------------------------

#[test]
fn the_tooltip_shows_the_phase_and_the_time_left_in_the_interface_s_words() {
    let en = tray_texts(en_texts());
    let es = tray_texts(es_texts());

    let focus = unlocked_focus();
    assert_eq!(
        tray_view(&focus, &en, Duration::ZERO).tooltip,
        "Keitora: Focus · 25:00"
    );
    assert_eq!(
        tray_view(&focus, &es, Duration::ZERO).tooltip,
        "Keitora: quedan 25:00 · Enfoque",
        "the placeholders are replaced wherever the language puts them"
    );

    let short_break = session(Phase::ShortBreak, 300_000, false, Some(LockKind::None));
    assert_eq!(
        tray_view(&short_break, &en, Duration::ZERO).tooltip,
        "Keitora: Short break · 05:00",
        "minutes have two digits, as on the app's clock"
    );
    let long_break = session(
        Phase::LongBreak,
        900_000,
        false,
        Some(LockKind::UntilTimerEnds),
    );
    assert_eq!(
        tray_view(&long_break, &es, Duration::ZERO).tooltip,
        "Keitora: quedan 15:00 · Descanso largo"
    );
    let long_focus = session(Phase::Focus, 5_400_000, false, Some(LockKind::None));
    assert_eq!(
        tray_view(&long_focus, &en, Duration::ZERO).tooltip,
        "Keitora: Focus · 90:00",
        "minutes past 59 aren't wrapped into hours, as on the app's clock"
    );
}

#[test]
fn the_time_left_counts_down_locally_from_the_last_state_and_stops_at_zero() {
    let en = tray_texts(en_texts());
    let focus = unlocked_focus();

    for (elapsed, shown) in [
        (Duration::from_millis(500), "25:00"),
        (Duration::from_secs(1), "24:59"),
        (Duration::from_millis(1_001), "24:59"),
        (Duration::from_secs(61), "23:59"),
        (Duration::from_secs(24 * 60 + 59), "00:01"),
        (Duration::from_millis(1_499_001), "00:01"),
        // The next state is late: the time stays at 00:00 until it arrives.
        (Duration::from_secs(25 * 60), "00:00"),
        (Duration::from_secs(26 * 60), "00:00"),
        (Duration::MAX, "00:00"),
    ] {
        assert_eq!(
            tray_view(&focus, &en, elapsed).tooltip,
            format!("Keitora: Focus · {shown}"),
            "{elapsed:?} after a state with 25:00 left, rounded up to the second as on the \
             app's clock, never below 00:00"
        );
    }
}

#[test]
fn a_paused_session_shows_the_paused_text_with_its_time_frozen() {
    let en = tray_texts(en_texts());
    let es = tray_texts(es_texts());
    let paused = session(Phase::Focus, 1_200_000, true, Some(LockKind::None));

    for elapsed in [Duration::ZERO, Duration::from_secs(600), Duration::MAX] {
        assert_eq!(
            tray_view(&paused, &en, elapsed).tooltip,
            "Keitora: Focus · 20:00 (paused)",
            "a paused session's time doesn't move, {elapsed:?} later"
        );
    }
    assert_eq!(
        tray_view(&paused, &es, Duration::from_secs(30)).tooltip,
        "Keitora: Enfoque en pausa · 20:00"
    );
}

#[test]
fn with_no_session_the_tooltip_shows_the_idle_text() {
    for (texts, idle_text) in [
        (en_texts(), "Keitora: no session"),
        (es_texts(), "Keitora: sin sesión"),
    ] {
        let view = tray_view(&idle(), &tray_texts(texts), Duration::from_secs(5));
        assert_eq!(view.tooltip, idle_text);
        assert!(!view.stop_enabled, "nothing to stop with no session");
    }
}

// ---------------------------------------------------------------------------
// TR-2: when Stop is enabled
// ---------------------------------------------------------------------------

#[test]
fn stop_is_enabled_only_for_an_active_session_without_a_lock() {
    let en = tray_texts(en_texts());
    let random = Some(LockKind::RandomText { len: 8 });
    let strict_lock = Some(LockKind::UntilTimerEnds);
    let none = Some(LockKind::None);

    for (state, enabled, what) in [
        (unlocked_focus(), true, "a focus with no lock"),
        (
            session(Phase::ShortBreak, 300_000, false, none),
            true,
            "a short break with no lock",
        ),
        (
            session(Phase::LongBreak, 900_000, false, none),
            true,
            "a long break with no lock",
        ),
        (
            session(Phase::Focus, 600_000, true, none),
            true,
            "a paused focus with no lock",
        ),
        (strict(Phase::Focus), false, "a strict focus"),
        (strict(Phase::ShortBreak), false, "a strict short break"),
        (strict(Phase::LongBreak), false, "a strict long break"),
        (
            session(Phase::Focus, 600_000, true, strict_lock),
            false,
            "a strict focus reported paused",
        ),
        (
            session(Phase::Focus, 1_000, false, strict_lock),
            false,
            "a strict focus about to end",
        ),
        (
            random_text_focus(),
            false,
            "a focus with a random_text lock",
        ),
        (
            session(Phase::ShortBreak, 300_000, false, random),
            false,
            "a break with a random_text lock",
        ),
        (idle(), false, "no session"),
        (
            session(Phase::Focus, 600_000, false, None),
            false,
            "a session whose lock is unknown",
        ),
    ] {
        assert_eq!(
            tray_view(&state, &en, Duration::ZERO).stop_enabled,
            enabled,
            "Stop session for {what}"
        );
    }
    assert!(
        !tray_view(&strict(Phase::Focus), &en, Duration::MAX).stop_enabled,
        "a strict session stays locked however long ago its state came"
    );
}

// ---------------------------------------------------------------------------
// TR-3: set_tray_texts
// ---------------------------------------------------------------------------

#[test]
fn set_tray_texts_accepts_the_interface_s_texts_and_sends_nothing_to_the_service() {
    let (service, app) = started("texts-accepted", unlocked_focus());

    assert_eq!(app.set_tray_texts(es_texts()), Ok(Value::Null));
    assert_eq!(
        app.set_tray_texts(en_texts()),
        Ok(Value::Null),
        "the texts can be sent again when the language changes"
    );
    let longer = with(
        &es_texts(),
        "tooltip",
        "Keitora · {phase} · quedan {time} para el final",
    );
    assert_eq!(
        app.set_tray_texts(with(&longer, "stop", "Detener la sesión actual")),
        Ok(Value::Null),
        "ordinary lengths are accepted"
    );

    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![],
        "the texts are the app's own: nothing reaches the service"
    );
}

#[test]
fn set_tray_texts_refuses_an_empty_text() {
    let (_service, app) = started("texts-empty", idle());
    for field in TEXT_FIELDS {
        let error = refusal(&app, with(&en_texts(), field, ""), "an empty text");
        assert_validation(&error, field, "empty", &format!("an empty `{field}`"));
    }
}

#[test]
fn set_tray_texts_refuses_a_text_that_is_too_long() {
    let (_service, app) = started("texts-long", idle());
    let long = "x".repeat(1_000);
    for field in TEXT_FIELDS {
        let text = if TEMPLATES.contains(&field) {
            format!("{{phase}} {{time}} {long}")
        } else {
            long.clone()
        };
        let error = refusal(
            &app,
            with(&en_texts(), field, &text),
            "a 1,000-character text",
        );
        assert_validation(
            &error,
            field,
            "too_long",
            &format!("a 1,000-character `{field}`"),
        );
    }
}

#[test]
fn set_tray_texts_refuses_control_characters() {
    let (_service, app) = started("texts-control", idle());
    for control in ['\n', '\r', '\t', '\u{0}', '\u{1b}', '\u{7f}', '\u{85}'] {
        for (field, text) in [
            ("open", format!("Open{control}Keitora")),
            ("focus", format!("Focus{control}")),
            ("tooltip", format!("{{phase}}{control}{{time}}")),
            ("tooltip_idle", format!("{control}Keitora")),
        ] {
            let what = format!("`{field}` with the control character {control:?}");
            let error = refusal(&app, with(&en_texts(), field, &text), &what);
            assert_validation(&error, field, "control_character", &what);
        }
    }
}

#[test]
fn set_tray_texts_refuses_a_template_without_its_placeholders() {
    let (_service, app) = started("texts-placeholders", idle());
    for field in TEMPLATES {
        for text in [
            "Keitora: {phase}",
            "Keitora: {time}",
            "Keitora",
            "Keitora: {Phase} · {Time}",
            "Keitora: phase · time",
        ] {
            let what = format!("`{field}` set to {text:?}");
            let error = refusal(&app, with(&en_texts(), field, text), &what);
            assert_validation(&error, field, "invalid", &what);
        }
    }
}

#[test]
fn set_tray_texts_refuses_missing_or_mistyped_texts() {
    let (service, app) = started("texts-shape", idle());

    for field in TEXT_FIELDS {
        let mut missing = en_texts();
        missing
            .as_object_mut()
            .expect("the texts are an object")
            .remove(field);
        assert!(
            app.set_tray_texts(missing).is_err(),
            "texts without `{field}` are refused"
        );
        let mut mistyped = en_texts();
        mistyped[field] = json!(42);
        assert!(
            app.set_tray_texts(mistyped).is_err(),
            "a `{field}` that isn't a string is refused"
        );
    }
    assert!(
        app.invoke("set_tray_texts", json!({})).is_err(),
        "a call without texts is refused"
    );
    assert!(
        app.set_tray_texts(json!(["Open Keitora"])).is_err(),
        "texts that aren't an object are refused"
    );
    assert_eq!(service.changes(), vec![], "nothing reached the service");
}

#[test]
fn every_tooltip_the_tray_accepts_fits_in_windows_and_keeps_the_time() {
    let (_service, app) = started("texts-fit", idle());
    // The longest time a phase can show: a 120-minute focus.
    let running = session(Phase::Focus, 7_200_000, false, Some(LockKind::None));
    let paused = session(Phase::Focus, 7_200_000, true, Some(LockKind::None));
    let mut accepted = 0_u32;

    for filler in ["a", "é", "🍅"] {
        for template_len in [10, 40, 60, 100, 127, 400] {
            for phase_len in [5, 20, 40, 64, 200] {
                let pad = filler.repeat(template_len);
                let mut texts = en_texts();
                texts["tooltip"] = json!(format!("{pad} {{phase}} {{time}}"));
                texts["tooltip_paused"] = json!(format!("{{time}} {{phase}} {pad}"));
                texts["tooltip_idle"] = json!(pad);
                texts["focus"] = json!(filler.repeat(phase_len));
                if app.set_tray_texts(texts.clone()).is_err() {
                    continue;
                }
                accepted += 1;
                let texts = tray_texts(texts);
                for (state, has_time) in [(&running, true), (&paused, true), (&idle(), false)] {
                    let tooltip = tray_view(state, &texts, Duration::ZERO).tooltip;
                    let units = tooltip.encode_utf16().count();
                    assert!(
                        units <= WINDOWS_TOOLTIP_UNITS,
                        "an accepted template of {template_len} × {filler:?} with a phase of \
                         {phase_len} gives a tooltip of {units} UTF-16 units, more than Windows \
                         shows: {tooltip:?}"
                    );
                    if has_time {
                        assert!(
                            tooltip.contains("120:00"),
                            "the time stays in the tooltip: {tooltip:?}"
                        );
                    }
                }
            }
        }
    }
    assert!(
        accepted >= 3,
        "short texts are accepted in every alphabet (only {accepted} combinations were)"
    );
}

// ---------------------------------------------------------------------------
// TR-4: Stop from the tray
// ---------------------------------------------------------------------------

#[test]
fn stop_from_the_tray_stops_a_session_without_a_lock() {
    let (service, app) = started("stop-unlocked", unlocked_focus());
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    app.pick(TrayAction::Stop);

    wait_until("the tray's stop reaching the service", WAIT, || {
        !service.stops().is_empty()
    });
    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![Request::StopSession { text: None }],
        "one StopSession, with no text, and nothing else"
    );
}

#[test]
fn stop_from_the_tray_never_sends_a_stop_for_a_strict_session() {
    let (service, app) = started("stop-strict", strict(Phase::Focus));
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    app.pick(TrayAction::Stop);
    thread::sleep(OBSERVE);
    assert_eq!(service.stops(), vec![], "no stop for a strict focus");

    service.push_state(strict(Phase::ShortBreak));
    app.next_event();
    thread::sleep(SETTLE);
    app.pick(TrayAction::Stop);
    app.pick(TrayAction::Stop);
    thread::sleep(OBSERVE);
    assert_eq!(service.stops(), vec![], "no stop for a strict break either");

    // Control: once a session without a lock is running, the same item works.
    service.push_state(unlocked_focus());
    app.next_event();
    thread::sleep(SETTLE);
    app.pick(TrayAction::Stop);
    wait_until("the tray's stop reaching the service", WAIT, || {
        !service.stops().is_empty()
    });
    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![Request::StopSession { text: None }],
        "only the stop for the unlocked session reached the service"
    );
}

#[test]
fn stop_from_the_tray_follows_a_state_change_to_strict() {
    let (service, app) = started("stop-turns-strict", unlocked_focus());
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    // The unlocked session ended and a strict one started.
    service.push_state(strict(Phase::Focus));
    app.next_event();
    thread::sleep(SETTLE);
    app.pick(TrayAction::Stop);

    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![],
        "the tray judges Stop on the latest state, which is strict"
    );
}

#[test]
fn stop_from_the_tray_sends_nothing_for_a_random_text_lock_or_with_no_session() {
    let (service, app) = started("stop-random-idle", random_text_focus());
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    app.pick(TrayAction::Stop);
    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![],
        "a random_text lock needs the typed text, which only the window asks for"
    );

    service.push_state(idle());
    app.next_event();
    thread::sleep(SETTLE);
    app.pick(TrayAction::Stop);
    thread::sleep(OBSERVE);
    assert_eq!(service.changes(), vec![], "nothing to stop with no session");
}

#[test]
fn the_tray_reads_the_state_again_when_its_subscription_reconnects() {
    let (service, app) = started("stop-reconnect", unlocked_focus());
    service.wait_for_subscriptions(1);
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    // While the app is cut off, the session becomes strict; no event tells it.
    service.set_state(strict(Phase::Focus));
    service.drop_subscribers();
    service.wait_for_subscriptions(2);
    service.wait_for_get_state(
        2,
        "the app asking for the state again when its subscription reconnects",
    );

    app.pick(TrayAction::Stop);
    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![],
        "after reconnecting, the tray judges Stop on the state it read again, which is strict"
    );
}

// ---------------------------------------------------------------------------
// TR-5: Quit from the tray
// ---------------------------------------------------------------------------

#[test]
fn quit_from_the_tray_sends_nothing_to_the_service() {
    let (service, app) = started("quit", unlocked_focus());
    service.wait_for_get_state(1, "the app asking for the state when it subscribes");

    // The mock runtime can't exit (its `request_exit` panics); what matters
    // here is what Quit sends before it ends the app.
    let handle = app.handle().clone();
    let _ = catch_unwind(AssertUnwindSafe(|| {
        handle_tray_action(&handle, TrayAction::Quit);
    }));

    thread::sleep(OBSERVE);
    assert_eq!(
        service.changes(),
        vec![],
        "Quit ends the interface only: the session and the blocking go on"
    );
}

// ---------------------------------------------------------------------------
// TR-6: closing the window hides it
// ---------------------------------------------------------------------------

#[test]
fn closing_the_main_window_keeps_the_app_running() {
    let pipe = unique_pipe_name("close");
    let _service = FakeService::start(&pipe, unlocked_focus());
    let app = configure(mock_builder(), trusting(&pipe))
        .build(mock_context(noop_assets()))
        .expect("the app builds");
    let window = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .expect("the main window builds");

    let exit_requests = Arc::new(AtomicUsize::new(0));
    let (ready_sender, ready) = mpsc::channel::<()>();
    let (verdict_sender, verdict) = mpsc::channel::<(bool, usize)>();
    let (done_sender, done) = mpsc::channel::<()>();
    let seen = Arc::clone(&exit_requests);
    let checker = thread::spawn(move || {
        let started = ready.recv_timeout(WAIT).is_ok();
        if started {
            // What the custom title bar's close button does.
            let _ = window.close();
            thread::sleep(CLOSE_OBSERVE);
        }
        let _ = verdict_sender.send((started, seen.load(Ordering::SeqCst)));
        // Ends the test's event loop.
        let _ = window.destroy();
        if let Err(RecvTimeoutError::Timeout) = done.recv_timeout(WAIT) {
            eprintln!(
                "closing_the_main_window_keeps_the_app_running: the app didn't end within \
                 {WAIT:?} of its last window being destroyed (does it prevent the exit Tauri \
                 requests then?); aborting so the test run doesn't hang"
            );
            std::process::abort();
        }
    });

    app.run(move |_, event| match event {
        RunEvent::Ready => {
            let _ = ready_sender.send(());
        }
        RunEvent::ExitRequested { .. } => {
            exit_requests.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    });

    let (started, exits_after_close) = verdict
        .recv_timeout(WAIT)
        .expect("the checker reports what it saw");
    drop(done_sender);
    checker.join().expect("the checker ends");
    assert!(started, "the app started its event loop");
    assert_eq!(
        exits_after_close, 0,
        "closing the main window hides it to the tray: the app must keep running, and only \
         Quit Keitora ends it"
    );
}

// ---------------------------------------------------------------------------
// TR-7: configure doesn't rely on being the only setup
// ---------------------------------------------------------------------------

#[test]
fn event_forwarding_still_works_when_the_caller_adds_its_own_setup() {
    for caller_setup_first in [true, false] {
        let order = if caller_setup_first {
            "before"
        } else {
            "after"
        };
        let pipe = unique_pipe_name(&format!("setup-{order}"));
        let service = FakeService::start(&pipe, idle());
        let caller_setup_ran = Arc::new(AtomicBool::new(false));
        let ran = Arc::clone(&caller_setup_ran);
        let caller_setup =
            move |_: &mut App<MockRuntime>| -> Result<(), Box<dyn std::error::Error>> {
                ran.store(true, Ordering::SeqCst);
                Ok(())
            };
        let builder = if caller_setup_first {
            configure(mock_builder().setup(caller_setup), trusting(&pipe))
        } else {
            configure(mock_builder(), trusting(&pipe)).setup(caller_setup)
        };
        let app = TestApp::start(builder);

        service.wait_for_subscriptions(1);
        service.push_state(strict(Phase::Focus));
        let event = app.next_event();
        assert_eq!(
            event.get("type").and_then(Value::as_str),
            Some("state_changed"),
            "with the caller's setup {order} configure, the service's events still reach the \
             interface: {event}"
        );
        assert!(
            caller_setup_ran.load(Ordering::SeqCst),
            "the caller's own setup, {order} configure, still runs"
        );
    }
}
