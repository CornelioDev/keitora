// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser's side of native messaging, for the acceptance tests of the
//! native messaging host (T-4.1 and later F4 tasks): it starts
//! `keitora-nmh.exe` as Chrome and Edge do and talks to it over its standard
//! input and output.
//!
//! # Reuse
//!
//! A test file includes it, right after `#![cfg(test)]`, with
//!
//! ```text
//! #[path = "acceptance_nmh/native.rs"]
//! mod native;
//! ```
//!
//! from `crates/keitora-nmh/tests/`, or with
//! `#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]` from
//! another crate's tests (the end-to-end test in `keitora-service` does, as
//! only that crate can start the real service). It names no binary itself:
//! [`Host::spawn`] takes the host's path. A file that doesn't use every item
//! silences `dead_code` on the declaration with `#[expect(dead_code, reason
//! = "…")]`.
//!
//! This file is under `tests/acceptance_nmh/`, so it is an acceptance test
//! (`**/tests/acceptance*`): only the QA engineer changes it, in a `test(`
//! commit of its own.
//!
//! # Native messaging framing
//!
//! Each message is a 4-byte length in native byte order (little-endian on
//! every Windows machine Keitora runs on), then that many bytes of UTF-8
//! JSON. Chrome never accepts a message over 1 MiB ([`BROWSER_MAX`]) from a
//! host, so the reader here fails the test on a longer one instead of reading
//! it.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// The name of the native messaging host, in its manifests and the
/// registry.
pub(crate) const HOST_NAME: &str = "io.github.corneliodev.keitora";

/// The environment variable that names the pipe a debug build of the host
/// connects to instead of `\\.\pipe\keitora`. Release builds ignore it.
pub(crate) const PIPE_ENV: &str = "KEITORA_NMH_PIPE";

/// The environment variable that, set to `system`, makes a debug build of
/// the host trust only the installed service's pipe, as a release build
/// does. It can only make the rule stricter. Release builds ignore it.
pub(crate) const TRUST_ENV: &str = "KEITORA_NMH_TRUST";

/// The largest message Chrome accepts from a host: 1 MiB.
pub(crate) const BROWSER_MAX: usize = 1_048_576;

/// The id of the extension the tests pretend to be: 32 letters `a` to `p`,
/// as Chrome and Edge make them.
pub(crate) const EXTENSION_ID: &str = "abcdefghijklmnopabcdefghijklmnop";

/// How long a test waits for something that should happen.
pub(crate) const WAIT: Duration = Duration::from_secs(20);

/// How long the host may take to exit once it has reason to.
pub(crate) const EXIT_LIMIT: Duration = Duration::from_secs(10);

/// How long something must not happen to count as not happening.
pub(crate) const OBSERVE: Duration = Duration::from_secs(1);

/// `body` as one native message: its length, little-endian, then itself.
pub(crate) fn native_message(body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).expect("a message body fits a u32 length");
    let mut message = length.to_le_bytes().to_vec();
    message.extend_from_slice(body);
    message
}

/// `value` as compact JSON bytes.
pub(crate) fn json_bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).expect("JSON serializes")
}

/// `body` parsed as JSON.
pub(crate) fn parse(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or_else(|error| {
        panic!(
            "the host wrote a message that isn't JSON ({error}): {}",
            String::from_utf8_lossy(body.get(..body.len().min(200)).expect("in range"))
        )
    })
}

/// What the host wrote to its standard output, as the reader thread saw it.
enum FromHost {
    Message(Vec<u8>),
    /// The host closed its standard output (it exited).
    End,
    /// The host broke the framing: the reason.
    Broken(String),
}

/// What [`Host::receive`] got.
#[derive(Debug)]
pub(crate) enum Received {
    /// One message's body.
    Message(Vec<u8>),
    /// The host closed its standard output.
    Ended,
    /// Nothing came in time.
    TimedOut,
}

/// A running `keitora-nmh.exe`, started as the browser starts it, killed
/// when dropped if it still runs.
pub(crate) struct Host {
    child: Child,
    stdin: Option<ChildStdin>,
    from_host: Receiver<FromHost>,
    /// Messages read while looking for another one.
    skipped: VecDeque<Vec<u8>>,
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Host {
    /// Starts the host at `binary` as Chrome does on Windows: with the
    /// caller's origin and `--parent-window=0` as its arguments, its three
    /// standard streams piped, and neither [`PIPE_ENV`] nor [`TRUST_ENV`]
    /// set; `configure` may then change the command (environment, working
    /// folder).
    pub(crate) fn spawn(binary: &Path, configure: impl FnOnce(&mut Command)) -> Self {
        assert!(
            binary.is_file(),
            "{} doesn't exist; build it first (`cargo build -p keitora-nmh`, which \
             `cargo test --workspace` does)",
            binary.display()
        );
        let mut command = Command::new(binary);
        command
            .arg(format!("chrome-extension://{EXTENSION_ID}/"))
            .arg("--parent-window=0")
            .env_remove(PIPE_ENV)
            .env_remove(TRUST_ENV)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure(&mut command);
        let mut child = command.spawn().expect("the native messaging host starts");
        let stdin = child.stdin.take();
        let mut stdout = child.stdout.take().expect("the host's stdout is piped");
        let mut stderr_pipe = child.stderr.take().expect("the host's stderr is piped");

        let (sender, from_host) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut length = [0_u8; 4];
                if stdout.read_exact(&mut length).is_err() {
                    let _ = sender.send(FromHost::End);
                    return;
                }
                let length = usize::try_from(u32::from_le_bytes(length)).expect("fits");
                if length > BROWSER_MAX {
                    let _ = sender.send(FromHost::Broken(format!(
                        "the host wrote a message of {length} bytes; Chrome refuses any over \
                         {BROWSER_MAX}"
                    )));
                    return;
                }
                let mut body = vec![0_u8; length];
                if stdout.read_exact(&mut body).is_err() {
                    let _ = sender.send(FromHost::Broken(format!(
                        "the host's output ended inside a message of {length} bytes"
                    )));
                    return;
                }
                if sender.send(FromHost::Message(body)).is_err() {
                    return;
                }
            }
        });

        let stderr = Arc::new(Mutex::new(Vec::new()));
        let collected = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            while let Ok(count) = stderr_pipe.read(&mut chunk) {
                if count == 0 {
                    return;
                }
                collected
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(chunk.get(..count).expect("in range"));
            }
        });

        Self {
            child,
            stdin,
            from_host,
            skipped: VecDeque::new(),
            stderr,
        }
    }

    /// Writes `bytes` to the host's standard input as they are.
    pub(crate) fn try_write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::other("the host's standard input is closed"))?;
        stdin.write_all(bytes)?;
        stdin.flush()
    }

    /// Writes `bytes` to the host's standard input; fails the test if it
    /// can't.
    pub(crate) fn write(&mut self, bytes: &[u8]) {
        self.try_write(bytes)
            .unwrap_or_else(|error| panic!("couldn't write to the host: {error}"));
    }

    /// Sends `body` as one native message.
    pub(crate) fn send_body(&mut self, body: &[u8]) {
        self.write(&native_message(body));
    }

    /// Sends `message` as one native message of compact JSON.
    pub(crate) fn send(&mut self, message: &Value) {
        self.send_body(&json_bytes(message));
    }

    /// Sends `message`, ignoring a host that has already gone.
    pub(crate) fn try_send(&mut self, message: &Value) -> io::Result<()> {
        self.try_write(&native_message(&json_bytes(message)))
    }

    /// Closes the host's standard input, as the browser does when the
    /// extension disconnects.
    pub(crate) fn close_stdin(&mut self) {
        drop(self.stdin.take());
    }

    /// The next message the host writes, waiting at most `limit`.
    pub(crate) fn receive(&mut self, limit: Duration) -> Received {
        match self.from_host.recv_timeout(limit) {
            Ok(FromHost::Message(body)) => Received::Message(body),
            Ok(FromHost::End) | Err(RecvTimeoutError::Disconnected) => Received::Ended,
            Ok(FromHost::Broken(reason)) => panic!("{reason}"),
            Err(RecvTimeoutError::Timeout) => Received::TimedOut,
        }
    }

    /// The body of the response whose id is `id`, exactly as the host wrote
    /// it, waiting at most [`WAIT`]. Other messages are kept for
    /// [`Host::response_to`] and [`Host::next_event`].
    pub(crate) fn response_body_to(&mut self, id: &str) -> Vec<u8> {
        let is_it = |body: &[u8]| {
            let message = parse(body);
            message["kind"] == "response" && message["id"] == id
        };
        if let Some(position) = self.skipped.iter().position(|body| is_it(body)) {
            return self.skipped.remove(position).expect("in range");
        }
        let deadline = Instant::now().checked_add(WAIT).expect("a deadline");
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.receive(left) {
                Received::Message(body) if is_it(&body) => return body,
                Received::Message(body) => self.skipped.push_back(body),
                Received::Ended => panic!(
                    "the host ended before answering {id}; its stderr:\n{}",
                    self.stderr()
                ),
                Received::TimedOut => panic!("the host didn't answer {id} within {WAIT:?}"),
            }
        }
    }

    /// The response whose id is `id`, as JSON.
    pub(crate) fn response_to(&mut self, id: &str) -> Value {
        parse(&self.response_body_to(id))
    }

    /// The body of the next event the host writes, exactly as written,
    /// waiting at most `limit`; `None` if none came. Responses read
    /// meanwhile are kept.
    pub(crate) fn next_event_body(&mut self, limit: Duration) -> Option<Vec<u8>> {
        let is_event = |body: &[u8]| parse(body)["kind"] == "event";
        if let Some(position) = self.skipped.iter().position(|body| is_event(body)) {
            return self.skipped.remove(position);
        }
        let deadline = Instant::now().checked_add(limit).expect("a deadline");
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.receive(left) {
                Received::Message(body) if is_event(&body) => return Some(body),
                Received::Message(body) => self.skipped.push_back(body),
                Received::Ended | Received::TimedOut => return None,
            }
        }
    }

    /// The next event the host writes, as JSON.
    pub(crate) fn next_event(&mut self, limit: Duration) -> Option<Value> {
        self.next_event_body(limit).map(|body| parse(&body))
    }

    /// Fails the test if the host writes anything within `limit`, other than
    /// ending.
    pub(crate) fn assert_silent(&mut self, limit: Duration, what: &str) {
        assert!(
            self.skipped.is_empty(),
            "{what}: the host wrote {} message(s) nobody read",
            self.skipped.len()
        );
        if let Received::Message(body) = self.receive(limit) {
            panic!(
                "{what}: the host wrote {}",
                String::from_utf8_lossy(body.get(..body.len().min(300)).expect("in range"))
            );
        }
    }

    /// Waits at most `limit` for the host to exit and returns how it did;
    /// fails the test if it still runs.
    pub(crate) fn wait_exit(&mut self, limit: Duration, what: &str) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().expect("checks the host") {
                return status;
            }
            assert!(
                start.elapsed() < limit,
                "{what}: the host still runs {limit:?} later; its stderr:\n{}",
                self.stderr()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Fails the test if the host has exited.
    pub(crate) fn assert_running(&mut self, what: &str) {
        if let Some(status) = self.child.try_wait().expect("checks the host") {
            panic!("{what}: the host exited ({status}):\n{}", self.stderr());
        }
    }

    /// What the host wrote to its standard error so far.
    pub(crate) fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.stderr.lock().unwrap_or_else(PoisonError::into_inner))
            .into_owned()
    }

    /// Fails the test if the host's standard error shows a panic or holds
    /// any of `secrets` (text the tests put in messages).
    pub(crate) fn assert_stderr_clean(&self, secrets: &[&str]) {
        // Give the stderr thread a moment to collect the last lines.
        thread::sleep(Duration::from_millis(100));
        let stderr = self.stderr();
        assert!(
            !stderr.contains("panicked"),
            "the host panicked instead of handling the case:\n{stderr}"
        );
        for secret in secrets {
            assert!(
                !stderr.contains(secret),
                "the host's diagnostics hold message contents ({secret}):\n{stderr}"
            );
        }
    }
}
