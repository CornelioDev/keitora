// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fuzzes what the native messaging host does with the browser's stdin: it
//! reads length-prefixed messages (`keitora_nmh_lib::native::read_message`)
//! and decides what to do with each (`keitora_nmh_lib::route::from_browser`).
//! The input is the whole stdin stream, so a run can hold several messages.
//!
//! Checks, besides "no panic, no overflow, no runaway allocation":
//!
//! - framing: a message is read exactly as its 4-byte little-endian length
//!   declares; a length over `MAX_FRAME_LEN` is refused after the 4 bytes,
//!   before its body is read or allocated; an end inside a message is
//!   `Truncated`;
//! - the extension can't reach the service with anything but `get_state`,
//!   `list_blocklists`, `get_blocklist`, `add_site`, `subscribe` and
//!   `report_extension`: a forwarded frame is one line that decodes to one
//!   of them, re-encoded by `keitora-ipc`, with the meaning of what the
//!   browser sent; any other request is answered with `not_permitted` under
//!   its id;
//! - an answer to the browser is an `error` response that decodes, within
//!   the browser's 1 MiB limit, and survives the host's own framing
//!   (`write_message`, then `read_message`);
//! - only a response or an event, which the extension never needs to send,
//!   is dropped.

#![no_main]
#![forbid(unsafe_code)]

use keitora_ipc::{MAX_FRAME_LEN, Message, ProtocolError, Request, Response, decode, encode};
use keitora_nmh_lib::native::{BROWSER_MAX, ReadError, read_message, write_message};
use keitora_nmh_lib::route::{FromBrowser, from_browser};
use libfuzzer_sys::fuzz_target;

/// The requests the host may pass to the service: a copy of the list in
/// `crates/keitora-nmh/src/route.rs` (`is_allowed`), kept here so that a
/// change to that list has to change this one too.
fn is_allowed(request: &Request) -> bool {
    matches!(
        request,
        Request::GetState
            | Request::ListBlocklists { .. }
            | Request::GetBlocklist { .. }
            | Request::AddSite { .. }
            | Request::Subscribe
            | Request::ReportExtension { .. }
    )
}

/// Checks what the host decided for the message `body`.
fn check_route(body: &[u8]) {
    let decoded = decode(body);
    match from_browser(body) {
        FromBrowser::Forward(frame) => {
            let (newline, line) = frame.split_last().expect("a frame isn't empty");
            assert_eq!(*newline, b'\n', "a forwarded frame ends with a newline");
            assert!(!line.contains(&b'\n'), "a forwarded frame is one line");
            assert!(line.len() <= MAX_FRAME_LEN);
            let forwarded = decode(line).expect("a forwarded frame decodes");
            let Message::Request(request) = forwarded.message() else {
                panic!("only requests are forwarded");
            };
            assert!(is_allowed(request), "only allowed requests are forwarded");
            assert_eq!(encode(&forwarded).expect("encodes"), frame, "re-encoded");
            assert_eq!(
                decoded.expect("what is forwarded decoded"),
                forwarded,
                "the forwarded frame means what the browser sent"
            );
        }
        FromBrowser::Answer(answer) => {
            assert!(
                answer.len() <= BROWSER_MAX,
                "the browser accepts the answer"
            );
            assert!(!answer.contains(&b'\n'));
            let envelope = decode(&answer).expect("an answer decodes");
            let Message::Response(Response::Error { error }) = envelope.message() else {
                panic!("an answer is an error response");
            };
            match decoded {
                Ok(request) => {
                    assert!(
                        matches!(request.message(), Message::Request(r) if !is_allowed(r)),
                        "only a refused request is answered"
                    );
                    assert_eq!(*error, ProtocolError::NotPermitted);
                    assert_eq!(envelope.id(), request.id(), "answered under its id");
                }
                Err(rejected) => assert_eq!(envelope, rejected.into_response()),
            }
            // The answer survives the host's own framing.
            let mut written = Vec::new();
            write_message(&mut written, &answer).expect("an answer fits the browser's limit");
            let mut stream = written.as_slice();
            assert_eq!(read_message(&mut stream).expect("reads back"), Some(answer));
            assert!(stream.is_empty());
        }
        FromBrowser::Ignore => {
            let envelope = decoded.expect("only a message that decodes is dropped");
            assert!(
                matches!(envelope.message(), Message::Response(_) | Message::Event(_)),
                "only responses and events are dropped"
            );
        }
    }
}

fuzz_target!(|stream: &[u8]| {
    let mut input = stream;
    loop {
        let before = input;
        let declared = before
            .get(..4)
            .map(|length| u32::from_le_bytes(length.try_into().expect("4 bytes")));
        match read_message(&mut input) {
            Ok(None) => {
                assert!(before.is_empty(), "the end comes only between messages");
                return;
            }
            Ok(Some(body)) => {
                let declared = usize::try_from(declared.expect("a whole length")).expect("fits");
                assert!(declared <= MAX_FRAME_LEN);
                assert_eq!(
                    body,
                    before[4..4 + declared],
                    "the body is what was declared"
                );
                assert_eq!(
                    input.len(),
                    before.len() - 4 - declared,
                    "nothing more is read"
                );
                check_route(&body);
            }
            Err(ReadError::TooLong) => {
                let declared = usize::try_from(declared.expect("a whole length")).expect("fits");
                assert!(declared > MAX_FRAME_LEN);
                assert_eq!(input.len(), before.len() - 4, "the body isn't read");
                return;
            }
            Err(ReadError::Truncated) => {
                let whole = declared.is_some_and(|length| {
                    usize::try_from(length).is_ok_and(|length| before.len() - 4 >= length)
                });
                assert!(!whole, "a whole message isn't truncated");
                return;
            }
            Err(ReadError::Io) => panic!("reading a slice can't fail"),
        }
    }
});
