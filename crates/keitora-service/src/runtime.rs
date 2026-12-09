// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the service does once it has started, the same in service and
//! console mode (ADR-0019):
//!
//! 1. It claims the pipe [`PIPE_NAME`] first, before anything can fail,
//!    with a handler that answers every request with the `internal` error
//!    until the engine exists, so that no other process can serve the
//!    name meanwhile. If the pipe can't be created, for instance because
//!    another process serves its name, it keeps running and tries again
//!    every [`PIPE_RETRY`]: what the engine enforces must never depend on
//!    the pipe (ADR-0015).
//! 2. It opens the store in the data folder and creates the
//!    [`ServiceEngine`] with the service's one [`SystemClock`], the only
//!    clock it ever creates; the engine restores the stored session before
//!    it is served. If the store can't be opened or its snapshot read, there
//!    is no engine: the pipe goes on answering `internal`, nothing writes
//!    the store, and it tries again after [`STORE_RETRY_FIRST`], a delay
//!    that doubles after each failure up to [`STORE_RETRY_MAX`]. Once the
//!    engine exists, the pipe's handler serves it: the same pipe server goes
//!    on, so the name is never free.
//! 3. It starts the [`ProcessMonitor`] on the engine, for the [`Owner`] its
//!    mode gives: whoever started the session in service mode, its own
//!    user under `--console`. If the monitor can't start, it tries again
//!    every tick.
//! 4. It calls [`ServiceEngine::tick`] every [`TICK_INTERVAL`] until it is
//!    told to stop; a tick that panics is logged, and the next one runs.
//!    Each tick also checks that the monitor's scans still finish
//!    ([`ProcessMonitor::check_progress`]).
//! 5. When told to stop, it closes the pipe, stops the monitor and saves a
//!    last checkpoint.
//!
//! Opening the store runs on the main loop, so while SQLite waits for a lock
//! another process holds on the database (up to its busy timeout, 5 s), a
//! stop request waits too.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use keitora_core::clock::Clock;
use keitora_ipc::{Event, ProtocolError, Request, Response};
use keitora_sys::console::StopKey;

use crate::clock::SystemClock;
use crate::engine::{self, EngineStartError, EventSink, ServiceEngine};
use crate::error_chain;
use crate::monitor::{Owner, ProcessMonitor};
use crate::pipe::{ClientIdentity, PIPE_NAME, PipeServer, RequestHandler};
use crate::store::Store;

/// How often the engine is ticked.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);

/// How long the service waits before trying again to create a pipe that it
/// couldn't. A whole number of [`TICK_INTERVAL`]s.
pub const PIPE_RETRY: Duration = Duration::from_secs(5);

/// How long the service waits before trying again to start its engine, the
/// first time the store can't be opened or its snapshot read. The delay
/// doubles after each further failure. A whole number of
/// [`TICK_INTERVAL`]s.
pub const STORE_RETRY_FIRST: Duration = Duration::from_secs(1);

/// The longest the service waits between two attempts to start its engine.
/// A whole number of [`TICK_INTERVAL`]s.
pub const STORE_RETRY_MAX: Duration = Duration::from_secs(30);

/// Why the service stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The Service Control Manager sent a stop or shutdown request.
    ServiceControl,
    /// Console mode: standard input reached its end or couldn't be read.
    StdinClosed,
    /// Console mode: the user pressed a stop key.
    Key(StopKey),
    /// Every sender of stop requests is gone, so none can come any more.
    NoStopSource,
}

impl fmt::Display for StopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceControl => f.write_str("the Service Control Manager asked it to"),
            Self::StdinClosed => f.write_str("standard input was closed"),
            Self::Key(key) => write!(f, "{key} was pressed"),
            Self::NoStopSource => f.write_str("nothing can ask it to stop any more"),
        }
    }
}

/// Runs the service, with its files in `data_dir`, until a [`StopReason`]
/// arrives on `stop`, and returns it.
///
/// The process monitor ends `owner`'s blocked processes; with no `owner`,
/// as when console mode can't read its own user, it doesn't run, and
/// nothing is ended.
///
/// With no `data_dir`, as when `%ProgramData%` isn't set, there is never an
/// engine: the pipe answers every request with the `internal` error (see
/// the [module documentation](self)). If every sender of `stop` is dropped,
/// it returns [`StopReason::NoStopSource`] rather than run with no way to
/// stop.
pub fn run(
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<Owner>,
) -> StopReason {
    run_on(PIPE_NAME, stop, data_dir, owner.as_ref())
}

/// [`run`], serving the pipe `pipe_name`: the unit tests serve a name of
/// their own.
fn run_on(
    pipe_name: &str,
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<&Owner>,
) -> StopReason {
    tracing::info!("running");
    if data_dir.is_none() {
        tracing::error!(
            "no data folder, so the service runs without its engine and answers every request \
             with an error"
        );
    }
    if owner.is_none() {
        tracing::error!("no user to enforce on, so the process monitor doesn't run");
    }
    // The service's one clock: no client chooses, moves or replaces it.
    let clock: Arc<dyn Clock + Send + Sync> = Arc::new(SystemClock::new());
    let handler = Arc::new(EngineSlot::default());
    let events = Arc::new(PipeEvents::default());
    let mut pipe_retry = Retry::default();
    let mut store_retry = Retry::default();
    let mut engine: Option<Arc<ServiceEngine>> = None;
    let mut monitor: Option<ProcessMonitor> = None;
    let mut monitor_failed = false;
    let reason = loop {
        // The pipe first, so that its name is held while the store opens.
        if !events.is_serving() && pipe_retry.is_due() {
            if events.serve(pipe_name, &handler, pipe_retry.failures) {
                pipe_retry.succeeded();
            } else {
                pipe_retry.failed(PIPE_RETRY);
            }
        }
        if engine.is_none()
            && let Some(data_dir) = data_dir
            && store_retry.is_due()
        {
            match start_engine(data_dir, &clock, &events) {
                Ok(started) => {
                    if store_retry.failures > 0 {
                        tracing::info!(
                            failures = store_retry.failures,
                            "the engine started; the service serves it"
                        );
                    }
                    store_retry.succeeded();
                    handler.install(&started);
                    engine = Some(started);
                }
                Err(failure) => {
                    let delay = store_retry_delay(store_retry.failures.saturating_add(1));
                    if store_retry.failures == 0 {
                        tracing::error!(
                            "{failure}, so the service runs without its engine, answers every \
                             request with an error and tries again, first in {} s",
                            delay.as_secs()
                        );
                    } else {
                        tracing::debug!(
                            "the engine still can't start, trying again in {} s: {failure}",
                            delay.as_secs()
                        );
                    }
                    store_retry.failed(delay);
                }
            }
        }
        if let Some(engine) = &engine {
            if monitor.is_none()
                && let Some(owner) = owner
            {
                monitor = start_monitor(engine, owner, &mut monitor_failed);
            }
            if catch_unwind(AssertUnwindSafe(|| engine.tick())).is_err() {
                tracing::error!("a tick of the engine panicked; the next one runs as usual");
            }
            if let Some(monitor) = monitor.as_mut() {
                monitor.check_progress();
            }
        }
        match stop.recv_timeout(TICK_INTERVAL) {
            Ok(reason) => break reason,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break StopReason::NoStopSource,
        }
    };
    events.stop_serving();
    if let Some(monitor) = monitor {
        monitor.shutdown();
    }
    if let Some(engine) = engine
        && catch_unwind(AssertUnwindSafe(|| engine.checkpoint())).is_err()
    {
        tracing::error!("the last checkpoint panicked");
    }
    tracing::info!("stopping: {reason}");
    reason
}

/// Opens the store in `data_dir` and creates the engine on it, which
/// restores the stored session, with `clock` and `events` as its sink.
///
/// # Errors
///
/// Why it couldn't, described for the logs: a store error by its own
/// message only, never SQLite's text or a stored value.
fn start_engine(
    data_dir: &Path,
    clock: &Arc<dyn Clock + Send + Sync>,
    events: &Arc<PipeEvents>,
) -> Result<Arc<ServiceEngine>, String> {
    let store = Store::open(data_dir)
        .map_err(|error| format!("couldn't open the database ({})", engine::describe(&error)))?;
    let sink: Arc<dyn EventSink> = Arc::<PipeEvents>::clone(events);
    match ServiceEngine::new(store, Arc::clone(clock), sink) {
        Ok(engine) => Ok(Arc::new(engine)),
        Err(EngineStartError::LoadSnapshot(error)) => Err(format!(
            "couldn't read the stored engine snapshot ({})",
            engine::describe(&error)
        )),
        Err(error) => Err(error_chain(&error)),
    }
}

/// Starts the process monitor on `engine` for `owner`, or returns `None` if
/// it can't. `failed` says whether the attempt before failed too, so that
/// only the first failure of a row is logged as an error.
fn start_monitor(
    engine: &Arc<ServiceEngine>,
    owner: &Owner,
    failed: &mut bool,
) -> Option<ProcessMonitor> {
    match ProcessMonitor::start(Arc::clone(engine), owner.clone()) {
        Ok(monitor) => {
            *failed = false;
            Some(monitor)
        }
        Err(error) => {
            if *failed {
                tracing::debug!(
                    "still couldn't start the process monitor: {}",
                    error_chain(&error)
                );
            } else {
                tracing::error!(
                    "couldn't start the process monitor, trying again every tick: {}",
                    error_chain(&error)
                );
            }
            *failed = true;
            None
        }
    }
}

/// When to try again something that failed, counted in ticks of the main
/// loop.
#[derive(Debug, Default)]
struct Retry {
    /// How many attempts in a row failed.
    failures: u32,
    /// How many ticks to let pass before the next attempt.
    wait: u64,
}

impl Retry {
    /// Whether to try now; if not, one tick of the wait passes.
    fn is_due(&mut self) -> bool {
        if self.wait == 0 {
            return true;
        }
        self.wait = self.wait.saturating_sub(1);
        false
    }

    /// Records a failed attempt: the next one is due `delay` later.
    fn failed(&mut self, delay: Duration) {
        self.failures = self.failures.saturating_add(1);
        self.wait = ticks(delay).saturating_sub(1);
    }

    /// Records an attempt that worked.
    fn succeeded(&mut self) {
        *self = Self::default();
    }
}

/// `delay` in whole [`TICK_INTERVAL`]s, at least one.
fn ticks(delay: Duration) -> u64 {
    delay
        .as_secs()
        .checked_div(TICK_INTERVAL.as_secs())
        .unwrap_or(1)
        .max(1)
}

/// How long to wait after `failures` attempts in a row to start the engine
/// failed: [`STORE_RETRY_FIRST`] after the first, twice as long after each
/// further one, never more than [`STORE_RETRY_MAX`].
fn store_retry_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(31);
    let factor = 1_u32.checked_shl(doublings).unwrap_or(u32::MAX);
    STORE_RETRY_FIRST
        .saturating_mul(factor)
        .min(STORE_RETRY_MAX)
}

/// What the pipe serves: the engine once it exists, and until then the
/// `internal` error for every request, so that the service holds the pipe's
/// name while it can't open its store. The engine is set once and never
/// replaced, so the pipe server that answered `internal` goes on to serve
/// it, and the name is never free in between.
#[derive(Debug, Default)]
struct EngineSlot {
    /// The engine, once created.
    engine: OnceLock<Arc<ServiceEngine>>,
}

impl EngineSlot {
    /// Serves `engine` from now on. Only the first engine is ever served;
    /// the service creates one.
    fn install(&self, engine: &Arc<ServiceEngine>) {
        if self.engine.set(Arc::clone(engine)).is_err() {
            tracing::error!("a second engine was created; the first one is still served");
        }
    }
}

/// The answer to every request while there is no engine.
fn engine_down() -> Response {
    Response::Error {
        error: ProtocolError::Internal,
    }
}

impl RequestHandler for EngineSlot {
    fn handle(&self, request: Request) -> Response {
        self.engine
            .get()
            .map_or_else(engine_down, |engine| engine.handle(request))
    }

    fn handle_from(&self, client: Option<&ClientIdentity>, request: Request) -> Response {
        self.engine
            .get()
            .map_or_else(engine_down, |engine| engine.handle_from(client, request))
    }
}

/// Sends the engine's events to the subscribers of the pipe server, while
/// one runs; events published while none does reach no one.
#[derive(Debug, Default)]
struct PipeEvents {
    /// The running pipe server, if any.
    server: Mutex<Option<PipeServer>>,
}

impl PipeEvents {
    /// The server, behind its lock. A panic while it was held changes
    /// nothing a later call relies on.
    fn server(&self) -> MutexGuard<'_, Option<PipeServer>> {
        self.server.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a pipe server runs.
    fn is_serving(&self) -> bool {
        self.server().is_some()
    }

    /// Starts serving `handler` on `pipe_name`. Returns whether it could.
    /// `failures` is how many attempts in a row failed before, so that only
    /// the first failure of a row is logged as a warning.
    fn serve(&self, pipe_name: &str, handler: &Arc<EngineSlot>, failures: u32) -> bool {
        let handler: Arc<dyn RequestHandler> = Arc::<EngineSlot>::clone(handler);
        match PipeServer::start(pipe_name, handler) {
            Ok(server) => {
                *self.server() = Some(server);
                tracing::info!("serving clients on the pipe");
                true
            }
            Err(error) if failures == 0 => {
                tracing::warn!(
                    "couldn't serve the pipe, trying again every {} s: {}",
                    PIPE_RETRY.as_secs(),
                    error_chain(&error)
                );
                false
            }
            Err(error) => {
                tracing::debug!("still couldn't serve the pipe: {}", error_chain(&error));
                false
            }
        }
    }

    /// Stops the pipe server, if one runs.
    fn stop_serving(&self) {
        // Taken out first, so that the lock isn't held while the server
        // waits for the requests in progress, which may publish events.
        let server = self.server().take();
        if let Some(server) = server {
            server.shutdown();
        }
    }
}

impl EventSink for PipeEvents {
    fn publish(&self, event: Event) {
        if let Some(server) = &*self.server() {
            server.publish(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    /// A pipe name of this test's own, so that no test serves the real one.
    fn test_pipe(test_name: &str) -> String {
        format!(
            r"\\.\pipe\keitora-runtime-unit-{test_name}-{}",
            std::process::id()
        )
    }

    #[test]
    fn run_returns_the_first_stop_reason() {
        let (sender, receiver) = mpsc::channel();
        sender
            .send(StopReason::StdinClosed)
            .expect("the receiver is alive");
        sender
            .send(StopReason::ServiceControl)
            .expect("the receiver is alive");
        assert_eq!(
            run_on(&test_pipe("first-reason"), &receiver, None, None),
            StopReason::StdinClosed
        );
    }

    #[test]
    fn run_returns_when_nothing_can_stop_it_any_more() {
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        assert_eq!(
            run_on(&test_pipe("no-stop-source"), &receiver, None, None),
            StopReason::NoStopSource
        );
    }

    #[test]
    fn stop_reasons_read_as_sentences() {
        assert_eq!(
            StopReason::Key(StopKey::CtrlBreak).to_string(),
            "Ctrl+Break was pressed"
        );
    }

    #[test]
    fn events_with_no_server_go_nowhere() {
        let events = PipeEvents::default();
        assert!(!events.is_serving());
        events.publish(Event::BlocklistChanged {
            id: "work".to_owned(),
        });
        events.stop_serving();
        assert!(!events.is_serving());
    }

    #[test]
    fn the_retries_are_whole_ticks() {
        for delay in [PIPE_RETRY, STORE_RETRY_FIRST, STORE_RETRY_MAX] {
            assert!(delay >= TICK_INTERVAL);
            assert_eq!(delay.subsec_nanos(), 0);
        }
        assert_eq!(TICK_INTERVAL.subsec_nanos(), 0);
    }

    #[test]
    fn the_store_is_retried_ever_later_up_to_the_cap() {
        let delays: Vec<u64> = (1..=8)
            .map(|failures| store_retry_delay(failures).as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(store_retry_delay(u32::MAX), STORE_RETRY_MAX);
        assert_eq!(store_retry_delay(0), STORE_RETRY_FIRST);
    }

    #[test]
    fn a_retry_is_due_after_its_delay_in_ticks() {
        let mut retry = Retry::default();
        assert!(retry.is_due(), "the first attempt is due at once");
        retry.failed(Duration::from_secs(3));
        assert_eq!(retry.failures, 1);
        // Two ticks pass without an attempt; the third tick tries again.
        assert!(!retry.is_due());
        assert!(!retry.is_due());
        assert!(retry.is_due());
        retry.failed(TICK_INTERVAL);
        assert!(
            retry.is_due(),
            "a one-tick delay tries again at the next tick"
        );
        retry.succeeded();
        assert_eq!(retry.failures, 0);
    }

    #[test]
    fn an_engine_whose_store_cant_be_opened_isnt_created() {
        // A file where the data folder should be: the store can't create it.
        let blocker = std::env::temp_dir().join(format!(
            "keitora-runtime-unit-blocker-{}",
            std::process::id()
        ));
        std::fs::write(&blocker, b"not a folder").expect("writes the file");
        let clock: Arc<dyn Clock + Send + Sync> = Arc::new(SystemClock::new());
        let events = Arc::new(PipeEvents::default());
        let failure = start_engine(&blocker.join("data"), &clock, &events)
            .expect_err("no engine without a store");
        let _ = std::fs::remove_file(&blocker);
        assert!(
            failure.starts_with("couldn't open the database"),
            "{failure}"
        );
    }

    #[test]
    fn without_an_engine_every_request_is_an_internal_error() {
        let slot = EngineSlot::default();
        for request in [
            Request::GetState,
            Request::StopSession { text: None },
            Request::DeleteBlocklist {
                id: "work".to_owned(),
            },
        ] {
            assert_eq!(slot.handle(request.clone()), engine_down());
            assert_eq!(slot.handle_from(None, request), engine_down());
        }
        assert_eq!(
            engine_down(),
            Response::Error {
                error: ProtocolError::Internal
            }
        );
    }
}
