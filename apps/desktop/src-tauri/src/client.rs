// SPDX-License-Identifier: MIT OR Apache-2.0

//! The pipe client: opening the service's pipe, checking who serves it, and
//! sending one request and reading its answer.
//!
//! Each request gets a connection of its own, closed once it is answered,
//! so a lost connection can only ever lose that one request, which is never
//! sent again: its outcome is unknown, and sending a change twice could
//! apply it twice. The subscription to events has a connection of its own
//! too (`crate::events`). At rest the client holds that one connection; at
//! most [`MAX_IN_FLIGHT`] requests are open besides it.

use std::io;
use std::os::windows::io::AsHandle as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use keitora_ipc::{
    Envelope, FrameReader, Message, MessageId, ProtocolError, Request, Response, decode, encode,
};
use keitora_sys::named_pipe::{self, CLIENT_ACCESS};
use keitora_sys::security::{self, ObjectOwner, Token};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::sync::Semaphore;

use crate::config::{ClientConfig, ServerIdentity};
use crate::error::CommandError;

/// How long a request may wait for its answer, from the moment it is made.
///
/// The service may hold a request for up to 10 seconds while its engine
/// starts (docs/architecture.md, "Service binary"), so the client waits
/// longer than that before it gives up with `service_unavailable`.
const ANSWER_LIMIT: Duration = Duration::from_secs(20);

/// The most requests waiting for an answer at once; more wait their turn.
/// It keeps a burst of commands from using up the service's 64 connections,
/// which the browser extension's host shares.
const MAX_IN_FLIGHT: usize = 4;

/// `ERROR_PIPE_BUSY`: the pipe exists but all its instances are in use,
/// which lasts until the server creates the next one.
const ERROR_PIPE_BUSY: i32 = 231;

/// How long to wait before opening a busy pipe again.
const BUSY_RETRY: Duration = Duration::from_millis(50);

/// How many times to try a busy pipe again: two seconds in all, well within
/// the five in which a command with no service must fail.
const BUSY_ATTEMPTS: u32 = 40;

/// How many bytes one read takes from the pipe.
const READ_CHUNK: usize = 64 * 1024;

/// The SID of `SYSTEM`.
const SYSTEM_SID: &str = "S-1-5-18";

/// The SID of the built-in Administrators group.
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// Sends requests to the service, one connection each.
#[derive(Debug)]
pub(crate) struct Client {
    /// Where to connect and whom to trust.
    config: ClientConfig,
    /// One permit per request that may wait for an answer at once.
    in_flight: Semaphore,
    /// The number in the id of the next request.
    next_id: AtomicU64,
}

impl Client {
    /// A client of the pipe `config` names.
    pub(crate) fn new(config: ClientConfig) -> Self {
        Self {
            config,
            in_flight: Semaphore::new(MAX_IN_FLIGHT),
            next_id: AtomicU64::new(0),
        }
    }

    /// Sends `request` once and returns the service's answer.
    ///
    /// # Errors
    ///
    /// - [`CommandError::Protocol`] with the service's error if it refused
    ///   the request;
    /// - [`CommandError::ServiceUnavailable`] if nobody serves the pipe, the
    ///   connection was lost, or no answer came within [`ANSWER_LIMIT`];
    /// - [`CommandError::ServiceUntrusted`] if the pipe's server isn't the
    ///   one the configuration names, in which case nothing was sent;
    /// - [`CommandError::InvalidResponse`] if the answer isn't a valid
    ///   response to the request.
    pub(crate) async fn request(&self, request: Request) -> Result<Response, CommandError> {
        tokio::time::timeout(ANSWER_LIMIT, self.exchange(request))
            .await
            .unwrap_or(Err(CommandError::ServiceUnavailable))
    }

    /// Opens a connection, sends `request` and reads the answer. Dropping
    /// the future, as the timeout does, closes the connection.
    async fn exchange(&self, request: Request) -> Result<Response, CommandError> {
        let _permit = self
            .in_flight
            .acquire()
            .await
            .map_err(|_| CommandError::ServiceUnavailable)?;
        let id = self.next_id()?;
        let frame = encode(&Envelope::new(id.clone(), Message::Request(request)))?;
        let mut pipe = connect(&self.config).await?;
        pipe.write_all(&frame)
            .await
            .map_err(|_| CommandError::ServiceUnavailable)?;
        read_answer(&mut pipe, &id).await
    }

    /// An id no earlier request of this client had.
    fn next_id(&self) -> Result<MessageId, CommandError> {
        let number = self.next_id.fetch_add(1, Ordering::Relaxed);
        Ok(MessageId::new(&format!("req-{number}"))?)
    }
}

/// Opens the pipe `config` names and checks who serves it, before anything
/// is written to it.
///
/// A busy pipe is tried again for about two seconds.
///
/// # Errors
///
/// [`CommandError::ServiceUnavailable`] if the pipe can't be opened, and
/// [`CommandError::ServiceUntrusted`] if its server isn't the one `config`
/// names (the connection is closed again).
pub(crate) async fn connect(config: &ClientConfig) -> Result<NamedPipeClient, CommandError> {
    let mut attempts = 0_u32;
    let pipe = loop {
        match named_pipe::open_client(config.pipe_name(), CLIENT_ACCESS) {
            Ok(pipe) => break pipe,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY) && attempts < BUSY_ATTEMPTS =>
            {
                attempts = attempts.saturating_add(1);
                tokio::time::sleep(BUSY_RETRY).await;
            }
            Err(_) => return Err(CommandError::ServiceUnavailable),
        }
    };
    let owner =
        security::object_owner(pipe.as_handle()).map_err(|_| CommandError::ServiceUntrusted)?;
    let trusted = match config.server_identity() {
        ServerIdentity::LocalSystem => is_local_system(&owner),
        ServerIdentity::CurrentUser => own_identity()
            .is_ok_and(|(user, default_owner)| is_current_user(&owner, &user, &default_owner)),
    };
    if trusted {
        Ok(pipe)
    } else {
        Err(CommandError::ServiceUntrusted)
    }
}

/// Whether a pipe owned as `pipe` was created by `SYSTEM`, as the installed
/// service's pipe is.
///
/// Windows makes the owner of a new object its creator's default owner, or
/// one the creator names, which must be its own user or one of its groups
/// that may own objects, unless it holds `SeRestorePrivilege`
/// (`keitora_sys::security::object_owner`). A `SYSTEM` process owns what it
/// creates as `SYSTEM` or as the Administrators group, depending on how it
/// was started, and stamps `SYSTEM` as the primary group. So:
///
/// - the owner must be `SYSTEM` or the Administrators group, which no
///   process of a standard user, nor an administrator's unelevated one, can
///   make it: this is what keeps the user's own programs out;
/// - the primary group must be `SYSTEM`, which an elevated administrator's
///   process doesn't stamp by default: it tells the service from, say, a
///   development server run as an administrator. An administrator could
///   name that group on purpose, and is out of scope
///   (docs/threat-model.md).
fn is_local_system(pipe: &ObjectOwner) -> bool {
    (pipe.owner == SYSTEM_SID || pipe.owner == ADMINISTRATORS_SID) && pipe.group == SYSTEM_SID
}

/// Whether a pipe owned as `pipe` was created by a process of this app's
/// user: its owner is that user, or the default owner of this app's own
/// token, which for an elevated app is the Administrators group.
fn is_current_user(pipe: &ObjectOwner, user: &str, default_owner: &str) -> bool {
    pipe.owner == user || pipe.owner == default_owner
}

/// This process's user and default owner, as SIDs.
fn own_identity() -> io::Result<(String, String)> {
    let token = Token::of_current_process()?;
    Ok((token.user_sid()?, token.default_owner_sid()?))
}

/// Reads the answer to the request `id` from `pipe`.
async fn read_answer(pipe: &mut NamedPipeClient, id: &MessageId) -> Result<Response, CommandError> {
    let mut reader = FrameReader::new();
    let mut buffer = vec![0_u8; READ_CHUNK];
    loop {
        let count = pipe
            .read(&mut buffer)
            .await
            .map_err(|_| CommandError::ServiceUnavailable)?;
        if count == 0 {
            return Err(CommandError::ServiceUnavailable);
        }
        let chunk = buffer
            .get(..count)
            .ok_or(CommandError::ServiceUnavailable)?;
        for frame in reader.push(chunk) {
            if let Some(answer) = answer_in(frame, id) {
                return answer;
            }
        }
    }
}

/// What a frame read on the connection of the request `id` says: its answer,
/// or `None` for an event, which a connection that didn't subscribe isn't
/// sent but which wouldn't be an answer either.
///
/// Anything that isn't a valid response to `id` is
/// [`CommandError::InvalidResponse`]: a frame over the limit, one
/// `keitora-ipc` can't decode (its values are checked as the service checks
/// a request's), or a response under another id.
fn answer_in(
    frame: Result<Vec<u8>, ProtocolError>,
    id: &MessageId,
) -> Option<Result<Response, CommandError>> {
    let Some(envelope) = frame.ok().and_then(|frame| decode(&frame).ok()) else {
        return Some(Err(CommandError::InvalidResponse));
    };
    match envelope.message() {
        Message::Event(_) => None,
        Message::Response(_) if envelope.id() != id => Some(Err(CommandError::InvalidResponse)),
        Message::Response(Response::Error { error }) => {
            Some(Err(CommandError::Protocol(error.clone())))
        }
        Message::Response(response) => Some(Ok(response.clone())),
        Message::Request(_) => Some(Err(CommandError::InvalidResponse)),
    }
}

#[cfg(test)]
mod tests {
    use keitora_ipc::{Event, LockReason, Outcome};

    use super::*;

    const USER: &str = "S-1-5-21-1-2-3-1001";
    const USERS_GROUP: &str = "S-1-5-21-1-2-3-513";

    fn owned(owner: &str, group: &str) -> ObjectOwner {
        ObjectOwner {
            owner: owner.to_owned(),
            group: group.to_owned(),
        }
    }

    #[test]
    fn the_installed_service_s_pipe_is_trusted_as_local_system() {
        assert!(is_local_system(&owned(SYSTEM_SID, SYSTEM_SID)));
        assert!(is_local_system(&owned(ADMINISTRATORS_SID, SYSTEM_SID)));
    }

    #[test]
    fn a_user_s_or_an_administrator_s_pipe_is_not_local_system() {
        // A standard user's, even naming `SYSTEM` as its group.
        assert!(!is_local_system(&owned(USER, USERS_GROUP)));
        assert!(!is_local_system(&owned(USER, SYSTEM_SID)));
        // An elevated administrator's, with its default group.
        assert!(!is_local_system(&owned(ADMINISTRATORS_SID, USERS_GROUP)));
        // Another service account's.
        assert!(!is_local_system(&owned("S-1-5-19", "S-1-5-19")));
        assert!(!is_local_system(&owned(SYSTEM_SID, "S-1-5-19")));
    }

    #[test]
    fn the_current_user_s_pipe_is_trusted_as_current_user() {
        assert!(is_current_user(&owned(USER, USERS_GROUP), USER, USER));
        // An elevated app owns what it creates as the Administrators.
        assert!(is_current_user(
            &owned(ADMINISTRATORS_SID, USERS_GROUP),
            USER,
            ADMINISTRATORS_SID
        ));
        assert!(!is_current_user(
            &owned("S-1-5-21-1-2-3-1002", USERS_GROUP),
            USER,
            USER
        ));
        assert!(!is_current_user(&owned(SYSTEM_SID, SYSTEM_SID), USER, USER));
    }

    fn frame(id: &str, message: Message) -> Result<Vec<u8>, ProtocolError> {
        let mut line =
            encode(&Envelope::new(MessageId::new(id).expect("an id"), message)).expect("encodes");
        line.pop();
        Ok(line)
    }

    fn id(text: &str) -> MessageId {
        MessageId::new(text).expect("an id")
    }

    #[test]
    fn a_response_under_the_request_s_id_is_its_answer() {
        let answer = answer_in(
            frame("req-1", Message::Response(Response::Ok)),
            &id("req-1"),
        );
        assert_eq!(answer, Some(Ok(Response::Ok)));
    }

    #[test]
    fn an_error_response_is_the_service_s_error() {
        let error = ProtocolError::StrictSessionLocked {
            reason: LockReason::UntilTimerEnds,
        };
        let answer = answer_in(
            frame(
                "req-1",
                Message::Response(Response::Error {
                    error: error.clone(),
                }),
            ),
            &id("req-1"),
        );
        assert_eq!(answer, Some(Err(CommandError::Protocol(error))));
    }

    #[test]
    fn an_event_is_skipped() {
        let event = Message::Event(Event::SessionEnded {
            outcome: Outcome::Completed,
        });
        assert_eq!(answer_in(frame("ev-1", event), &id("req-1")), None);
    }

    #[test]
    fn anything_else_is_an_invalid_response() {
        let invalid = Some(Err(CommandError::InvalidResponse));
        assert_eq!(
            answer_in(
                frame("req-2", Message::Response(Response::Ok)),
                &id("req-1")
            ),
            invalid
        );
        assert_eq!(
            answer_in(
                frame("req-1", Message::Request(Request::GetState)),
                &id("req-1")
            ),
            invalid
        );
        assert_eq!(answer_in(Ok(b"not json".to_vec()), &id("req-1")), invalid);
        assert_eq!(
            answer_in(Err(ProtocolError::FrameTooLarge { max: 8 }), &id("req-1")),
            invalid
        );
    }
}
