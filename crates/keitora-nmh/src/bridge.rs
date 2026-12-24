// SPDX-License-Identifier: MIT OR Apache-2.0

//! The bridge: one connection to the service for the whole time the browser
//! keeps the host running, and the threads and tasks that move messages
//! between it and the browser.
//!
//! - A thread reads the browser's messages from stdin, decides what to do
//!   with each ([`route::from_browser`]) and hands frames for the service
//!   to the runtime, and its own answers to the stdout thread.
//! - A thread writes messages to the browser on stdout, one at a time.
//! - On the runtime, one task reads the pipe and hands each frame
//!   ([`route::from_service`]) to the stdout thread, while [`run`] writes
//!   the browser's frames to the pipe. Reading and writing the pipe
//!   independently means neither side can stall the other.
//!
//! The browser's stdin and stdout are blocking handles, so they get plain
//! threads. When [`run`] returns, `main` returns, which ends the process
//! and both threads with it.
//!
//! Channels between them are bounded, so a side that stops reading slows
//! the other down instead of making the host buffer without limit.

use std::fmt;
use std::io;
use std::os::windows::io::AsHandle as _;
use std::thread;
use std::time::Duration;

use keitora_ipc::FrameReader;
use keitora_nmh_lib::native::{self, ReadError};
use keitora_nmh_lib::route::{self, FromBrowser};
use keitora_sys::named_pipe::{self, CLIENT_ACCESS};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::sync::mpsc;

use crate::target::Target;

/// `ERROR_PIPE_BUSY`: the pipe exists but all its instances are in use,
/// which lasts until the server creates the next one.
const ERROR_PIPE_BUSY: i32 = 231;

/// How long to wait before opening a busy pipe again.
const BUSY_RETRY: Duration = Duration::from_millis(50);

/// How many times to try a busy pipe again: two seconds in all.
const BUSY_ATTEMPTS: u32 = 40;

/// How many bytes one read takes from the pipe.
const READ_CHUNK: usize = 64 * 1024;

/// How many messages may wait for the browser to read them. Each is at most
/// 1 MiB, and most are a few hundred bytes.
const OUTBOX: usize = 8;

/// How many frames read from the browser may wait to be written to the
/// pipe. One, as a frame may be 8 MiB.
const INBOX: usize = 1;

/// Why the host stopped, other than the browser closing its stdin. The text
/// never holds anything from a message.
#[derive(Debug)]
pub(crate) enum Failure {
    /// Nobody serves the pipe, or it couldn't be opened.
    ServiceUnavailable,
    /// The pipe's server isn't the one the build trusts; nothing was sent.
    ServiceUntrusted,
    /// The service closed the pipe, or it broke.
    PipeLost,
    /// The browser's input couldn't be read.
    Input(ReadError),
    /// The browser stopped reading the host's output.
    Output,
    /// The threads couldn't be started.
    Start,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceUnavailable => f.write_str("the Keitora service isn't running"),
            Self::ServiceUntrusted => f.write_str(
                "the pipe isn't served by the Keitora service, so nothing was sent to it",
            ),
            Self::PipeLost => f.write_str("the connection to the Keitora service was lost"),
            Self::Input(error) => error.fmt(f),
            Self::Output => f.write_str("couldn't write to the browser"),
            Self::Start => f.write_str("couldn't start"),
        }
    }
}

/// What the stdin thread hands to the runtime.
enum Inbound {
    /// A frame to write to the pipe, `\n` included.
    Frame(Vec<u8>),
    /// The browser closed stdin between two messages.
    End,
    /// Reading stdin failed.
    Failed(ReadError),
}

/// Connects to the service `target` names and relays messages until the
/// browser closes stdin, which is a success, or something fails.
///
/// The host connects once, before it reads anything from the browser, and
/// never reconnects: a lost pipe ends it, and the browser starts a new host
/// when the extension reconnects.
///
/// # Errors
///
/// The [`Failure`] that ended the bridge.
pub(crate) async fn run(target: &Target) -> Result<(), Failure> {
    let pipe = connect(target).await?;
    let (pipe_reader, mut pipe_writer) = tokio::io::split(pipe);
    let (outbox, outbox_receiver) = mpsc::channel(OUTBOX);
    let (inbox_sender, mut inbox) = mpsc::channel(INBOX);

    let answers = outbox.clone();
    spawn("browser output", move || write_browser(outbox_receiver))?;
    spawn("browser input", move || {
        read_browser(&inbox_sender, &answers)
    })?;
    let mut from_service = tokio::spawn(relay_service(pipe_reader, outbox));

    loop {
        tokio::select! {
            inbound = inbox.recv() => match inbound {
                Some(Inbound::Frame(frame)) => {
                    pipe_writer
                        .write_all(&frame)
                        .await
                        .map_err(|_| Failure::PipeLost)?;
                }
                Some(Inbound::End) => return Ok(()),
                Some(Inbound::Failed(error)) => return Err(Failure::Input(error)),
                // The input thread ended without saying why, which it only
                // does when the runtime has stopped listening.
                None => return Err(Failure::Input(ReadError::Io)),
            },
            ended = &mut from_service => {
                return Err(ended.unwrap_or(Failure::PipeLost));
            }
        }
    }
}

/// Opens the pipe `target` names and checks who serves it, before anything
/// is written to it. A busy pipe is tried again for about two seconds.
///
/// # Errors
///
/// [`Failure::ServiceUnavailable`] if the pipe can't be opened, and
/// [`Failure::ServiceUntrusted`] if its server isn't the one `target`
/// names (the connection is closed again).
async fn connect(target: &Target) -> Result<NamedPipeClient, Failure> {
    let mut attempts = 0_u32;
    let pipe = loop {
        match named_pipe::open_client(&target.pipe_name, CLIENT_ACCESS) {
            Ok(pipe) => break pipe,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < BUSY_ATTEMPTS =>
            {
                attempts = attempts.saturating_add(1);
                tokio::time::sleep(BUSY_RETRY).await;
            }
            Err(_) => return Err(Failure::ServiceUnavailable),
        }
    };
    if target.identity.serves(pipe.as_handle()) {
        Ok(pipe)
    } else {
        Err(Failure::ServiceUntrusted)
    }
}

/// Starts a thread named `name` that runs `work`.
fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), Failure> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map(drop)
        .map_err(|_| Failure::Start)
}

/// Reads the browser's messages from stdin until it ends or fails: frames
/// for the service go to `inbox`, the host's own answers to `outbox`.
fn read_browser(inbox: &mpsc::Sender<Inbound>, outbox: &mpsc::Sender<Vec<u8>>) {
    let mut stdin = io::stdin().lock();
    loop {
        let sent = match native::read_message(&mut stdin) {
            Ok(Some(body)) => match route::from_browser(&body) {
                FromBrowser::Forward(frame) => inbox.blocking_send(Inbound::Frame(frame)).is_ok(),
                FromBrowser::Answer(answer) => outbox.blocking_send(answer).is_ok(),
                FromBrowser::Ignore => true,
            },
            Ok(None) => {
                let _ = inbox.blocking_send(Inbound::End);
                return;
            }
            Err(error) => {
                let _ = inbox.blocking_send(Inbound::Failed(error));
                return;
            }
        };
        if !sent {
            // The other side is gone, so the host is ending.
            return;
        }
    }
}

/// Writes each message from `outbox` to the browser on stdout, until the
/// channel closes or the browser stops reading.
fn write_browser(mut outbox: mpsc::Receiver<Vec<u8>>) {
    let mut stdout = io::stdout().lock();
    while let Some(body) = outbox.blocking_recv() {
        if native::write_message(&mut stdout, &body).is_err() {
            // Dropping `outbox` tells the senders.
            return;
        }
    }
}

/// Reads frames from the service and hands what the browser should get to
/// `outbox`, until the pipe ends; returns why it stopped.
///
/// A frame longer than `keitora-ipc`'s limit can't be read whole, so it is
/// dropped, as any frame that can't be answered is.
async fn relay_service(mut pipe: impl AsyncRead + Unpin, outbox: mpsc::Sender<Vec<u8>>) -> Failure {
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; READ_CHUNK];
    loop {
        let count = match pipe.read(&mut buffer).await {
            Ok(0) | Err(_) => return Failure::PipeLost,
            Ok(count) => count,
        };
        let Some(chunk) = buffer.get(..count) else {
            return Failure::PipeLost;
        };
        for frame in reader.push(chunk) {
            let Some(body) = frame.ok().and_then(route::from_service) else {
                continue;
            };
            if outbox.send(body).await.is_err() {
                return Failure::Output;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_say_nothing_about_messages() {
        for failure in [
            Failure::ServiceUnavailable,
            Failure::ServiceUntrusted,
            Failure::PipeLost,
            Failure::Input(ReadError::TooLong),
            Failure::Output,
            Failure::Start,
        ] {
            assert!(!failure.to_string().is_empty());
        }
    }

    #[test]
    fn service_frames_reach_the_outbox_until_the_pipe_ends() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let (outbox, mut receiver) = mpsc::channel(4);
        let input: &[u8] = b"{\"a\":1}\n\n{\"b\":2}\n{\"c\"";
        let failure = runtime.block_on(relay_service(input, outbox));
        assert!(matches!(failure, Failure::PipeLost));
        assert_eq!(receiver.try_recv().unwrap(), b"{\"a\":1}");
        assert_eq!(receiver.try_recv().unwrap(), b"{\"b\":2}");
        assert!(
            receiver.try_recv().is_err(),
            "an unfinished frame isn't sent"
        );
    }

    #[test]
    fn a_browser_that_stops_reading_ends_the_relay() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let (outbox, receiver) = mpsc::channel(4);
        drop(receiver);
        let failure = runtime.block_on(relay_service(&b"{}\n"[..], outbox));
        assert!(matches!(failure, Failure::Output));
    }
}
