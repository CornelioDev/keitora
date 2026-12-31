// SPDX-License-Identifier: MIT OR Apache-2.0

//! The named-pipe server that the desktop app and the native messaging host
//! talk to ([`PIPE_NAME`], `docs/architecture.md`, "IPC protocol").
//!
//! Clients are untrusted ([`docs/threat-model.md`]), so the server:
//!
//! - creates the pipe with an explicit DACL, [`pipe_sddl`]: `SYSTEM`, the
//!   interactive user with the client's rights only, and the account the
//!   service itself runs as;
//! - rejects remote clients (`PIPE_REJECT_REMOTE_CLIENTS`);
//! - creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so it
//!   fails to start if someone else already serves the name;
//! - checks every incoming frame with `keitora-ipc` ([`FrameReader`] and
//!   [`decode`]): a bad frame is answered with a typed error and never reaches
//!   the [`RequestHandler`], and the connection stays usable (ADR-0014);
//! - serves at most [`MAX_CONNECTIONS`] clients at once and slows a client
//!   that sends more than [`REQUESTS_PER_SECOND`] requests a second (after a
//!   burst of [`REQUEST_BURST`]) instead of failing it;
//! - never lets a client that doesn't read hurt the rest: what is waiting to
//!   be written to a connection is capped at [`MAX_PENDING_BYTES`], and a
//!   connection over the cap is closed.
//!
//! For `StartSession`, `ListInstalledApps` and `ListAppsToClose` only, the
//! server also identifies the client: the user and session of the token Windows
//! captured when the client opened the pipe, read on a short-lived thread
//! that impersonates it at the identification level ([`ClientIdentity`],
//! `keitora_sys::named_pipe::client_token`), never anything the client
//! sends. The handler binds a session to that identity (ADR-0018), and lists
//! that user's programs for the app picker (ADR-0020) and those a session
//! would close (ADR-0042).
//!
//! `ReportExtension`, the browser extension's heartbeat (T-4.6), goes to
//! [`RequestHandler::report_extension`] with a [`Reporter`]: the
//! connection's number, the client's process id
//! (`keitora_sys::named_pipe::client_process_id`) and its identity, so that
//! the handler can tell from the process tree which browser started the
//! client. When a connection closes, the handler hears of it
//! ([`RequestHandler::connection_closed`]).
//!
//! The server owns `Subscribe`: it answers [`Response::Subscribed`] itself
//! and sends every event given to [`PipeServer::publish`] to the connections
//! that subscribed. Every other valid request goes to the handler, which
//! decides the response. The handler is where the strict-mode rules live; the
//! server only guarantees that what reaches it is a valid request.
//!
//! The server runs on a thread of its own, with a single-threaded tokio
//! runtime; handler calls run on that runtime's blocking pool, so a slow one
//! doesn't stop the other connections. The pipe is in byte mode, because the
//! frames are lines of text and may be far longer than a pipe message.
//!
//! Warnings that a client can cause as often as it likes, such as a refused
//! connection, are logged at most once a minute each ([`RepeatedWarning`]).
//!
//! [`docs/threat-model.md`]: https://github.com/CornelioDev/keitora/blob/main/docs/threat-model.md

use std::collections::HashMap;
use std::io;
use std::os::windows::io::{AsHandle as _, OwnedHandle};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use keitora_ipc::{
    Envelope, Event, FrameReader, Message, MessageId, ProtocolError, Request, Response, decode,
    encode,
};
use keitora_sys::named_pipe::{CLIENT_ACCESS, client_process_id, client_token, create_server};
use keitora_sys::security::{SecurityDescriptor, Token, current_process_sid};
use tokio::io::{AsyncReadExt, AsyncWriteExt, WriteHalf};
use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
use tokio::runtime::Builder;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::Instant;

use crate::logging::RepeatedWarning;

/// The name of the service's pipe.
pub const PIPE_NAME: &str = r"\\.\pipe\keitora";

/// The pipe's DACL in SDDL for a service running as `service_sid`, protected
/// against inheritance (`P`):
///
/// - `SYSTEM` (`SY`): full access;
/// - the interactive user (`IU`): [`CLIENT_ACCESS`] (`0x12019b`) and nothing
///   more. That is everything a client needs, without `FILE_APPEND_DATA`,
///   which on a pipe is `FILE_CREATE_PIPE_INSTANCE`, the right to serve the
///   pipe's name;
/// - `service_sid`, when it isn't `SYSTEM`'s: full access, so the service can
///   create the instances it serves clients on. It is an account of the
///   developer under `--console`, and a narrower ACE wouldn't protect the
///   pipe from it: what matters is the right to create instances, which the
///   service needs, and as the usual owner of the pipe (the default owner of
///   a non-elevated user's token is the user) it has `READ_CONTROL` and
///   `WRITE_DAC` whatever the DACL says.
///
/// No one else is granted anything: not Everyone, Authenticated Users, Users,
/// Anonymous nor Network. Administrators get no ACE of their own; they can
/// still take ownership, as they can of any object.
///
/// Installed, the service runs as `SYSTEM`, so no ACE grants a user the right
/// to create an instance and no process of the interactive user can serve the
/// pipe's name or use up its instances (findings M1 and M1b). With
/// `--console`, the service runs as the interactive user, so that user's own
/// ACE grants it that right again: the development mode keeps the exposure by
/// design, since the service can't create its instances otherwise.
///
/// Windows checks `FILE_CREATE_PIPE_INSTANCE` in `CreateNamedPipeW` only, not
/// when a client opens the pipe's other end (measured on Windows 11 26200), so
/// this DACL is what closes M1 and M1b; clients still ask for no more than
/// [`CLIENT_ACCESS`] as defense in depth.
///
/// `service_sid` is the SID of the service's own token, as
/// [`keitora_sys::security::current_process_sid`] reports it. A string that
/// isn't a SID in that text form is left out of the DACL instead of being
/// pasted into it, which makes the service fail to start rather than widen the
/// DACL.
///
/// The descriptor sets no owner (`O:`), so the pipe's owner is the default
/// owner of the service's token. Naming one would fail for a process that
/// may not assign it: an unprivileged process can't make `SYSTEM` the owner
/// (`ERROR_INVALID_OWNER`).
#[must_use]
pub fn pipe_sddl(service_sid: &str) -> String {
    let mut sddl = format!("D:P(A;;FA;;;SY)(A;;0x{CLIENT_ACCESS:x};;;IU)");
    if is_sid(service_sid) && service_sid != SYSTEM_SID {
        sddl.push_str("(A;;FA;;;");
        sddl.push_str(service_sid);
        sddl.push(')');
    }
    sddl
}

/// The SID the service runs under once it is installed.
const SYSTEM_SID: &str = "S-1-5-18";

/// The longest a SID's text can be: `S-1-`, an identifier authority and up to
/// 15 sub-authorities, each at most 10 digits and a separator.
const MAX_SID_TEXT: usize = 190;

/// Whether `text` is a SID in the text form Windows writes, such as
/// `S-1-5-21-1-2-3-1001`: `S-1-` and then decimal numbers separated by `-`.
/// Only such a string may be put in the DACL, or in the registry path of a
/// profile (`crate::apps`), so that nothing else can be smuggled into them.
pub(crate) fn is_sid(text: &str) -> bool {
    let Some(authorities) = text.strip_prefix("S-1-") else {
        return false;
    };
    !authorities.is_empty()
        && text.len() <= MAX_SID_TEXT
        && authorities
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
}

/// The most clients served at the same time. A connection beyond this is
/// closed right away. 64 is twice what the desktop app, the native messaging
/// host and a few tools need, and bounds memory: each connection may hold
/// up to a frame being read ([`keitora_ipc::MAX_FRAME_LEN`]) and
/// [`MAX_PENDING_BYTES`] waiting to be written.
pub const MAX_CONNECTIONS: usize = 64;

/// How many requests a connection may send in a burst before it is slowed.
pub const REQUEST_BURST: u32 = 100;

/// The sustained requests per second a connection may send. A client that
/// sends more is not failed: the server reads its next frame later, so the
/// pipe fills and the client waits. The UI polls far less than this.
pub const REQUESTS_PER_SECOND: u32 = 50;

/// The most bytes that may wait to be written to one connection, responses
/// and events together. A client that lets more pile up (by not reading) is
/// disconnected. It holds the largest frame twice.
pub const MAX_PENDING_BYTES: usize = 2 * keitora_ipc::MAX_FRAME_LEN;

/// How many instances of the pipe wait for a client at the same time. A
/// client that finds none gets `ERROR_PIPE_BUSY` until a new one is made, so
/// a few wait, and each is replaced as soon as a client takes it.
const LISTENERS: usize = 4;

/// The most instances of the pipe that may exist at once, set on every
/// instance: the connections being served ([`MAX_CONNECTIONS`]), the
/// [`LISTENERS`] waiting for a client, and up to [`LISTENERS`] more that exist
/// for a moment because the next instance is made before a refused client's
/// is dropped. Anything beyond that is refused by Windows, so the count
/// can't grow without bound.
const MAX_INSTANCES: usize = MAX_CONNECTIONS + 2 * LISTENERS;

/// Bytes read from a pipe at a time.
const READ_CHUNK: usize = 64 * 1024;

/// Size of the pipe's in and out buffers.
const PIPE_BUFFER: u32 = 64 * 1024;

/// Threads for handler calls.
const BLOCKING_THREADS: usize = 16;

/// How long a stopping server waits for handler calls in progress.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How long to wait before trying again to create a pipe instance that failed.
const RETRY_DELAY: Duration = Duration::from_millis(500);

/// Answers the valid requests that reach the server, other than `Subscribe`.
///
/// Calls may come from several connections at once, on the threads of a pool,
/// and may block (for example on the database).
pub trait RequestHandler: Send + Sync + 'static {
    /// Handles one request that already passed `keitora-ipc`'s validation.
    fn handle(&self, request: Request) -> Response;

    /// Handles one request from the pipe client `client`: whoever opened
    /// the connection, as Windows identifies it, never what the client says.
    ///
    /// The server identifies the client only for the three requests whose
    /// effect depends on who sends them: `StartSession` (the session is
    /// bound to its starter, ADR-0018), `ListInstalledApps` (the client's
    /// own Start Menu and running programs, ADR-0020) and `ListAppsToClose`
    /// (the client's own running programs, ADR-0042). For every other
    /// request, and when the client can't be identified, `client` is
    /// `None`. The default ignores it and calls [`RequestHandler::handle`].
    fn handle_from(&self, client: Option<&ClientIdentity>, request: Request) -> Response {
        let _ = client;
        self.handle(request)
    }

    /// Handles the browser extension's heartbeat, `ReportExtension`, from
    /// `reporter`, the pipe client as Windows identifies it; never from
    /// [`RequestHandler::handle`]. A client the server can't identify is
    /// answered `not_permitted` without reaching the handler. The default
    /// refuses every report (`not_permitted`).
    fn report_extension(&self, reporter: &Reporter, site_access: bool) -> Response {
        let _ = (reporter, site_access);
        Response::Error {
            error: ProtocolError::NotPermitted,
        }
    }

    /// The connection numbered `connection` closed. Called once per
    /// connection that ends while the server runs, after its last request
    /// was answered. The default does nothing.
    fn connection_closed(&self, connection: u64) {
        let _ = connection;
    }
}

/// The client of a connection that sent `ReportExtension`, as Windows
/// identifies it: never anything the client says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reporter {
    /// The connection's number, unique while the server runs.
    pub connection: u64,
    /// The id of the process that opened the client end
    /// (`keitora_sys::named_pipe::client_process_id`). It may name another
    /// process once the client has exited, so the handler checks it.
    pub process_id: u32,
    /// The user and session of the client's token.
    pub identity: ClientIdentity,
}

/// A connection beyond [`MAX_CONNECTIONS`] was refused.
static TOO_MANY_CONNECTIONS: RepeatedWarning = RepeatedWarning::new();

/// A client couldn't be identified, as when it opens the pipe at the anonymous
/// level.
static UNIDENTIFIED_CLIENT: RepeatedWarning = RepeatedWarning::new();

/// A client's process id couldn't be read.
static NO_CLIENT_PROCESS_ID: RepeatedWarning = RepeatedWarning::new();

/// Who a pipe client is: the user and the Terminal Services session of the
/// token Windows captured when the client opened the pipe
/// ([`keitora_sys::named_pipe::client_token`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientIdentity {
    /// The token user's SID, in text form, such as `S-1-5-21-…-1001`.
    pub sid: String,
    /// The Terminal Services session the client runs in.
    pub session_id: u32,
}

impl ClientIdentity {
    /// The identity of `token`.
    ///
    /// # Errors
    ///
    /// The Win32 error if the token can't be read.
    pub fn of_token(token: &Token) -> io::Result<Self> {
        Ok(Self {
            sid: token.user_sid()?,
            session_id: token.session_id()?,
        })
    }

    /// The identity of the current process: who a request handled in the
    /// process itself, without a pipe, comes from.
    ///
    /// # Errors
    ///
    /// The Win32 error if the process's token can't be read.
    pub fn of_current_process() -> io::Result<Self> {
        Self::of_token(&Token::of_current_process()?)
    }

    /// The identity of the client of the server end `pipe`, or `None`, with
    /// the failure logged, if it can't be read.
    fn of_pipe_client(pipe: &OwnedHandle) -> Option<Self> {
        let identity = client_token(pipe.as_handle()).and_then(|token| Self::of_token(&token));
        match identity {
            Ok(identity) => Some(identity),
            Err(error) => {
                if let Some(suppressed) = UNIDENTIFIED_CLIENT.allow(std::time::Instant::now()) {
                    tracing::warn!(suppressed, "couldn't identify a pipe client: {error}");
                }
                None
            }
        }
    }
}

/// Why a [`PipeServer`] couldn't start.
#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    /// The server's thread or runtime couldn't be created.
    #[error("couldn't start the pipe server's runtime")]
    Runtime(#[source] io::Error),
    /// The pipe's security descriptor couldn't be built.
    #[error("couldn't build the pipe's security descriptor")]
    Security(#[source] io::Error),
    /// The pipe couldn't be created, for instance because another process
    /// already serves its name.
    #[error("couldn't create the pipe {name}")]
    Create {
        /// The name of the pipe.
        name: String,
        /// Why.
        #[source]
        source: io::Error,
    },
}

/// A running pipe server. Dropping it stops it, like [`shutdown`](Self::shutdown).
#[derive(Debug)]
pub struct PipeServer {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    /// Creates the pipe `pipe_name` and serves it on a background thread
    /// until [`shutdown`](Self::shutdown) or drop. Production code passes
    /// [`PIPE_NAME`]; tests pass a name of their own.
    ///
    /// # Errors
    ///
    /// Returns [`PipeError`] if the runtime or the security descriptor can't
    /// be made, or if the pipe can't be created as its first instance, which
    /// is the case when its name is already served.
    pub fn start(pipe_name: &str, handler: Arc<dyn RequestHandler>) -> Result<Self, PipeError> {
        let shared = Arc::new(Shared::default());
        let (stop, stop_rx) = watch::channel(false);
        let (ready_tx, ready_rx) = mpsc::channel();
        let name = pipe_name.to_owned();
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("keitora-pipe".to_owned())
            .spawn(move || run(&name, handler, thread_shared, stop_rx, &ready_tx))
            .map_err(PipeError::Runtime)?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                shared,
                stop,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err(PipeError::Runtime(io::Error::other(
                    "the pipe server's thread ended before it was ready",
                )))
            }
        }
    }

    /// Sends `event` to every subscribed connection, in the order of the
    /// calls. It never waits for a client: a connection with too much
    /// waiting to be written ([`MAX_PENDING_BYTES`]) is closed instead.
    pub fn publish(&self, event: Event) {
        let sequence = self.shared.next_event.fetch_add(1, Ordering::Relaxed);
        let Ok(id) = MessageId::new(&format!("ev-{sequence}")) else {
            return;
        };
        let envelope = Envelope::new(id, Message::Event(event));
        let bytes: Arc<[u8]> = match encode(&envelope) {
            Ok(bytes) => bytes.into(),
            Err(error) => {
                tracing::error!(%error, "couldn't encode an event");
                return;
            }
        };
        let mut subscribers = self.shared.subscribers();
        subscribers.retain(|_, outbox| outbox.push(Arc::clone(&bytes)));
    }

    /// Stops serving and closes every connection and the pipe.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// State shared by the server's handle and its connections.
#[derive(Debug, Default)]
struct Shared {
    /// The connections that subscribed, by connection number.
    subscribers: Mutex<HashMap<u64, Arc<Outbox>>>,
    /// Numbers the events' ids.
    next_event: AtomicU64,
}

impl Shared {
    fn subscribers(&self) -> MutexGuard<'_, HashMap<u64, Arc<Outbox>>> {
        // A poisoned lock only means a thread panicked while holding it; the
        // map is still a valid map.
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// What waits to be written to one connection.
#[derive(Debug)]
struct Outbox {
    /// Frames for the connection's writer, in order.
    frames: UnboundedSender<Arc<[u8]>>,
    /// Bytes in `frames` that the writer hasn't finished writing.
    pending: AtomicUsize,
    /// Wakes the connection to close it.
    close: Notify,
}

impl Outbox {
    fn new() -> (Arc<Self>, UnboundedReceiver<Arc<[u8]>>) {
        let (frames, receiver) = unbounded_channel();
        let outbox = Arc::new(Self {
            frames,
            pending: AtomicUsize::new(0),
            close: Notify::new(),
        });
        (outbox, receiver)
    }

    /// Queues `frame`. Returns `false`, and closes the connection, if that
    /// would leave more than [`MAX_PENDING_BYTES`] waiting.
    fn push(&self, frame: Arc<[u8]>) -> bool {
        let length = frame.len();
        let before = self.pending.fetch_add(length, Ordering::AcqRel);
        if before.saturating_add(length) > MAX_PENDING_BYTES || self.frames.send(frame).is_err() {
            self.pending.fetch_sub(length, Ordering::AcqRel);
            self.close.notify_one();
            return false;
        }
        true
    }
}

/// A token bucket for the requests of one connection. It never refuses: it
/// says how long to wait before the next request is read.
#[derive(Debug)]
struct RateLimiter {
    /// Millionths of a request available now.
    tokens: u64,
    /// When `tokens` was last brought up to date.
    updated: Instant,
}

/// One request, in millionths.
const REQUEST_COST: u64 = 1_000_000;

impl RateLimiter {
    fn new(now: Instant) -> Self {
        Self {
            tokens: u64::from(REQUEST_BURST).saturating_mul(REQUEST_COST),
            updated: now,
        }
    }

    /// Takes one request's worth at `now`. Returns how long the caller must
    /// wait before using it: zero while the burst lasts.
    fn take(&mut self, now: Instant) -> Duration {
        let capacity = u64::from(REQUEST_BURST).saturating_mul(REQUEST_COST);
        let rate = u64::from(REQUESTS_PER_SECOND);
        let elapsed = u64::try_from(now.saturating_duration_since(self.updated).as_micros())
            .unwrap_or(u64::MAX);
        // `rate` requests a second is `rate` millionths of a request per
        // microsecond.
        self.tokens = self
            .tokens
            .saturating_add(elapsed.saturating_mul(rate))
            .min(capacity);
        self.updated = self.updated.max(now);
        if let Some(left) = self.tokens.checked_sub(REQUEST_COST) {
            self.tokens = left;
            return Duration::ZERO;
        }
        let missing = REQUEST_COST.saturating_sub(self.tokens);
        let wait = Duration::from_micros(missing.div_ceil(rate.max(1)));
        // After the wait the token is there and used; account for it now.
        self.tokens = 0;
        self.updated = self.updated.max(now).checked_add(wait).unwrap_or(now);
        wait
    }
}

/// The body of the server's thread.
fn run(
    name: &str,
    handler: Arc<dyn RequestHandler>,
    shared: Arc<Shared>,
    stop: watch::Receiver<bool>,
    ready: &mpsc::Sender<Result<(), PipeError>>,
) {
    let runtime = match Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .max_blocking_threads(BLOCKING_THREADS)
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = ready.send(Err(PipeError::Runtime(error)));
            return;
        }
    };
    runtime.block_on(async {
        // The DACL names the account the service runs as, so that it can
        // create its instances without granting that right to the interactive
        // user (see `pipe_sddl`).
        let security = match current_process_sid()
            .and_then(|sid| SecurityDescriptor::from_sddl(&pipe_sddl(&sid)))
        {
            Ok(security) => security,
            Err(error) => {
                let _ = ready.send(Err(PipeError::Security(error)));
                return;
            }
        };
        // The first instance claims the name; the others only have to exist.
        let mut waiting = Vec::new();
        for index in 0..LISTENERS {
            match create_instance(name, &security, index == 0) {
                Ok(pipe) => waiting.push(pipe),
                Err(source) => {
                    let _ = ready.send(Err(PipeError::Create {
                        name: name.to_owned(),
                        source,
                    }));
                    return;
                }
            }
        }
        let _ = ready.send(Ok(()));
        let acceptor = Arc::new(Acceptor {
            name: name.to_owned(),
            security,
            handler,
            shared,
            slots: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            connections: AtomicU64::new(0),
            stop: stop.clone(),
        });
        for pipe in waiting {
            tokio::spawn(Arc::clone(&acceptor).accept_loop(pipe));
        }
        let mut stop = stop;
        stopped(&mut stop).await;
    });
    // Dropping the runtime drops every connection, which closes the pipes.
    runtime.shutdown_timeout(SHUTDOWN_GRACE);
}

/// One instance of the pipe, with the DACL and without remote clients.
fn create_instance(
    name: &str,
    security: &SecurityDescriptor,
    first: bool,
) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .pipe_mode(PipeMode::Byte)
        .access_inbound(true)
        .access_outbound(true)
        .reject_remote_clients(true)
        .max_instances(MAX_INSTANCES)
        .in_buffer_size(PIPE_BUFFER)
        .out_buffer_size(PIPE_BUFFER);
    create_server(&options, name, security)
}

/// What the tasks that wait for clients share.
struct Acceptor {
    name: String,
    security: SecurityDescriptor,
    handler: Arc<dyn RequestHandler>,
    shared: Arc<Shared>,
    /// One permit per connection being served.
    slots: Arc<Semaphore>,
    /// Numbers the connections.
    connections: AtomicU64,
    stop: watch::Receiver<bool>,
}

impl Acceptor {
    /// Waits for clients on `first` and on the instances it makes after it,
    /// and starts a task for each client, until the server stops.
    async fn accept_loop(self: Arc<Self>, first: NamedPipeServer) {
        let mut listener = Some(first);
        loop {
            let Some(waiting) = listener.take() else {
                // The last attempt to create an instance failed; try again
                // soon.
                let mut stop = self.stop.clone();
                tokio::select! {
                    () = stopped(&mut stop) => return,
                    () = tokio::time::sleep(RETRY_DELAY) => {}
                }
                listener = self.new_instance();
                continue;
            };
            let mut stop = self.stop.clone();
            let connected = tokio::select! {
                () = stopped(&mut stop) => return,
                result = waiting.connect() => result,
            };
            // The next instance is made before the client is handed over, so
            // the pipe is not left without this one waiting.
            listener = self.new_instance();
            if let Err(error) = connected {
                tracing::debug!(%error, "a client failed to connect");
                continue;
            }
            let Ok(permit) = Arc::clone(&self.slots).try_acquire_owned() else {
                if let Some(suppressed) = TOO_MANY_CONNECTIONS.allow(std::time::Instant::now()) {
                    tracing::warn!(suppressed, "too many connections, one was refused");
                }
                continue;
            };
            let number = self.connections.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(serve(
                number,
                waiting,
                permit,
                Arc::clone(&self.handler),
                Arc::clone(&self.shared),
                stop,
            ));
        }
    }

    fn new_instance(&self) -> Option<NamedPipeServer> {
        match create_instance(&self.name, &self.security, false) {
            Ok(pipe) => Some(pipe),
            Err(error) => {
                tracing::error!(%error, "couldn't create a pipe instance");
                None
            }
        }
    }
}

/// Completes when the server is told to stop (or is gone).
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stopping| *stopping).await;
}

/// Serves one client until it leaves, is closed, or the server stops.
async fn serve(
    number: u64,
    pipe: NamedPipeServer,
    permit: OwnedSemaphorePermit,
    handler: Arc<dyn RequestHandler>,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    // A second handle to this connection, to identify its client later;
    // without one, the client is never identified.
    let identity_handle = pipe.as_handle().try_clone_to_owned().ok().map(Arc::new);
    let (mut reader, writer) = tokio::io::split(pipe);
    let (outbox, frames) = Outbox::new();
    let writer = tokio::spawn(write_frames(writer, frames, Arc::clone(&outbox)));

    let mut connection = Connection {
        number,
        outbox: Arc::clone(&outbox),
        handler: Arc::clone(&handler),
        shared: Arc::clone(&shared),
        identity_handle,
    };
    let mut frames = FrameReader::new();
    let mut limiter = RateLimiter::new(Instant::now());
    let mut chunk = vec![0_u8; READ_CHUNK];
    'connection: loop {
        let count = tokio::select! {
            () = stopped(&mut stop) => break,
            () = outbox.close.notified() => break,
            read = reader.read(&mut chunk) => match read {
                Ok(0) | Err(_) => break,
                Ok(count) => count,
            },
        };
        let Some(bytes) = chunk.get(..count) else {
            break;
        };
        for item in frames.push(bytes) {
            let wait = limiter.take(Instant::now());
            if !wait.is_zero() {
                tokio::select! {
                    () = stopped(&mut stop) => break 'connection,
                    () = outbox.close.notified() => break 'connection,
                    () = tokio::time::sleep(wait) => {}
                }
            }
            if !connection.handle(item).await {
                break 'connection;
            }
        }
    }
    shared.subscribers().remove(&number);
    writer.abort();
    handler.connection_closed(number);
    drop(permit);
}

/// What the reading side of one connection needs to answer frames.
struct Connection {
    number: u64,
    outbox: Arc<Outbox>,
    handler: Arc<dyn RequestHandler>,
    shared: Arc<Shared>,
    /// A handle to the pipe, for identifying the client.
    identity_handle: Option<Arc<OwnedHandle>>,
}

impl Connection {
    /// Answers one frame. Returns `false` if the connection must close.
    async fn handle(&mut self, item: Result<Vec<u8>, ProtocolError>) -> bool {
        let (reply, subscribe) = match item {
            Err(error) => (error_envelope(error), false),
            Ok(frame) => match decode(&frame) {
                Err(rejected) => (Some(rejected.into_response()), false),
                Ok(envelope) => self.answer(envelope).await,
            },
        };
        let Some(reply) = reply else { return false };
        let sent = match encode(&reply) {
            Ok(bytes) => self.outbox.push(bytes.into()),
            Err(error) => {
                tracing::error!(%error, "couldn't encode a response");
                true
            }
        };
        // Subscribed only after the answer is queued, so the first event the
        // client gets comes after `Subscribed`.
        if sent && subscribe {
            self.shared
                .subscribers()
                .insert(self.number, Arc::clone(&self.outbox));
        }
        sent
    }

    /// The answer to `ReportExtension`: the client is identified on the
    /// blocking pool, then the handler decides. A client that can't be
    /// identified is answered `not_permitted`.
    async fn report_extension(&self, site_access: bool) -> Response {
        let handler = Arc::clone(&self.handler);
        let identity_handle = self.identity_handle.clone();
        let connection = self.number;
        let handled = tokio::task::spawn_blocking(move || {
            let reporter = identity_handle.as_deref().and_then(|pipe| {
                let process_id = match client_process_id(pipe.as_handle()) {
                    Ok(id) => id,
                    Err(error) => {
                        let now = std::time::Instant::now();
                        if let Some(suppressed) = NO_CLIENT_PROCESS_ID.allow(now) {
                            tracing::warn!(
                                suppressed,
                                "couldn't read a pipe client's process id: {error}"
                            );
                        }
                        return None;
                    }
                };
                let identity = ClientIdentity::of_pipe_client(pipe)?;
                Some(Reporter {
                    connection,
                    process_id,
                    identity,
                })
            });
            match reporter {
                Some(reporter) => handler.report_extension(&reporter, site_access),
                None => Response::Error {
                    error: ProtocolError::NotPermitted,
                },
            }
        });
        handled.await.unwrap_or_else(|_| {
            tracing::error!("the request handler panicked");
            Response::Error {
                error: ProtocolError::Internal,
            }
        })
    }

    /// The response to a decoded message, and whether it subscribes.
    async fn answer(&self, envelope: Envelope) -> (Option<Envelope>, bool) {
        let id = envelope.id().clone();
        let (response, subscribe) = match envelope.message() {
            Message::Request(Request::Subscribe) => (Response::Subscribed, true),
            Message::Request(Request::ReportExtension { site_access }) => {
                (self.report_extension(*site_access).await, false)
            }
            Message::Request(request) => {
                let handler = Arc::clone(&self.handler);
                let request = request.clone();
                // Only a start (ADR-0018), the app picker's list (ADR-0020) and
                // the apps a session would close (ADR-0042) depend on who
                // sends them.
                let identity_handle = match request {
                    Request::StartSession { .. }
                    | Request::ListInstalledApps { .. }
                    | Request::ListAppsToClose { .. } => self.identity_handle.clone(),
                    _ => None,
                };
                let handled = tokio::task::spawn_blocking(move || {
                    let client = identity_handle
                        .as_deref()
                        .and_then(ClientIdentity::of_pipe_client);
                    handler.handle_from(client.as_ref(), request)
                });
                match handled.await {
                    Ok(response) => (response, false),
                    Err(_) => {
                        tracing::error!("the request handler panicked");
                        (
                            Response::Error {
                                error: ProtocolError::Internal,
                            },
                            false,
                        )
                    }
                }
            }
            // A client may only send requests.
            Message::Response(_) | Message::Event(_) => (
                Response::Error {
                    error: ProtocolError::Malformed,
                },
                false,
            ),
        };
        (
            Some(Envelope::new(id, Message::Response(response))),
            subscribe,
        )
    }
}

/// An error response for a frame that has no id to answer under.
fn error_envelope(error: ProtocolError) -> Option<Envelope> {
    let id = MessageId::new("unknown").ok()?;
    Some(Envelope::new(
        id,
        Message::Response(Response::Error { error }),
    ))
}

/// Writes queued frames to the client, in order.
async fn write_frames(
    mut writer: WriteHalf<NamedPipeServer>,
    mut frames: UnboundedReceiver<Arc<[u8]>>,
    outbox: Arc<Outbox>,
) {
    while let Some(frame) = frames.recv().await {
        let written = writer.write_all(&frame).await;
        outbox.pending.fetch_sub(frame.len(), Ordering::AcqRel);
        if written.is_err() {
            outbox.close.notify_one();
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(length: usize) -> Arc<[u8]> {
        vec![0_u8; length].into()
    }

    #[test]
    fn the_burst_is_free_then_requests_wait() {
        let start = Instant::now();
        let mut limiter = RateLimiter::new(start);
        for _ in 0..REQUEST_BURST {
            assert_eq!(limiter.take(start), Duration::ZERO);
        }
        let wait = limiter.take(start);
        assert_eq!(
            wait,
            Duration::from_micros(1_000_000 / u64::from(REQUESTS_PER_SECOND))
        );
    }

    #[test]
    fn waits_add_up_at_the_sustained_rate() {
        let start = Instant::now();
        let mut limiter = RateLimiter::new(start);
        let mut total = Duration::ZERO;
        for _ in 0..REQUEST_BURST {
            limiter.take(start);
        }
        // The caller honors each wait before asking again.
        let mut now = start;
        for _ in 0..REQUESTS_PER_SECOND {
            let wait = limiter.take(now);
            total += wait;
            now += wait;
        }
        assert_eq!(total, Duration::from_secs(1));
    }

    #[test]
    fn tokens_come_back_with_time_up_to_the_burst() {
        let start = Instant::now();
        let mut limiter = RateLimiter::new(start);
        for _ in 0..REQUEST_BURST {
            limiter.take(start);
        }
        let later = start + Duration::from_secs(3600);
        for _ in 0..REQUEST_BURST {
            assert_eq!(limiter.take(later), Duration::ZERO);
        }
        assert!(!limiter.take(later).is_zero());
    }

    #[test]
    fn an_outbox_over_its_cap_refuses_and_closes() {
        let (outbox, mut frames) = Outbox::new();
        assert!(outbox.push(frame(MAX_PENDING_BYTES)));
        assert!(!outbox.push(frame(1)));
        assert_eq!(outbox.pending.load(Ordering::SeqCst), MAX_PENDING_BYTES);
        assert_eq!(
            frames.try_recv().expect("the first frame").len(),
            MAX_PENDING_BYTES
        );
        assert!(frames.try_recv().is_err());
    }

    #[test]
    fn an_outbox_whose_writer_is_gone_refuses() {
        let (outbox, frames) = Outbox::new();
        drop(frames);
        assert!(!outbox.push(frame(10)));
        assert_eq!(outbox.pending.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_instance_limit_covers_connections_and_listeners() {
        assert_eq!(MAX_INSTANCES, 72);
    }

    #[test]
    fn the_security_descriptor_text_is_valid() {
        let sid = current_process_sid().expect("the process has a SID");
        for service_sid in [SYSTEM_SID, sid.as_str()] {
            SecurityDescriptor::from_sddl(&pipe_sddl(service_sid)).expect("the pipe's SDDL parses");
        }
    }

    #[test]
    fn the_interactive_user_gets_the_client_mask_only() {
        let sddl = pipe_sddl(SYSTEM_SID);
        assert_eq!(sddl, "D:P(A;;FA;;;SY)(A;;0x12019b;;;IU)");
        // `FILE_APPEND_DATA`, that is `FILE_CREATE_PIPE_INSTANCE`.
        assert_eq!(CLIENT_ACCESS & 0x0000_0004, 0);
    }

    #[test]
    fn a_service_that_is_not_system_gets_an_ace_of_its_own() {
        let sddl = pipe_sddl("S-1-5-21-1-2-3-1001");
        assert_eq!(
            sddl,
            "D:P(A;;FA;;;SY)(A;;0x12019b;;;IU)(A;;FA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    #[test]
    fn only_a_sid_reaches_the_dacl() {
        for text in [
            "",
            "SY",
            "IU",
            "S-1-5-21-1-2-3-1001)(A;;FA;;;WD",
            "S-1-5-21-1-2-3-1001;;;WD",
            "s-1-5-18",
            "S-1-",
        ] {
            assert!(!is_sid(text), "{text} must not be taken for a SID");
            assert_eq!(
                pipe_sddl(text),
                "D:P(A;;FA;;;SY)(A;;0x12019b;;;IU)",
                "{text} must not add an ACE"
            );
        }
        assert!(is_sid("S-1-5-18"));
        assert!(is_sid("S-1-5-21-1-2-3-1001"));
    }
}
