// SPDX-License-Identifier: MIT OR Apache-2.0

//! A fake Keitora service for the native messaging host's acceptance tests:
//! it serves a pipe of its own, with a unique name, from the test process,
//! records every byte and frame a client writes to it, and answers as the
//! test says.
//!
//! Being this process, it runs as the user running the tests, which is the
//! server a debug build of the host trusts (ADR-0021). A test points a
//! debug build of the host at it with `KEITORA_NMH_PIPE` (see `native.rs`).
//!
//! It answers with the golden frames of `keitora-ipc`'s wire fixture
//! (`crates/keitora-ipc/tests/acceptance/wire_v1.json`), under the request's
//! id, unless the test gives a handler of its own.
//!
//! The desktop app's acceptance tests include it too
//! (`apps/desktop/src-tauri/tests/acceptance_t4_6.rs`, with
//! `#[path = "../../../../crates/keitora-nmh/tests/acceptance_nmh/fake_service.rs"]`).
//!
//! This file is under `tests/acceptance_nmh/`, so it is an acceptance test
//! (`**/tests/acceptance*`): only the QA engineer changes it, in a `test(`
//! commit of its own.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_ipc::{Envelope, FrameReader, Message, Request, decode, encode};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{mpsc as async_mpsc, oneshot};

/// The protocol's wire fixture (T-2.3), shared with `keitora-ipc`.
const GOLDEN: &str = include_str!("../../../keitora-ipc/tests/acceptance/wire_v1.json");

/// Every golden frame of the fixture, by name.
pub(crate) fn golden_frames() -> Vec<(String, Value)> {
    let entries: Vec<Value> = serde_json::from_str(GOLDEN).expect("the wire fixture parses");
    entries
        .into_iter()
        .map(|entry| {
            let name = entry["name"].as_str().expect("a name").to_owned();
            (name, entry["frame"].clone())
        })
        .collect()
}

/// The golden frame `name`, with its id replaced by `id`.
pub(crate) fn golden(name: &str, id: &str) -> Value {
    let (_, mut frame) = golden_frames()
        .into_iter()
        .find(|(candidate, _)| candidate == name)
        .unwrap_or_else(|| panic!("no golden frame named {name}"));
    frame["id"] = Value::String(id.to_owned());
    frame
}

/// `frame` as one line of compact JSON ending in `\n`, as the service
/// writes frames.
pub(crate) fn line(frame: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(frame).expect("JSON serializes");
    bytes.push(b'\n');
    bytes
}

/// What the fake writes back for one request: whole lines, each ending in
/// `\n`.
pub(crate) type Handler = Arc<dyn Fn(&Envelope) -> Vec<Vec<u8>> + Send + Sync>;

/// The answers of the real service, from the golden frames: `State` to
/// `GetState`, `Blocklist` to `GetBlocklist`, `Subscribed` to `Subscribe`,
/// and `Ok` to anything else.
pub(crate) fn default_answer(request: &Envelope) -> Vec<Vec<u8>> {
    let id = request.id().as_str();
    let name = match request.message() {
        Message::Request(Request::GetState) => "res_state",
        Message::Request(Request::GetBlocklist { .. }) => "res_blocklist",
        Message::Request(Request::Subscribe) => "res_subscribed",
        _ => "res_ok",
    };
    vec![line(&golden(name, id))]
}

#[derive(Default)]
struct Record {
    bytes: usize,
    frames: Vec<Vec<u8>>,
    accepted: usize,
    open: usize,
}

enum Out {
    Line(Vec<u8>),
    Close,
}

struct Shared {
    record: Mutex<Record>,
    outboxes: Mutex<Vec<async_mpsc::UnboundedSender<Out>>>,
    handler: Mutex<Handler>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A unique pipe name for the test `test`.
pub(crate) fn unique_pipe_name(test: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        r"\\.\pipe\keitora-nmh-test-{}-{n}-{test}",
        std::process::id()
    )
}

fn options(first: bool) -> ServerOptions {
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).max_instances(8);
    options
}

async fn accept_loop(name: String, shared: Arc<Shared>, first: NamedPipeServer) {
    let mut server = first;
    loop {
        if server.connect().await.is_ok() {
            tokio::spawn(serve(server, Arc::clone(&shared)));
        }
        server = loop {
            match options(false).create(&name) {
                Ok(server) => break server,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
    }
}

async fn serve(mut pipe: NamedPipeServer, shared: Arc<Shared>) {
    let (sender, mut outbox) = async_mpsc::unbounded_channel();
    lock(&shared.outboxes).push(sender);
    {
        let mut record = lock(&shared.record);
        record.accepted = record.accepted.checked_add(1).expect("few connections");
        record.open = record.open.checked_add(1).expect("few connections");
    }
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    'connection: loop {
        tokio::select! {
            read = pipe.read(&mut buffer) => {
                let count = match read {
                    Ok(0) | Err(_) => break 'connection,
                    Ok(count) => count,
                };
                {
                    let mut record = lock(&shared.record);
                    record.bytes = record.bytes.checked_add(count).expect("few bytes");
                }
                for frame in reader.push(buffer.get(..count).expect("in range")) {
                    let lines = match frame {
                        Ok(frame) => {
                            lock(&shared.record).frames.push(frame.clone());
                            match decode(&frame) {
                                Ok(envelope) if matches!(envelope.message(), Message::Request(_)) => {
                                    let handler = Arc::clone(&lock(&shared.handler));
                                    handler(&envelope)
                                }
                                Ok(_) => Vec::new(),
                                Err(rejected) => vec![
                                    encode(&rejected.into_response()).expect("an error encodes"),
                                ],
                            }
                        }
                        Err(_) => Vec::new(),
                    };
                    for line in lines {
                        if pipe.write_all(&line).await.is_err() {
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
    let mut record = lock(&shared.record);
    record.open = record.open.checked_sub(1).expect("one close per open");
}

/// A server of the protocol on a pipe of its own, run by this test
/// process, until dropped.
pub(crate) struct FakeService {
    shared: Arc<Shared>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FakeService {
    /// Serves `name`, answering with [`default_answer`]. Fails the test if
    /// something else already serves it.
    pub(crate) fn start(name: &str) -> Self {
        let default: Handler = Arc::new(default_answer);
        let shared = Arc::new(Shared {
            record: Mutex::new(Record::default()),
            outboxes: Mutex::new(Vec::new()),
            handler: Mutex::new(default),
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
                let first = match options(true).create(&pipe_name) {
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
            .unwrap_or_else(|error| {
                panic!("couldn't serve {name} (is something else serving it?): {error}")
            });
        Self {
            shared,
            shutdown: Some(shutdown),
            thread: Some(thread),
        }
    }

    /// Answers every later request with what `handler` returns.
    pub(crate) fn answer_with(
        &self,
        handler: impl Fn(&Envelope) -> Vec<Vec<u8>> + Send + Sync + 'static,
    ) {
        *lock(&self.shared.handler) = Arc::new(handler);
    }

    /// How many bytes clients have written to it, in all.
    pub(crate) fn bytes_received(&self) -> usize {
        lock(&self.shared.record).bytes
    }

    /// Every frame clients have written to it, in order, without its `\n`.
    pub(crate) fn frames(&self) -> Vec<Vec<u8>> {
        lock(&self.shared.record).frames.clone()
    }

    /// How many connections it has accepted.
    pub(crate) fn connections(&self) -> usize {
        lock(&self.shared.record).accepted
    }

    /// How many connections are open now.
    pub(crate) fn open_connections(&self) -> usize {
        lock(&self.shared.record).open
    }

    /// Waits at most `limit` until no connection is open.
    pub(crate) fn wait_until_no_connection_is_open(&self, limit: Duration) {
        let start = Instant::now();
        while self.open_connections() > 0 {
            assert!(
                start.elapsed() < limit,
                "{} connection(s) still open {limit:?} later",
                self.open_connections()
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Writes `bytes` (whole lines) to every open connection.
    pub(crate) fn push(&self, bytes: &[u8]) {
        for outbox in lock(&self.shared.outboxes).iter() {
            let _ = outbox.send(Out::Line(bytes.to_vec()));
        }
    }

    /// Closes every open connection from the service's side.
    pub(crate) fn close_connections(&self) {
        for outbox in lock(&self.shared.outboxes).iter() {
            let _ = outbox.send(Out::Close);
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
