// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the host does with each message, in each direction. Nothing here
//! does I/O, so every decision is tested on its own.
//!
//! The browser extension is untrusted (docs/threat-model.md): each of its
//! messages is decoded by `keitora-ipc`, and only the requests the extension
//! needs reach the service: the ones that read, its heartbeat
//! (`report_extension`) and `add_site`, which can only add one site to a
//! blocklist (ADR-0043). They are re-encoded by `keitora-ipc`, so that
//! nothing the extension wrote passes through as it is. The service is
//! trusted once the host has checked who serves its pipe, so its frames
//! reach the browser unchanged, as long as the browser accepts their size.

use keitora_ipc::{Envelope, Message, ProtocolError, Request, Response, decode, encode};

use crate::native::BROWSER_MAX;

/// [`BROWSER_MAX`] as the number a [`ProtocolError::FrameTooLarge`] carries.
const BROWSER_MAX_U32: u32 = 1_048_576;

/// What to do with a message from the browser.
#[derive(Debug, PartialEq, Eq)]
pub enum FromBrowser {
    /// Write this frame, `\n` included, to the pipe.
    Forward(Vec<u8>),
    /// Answer the browser with this message body; the service never sees
    /// the message.
    Answer(Vec<u8>),
    /// Drop the message: a response or an event, which only the service
    /// sends.
    Ignore,
}

/// Whether the extension may send `request` to the service: only the
/// requests that read the session state and blocklists, the subscription
/// to events, the extension's heartbeat, `report_extension`, re-encoded
/// with nothing but its `site_access` (the service tells the browser from
/// the process tree, never from the message), and `add_site`, the only
/// change to the user's data, re-encoded with nothing but a blocklist's id
/// and one bare host. The service judges it, and refuses it during a strict
/// session (ADR-0043). Every other request, including `upsert_blocklist`,
/// `get_extension_status` and any a later version of the protocol adds, is
/// refused.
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

/// Decides what to do with the message `body` the browser sent.
///
/// - An allowed request is forwarded as `keitora-ipc` encodes it: one line,
///   with only the fields the protocol knows.
/// - Any other request is answered with `not_permitted` under its id.
/// - A message that doesn't decode is answered with the decoder's error,
///   under its id if it had a valid one, else under `"unknown"`.
/// - A response or an event is dropped.
pub fn from_browser(body: &[u8]) -> FromBrowser {
    let envelope = match decode(body) {
        Ok(envelope) => envelope,
        Err(rejected) => return answer(&rejected.into_response()),
    };
    match envelope.message() {
        Message::Request(request) if is_allowed(request) => match encode(&envelope) {
            Ok(frame) => FromBrowser::Forward(frame),
            Err(error) => answer(&error_response(&envelope, error)),
        },
        Message::Request(_) => answer(&error_response(&envelope, ProtocolError::NotPermitted)),
        Message::Response(_) | Message::Event(_) => FromBrowser::Ignore,
    }
}

/// Decides what to send the browser for the frame `frame`, without its
/// `\n`, that the service wrote; `None` to send nothing.
///
/// A frame of at most [`BROWSER_MAX`] bytes is sent unchanged. A longer one
/// would make the browser drop the connection, so it is never sent: a
/// response becomes a `frame_too_large` error under its id, so that the
/// extension isn't left waiting, and anything else is dropped.
pub fn from_service(frame: Vec<u8>) -> Option<Vec<u8>> {
    if frame.len() <= BROWSER_MAX {
        return Some(frame);
    }
    let envelope = decode(&frame).ok()?;
    match envelope.message() {
        Message::Response(_) => body(&error_response(
            &envelope,
            ProtocolError::FrameTooLarge {
                max: BROWSER_MAX_U32,
            },
        )),
        Message::Request(_) | Message::Event(_) => None,
    }
}

/// The response that answers `envelope` with `error`, under its id.
fn error_response(envelope: &Envelope, error: ProtocolError) -> Envelope {
    Envelope::new(
        envelope.id().clone(),
        Message::Response(Response::Error { error }),
    )
}

/// `envelope` as a message body for the browser: its frame without the
/// `\n`.
fn body(envelope: &Envelope) -> Option<Vec<u8>> {
    let mut frame = encode(envelope).ok()?;
    frame.pop();
    Some(frame)
}

/// An answer to the browser; an error response always encodes, so the
/// fallback to [`FromBrowser::Ignore`] is never taken.
fn answer(envelope: &Envelope) -> FromBrowser {
    body(envelope).map_or(FromBrowser::Ignore, FromBrowser::Answer)
}

#[cfg(test)]
mod tests {
    use keitora_ipc::{Event, MessageId, Outcome};

    use super::*;

    fn envelope(id: &str, message: Message) -> Envelope {
        Envelope::new(MessageId::new(id).expect("a valid id"), message)
    }

    fn frame_of(envelope: &Envelope) -> Vec<u8> {
        let mut frame = encode(envelope).expect("encodes");
        frame.pop();
        frame
    }

    fn answer_to(id: &str, error: ProtocolError) -> FromBrowser {
        FromBrowser::Answer(frame_of(&envelope(
            id,
            Message::Response(Response::Error { error }),
        )))
    }

    #[test]
    fn allowed_requests_are_forwarded_re_encoded() {
        let body = b"{ \"zq\": 1, \"v\": 1, \"id\": \"r-1\",\n \"kind\": \"request\", \"payload\": { \"type\": \"get_state\", \"zq\": [\"\\n\"] } }";
        let expected = encode(&envelope("r-1", Message::Request(Request::GetState))).unwrap();
        assert_eq!(from_browser(body), FromBrowser::Forward(expected));
        for payload in [
            r#"{"type":"list_blocklists","page":{"offset":0,"limit":100}}"#,
            r#"{"type":"get_blocklist","id":"work"}"#,
            r#"{"type":"add_site","blocklist_id":"work","site":"news.example"}"#,
            r#"{"type":"subscribe"}"#,
            r#"{"type":"report_extension","site_access":false}"#,
        ] {
            let body = format!(r#"{{"v":1,"id":"r-2","kind":"request","payload":{payload}}}"#);
            assert!(
                matches!(from_browser(body.as_bytes()), FromBrowser::Forward(_)),
                "{payload}"
            );
        }
    }

    #[test]
    fn other_requests_are_not_permitted() {
        for payload in [
            r#"{"type":"stop_session","text":null}"#,
            r#"{"type":"skip_break"}"#,
            r#"{"type":"delete_blocklist","id":"work"}"#,
            r#"{"type":"list_installed_apps","page":{"offset":0,"limit":10}}"#,
            r#"{"type":"list_apps_to_close","blocklist_id":"work"}"#,
            r#"{"type":"get_extension_status"}"#,
        ] {
            let body = format!(r#"{{"v":1,"id":"r-3","kind":"request","payload":{payload}}}"#);
            assert_eq!(
                from_browser(body.as_bytes()),
                answer_to("r-3", ProtocolError::NotPermitted),
                "{payload}"
            );
        }
    }

    #[test]
    fn an_undecodable_message_gets_the_decoder_s_answer() {
        for body in [
            &b"not json"[..],
            b"",
            br#"{"v":1,"id":"r-4","kind":"request","payload":{"type":"zq"}}"#,
        ] {
            let expected =
                FromBrowser::Answer(frame_of(&decode(body).unwrap_err().into_response()));
            assert_eq!(from_browser(body), expected);
        }
    }

    #[test]
    fn responses_and_events_are_ignored() {
        let response = frame_of(&envelope("r-5", Message::Response(Response::Ok)));
        let event = frame_of(&envelope(
            "e-1",
            Message::Event(Event::SessionEnded {
                outcome: Outcome::Completed,
            }),
        ));
        assert_eq!(from_browser(&response), FromBrowser::Ignore);
        assert_eq!(from_browser(&event), FromBrowser::Ignore);
    }

    /// A frame of exactly `length` bytes: `prefix`, padding, then `}}`.
    fn padded(prefix: &str, length: usize) -> Vec<u8> {
        let build = |pad: &str| format!(r#"{prefix}","pad":"{pad}"}}}}"#);
        let pad = length
            .checked_sub(build("").len())
            .expect("room for the prefix");
        let frame = build(&"a".repeat(pad));
        assert_eq!(frame.len(), length);
        frame.into_bytes()
    }

    #[test]
    fn service_frames_up_to_the_browser_s_limit_pass_unchanged() {
        let small = b"{ \"anything\" }".to_vec();
        assert_eq!(from_service(small.clone()), Some(small));
        let at_limit = padded(
            r#"{"v":1,"id":"r-6","kind":"response","payload":{"type":"ok","x":"y"#,
            BROWSER_MAX,
        );
        assert_eq!(from_service(at_limit.clone()), Some(at_limit));
    }

    #[test]
    fn a_response_over_the_limit_becomes_frame_too_large() {
        let big = padded(
            r#"{"v":1,"id":"r-7","kind":"response","payload":{"type":"ok","x":"y"#,
            BROWSER_MAX + 1,
        );
        let expected = frame_of(&envelope(
            "r-7",
            Message::Response(Response::Error {
                error: ProtocolError::FrameTooLarge { max: 1_048_576 },
            }),
        ));
        assert_eq!(from_service(big), Some(expected));
    }

    #[test]
    fn anything_else_over_the_limit_is_dropped() {
        let event = padded(
            r#"{"v":1,"id":"e-2","kind":"event","payload":{"type":"blocklist_changed","id":"work","x":"y"#,
            BROWSER_MAX + 1,
        );
        assert_eq!(from_service(event), None);
        assert_eq!(from_service(vec![b'a'; BROWSER_MAX + 1]), None);
    }

    #[test]
    fn the_limit_in_the_error_is_the_browser_s() {
        assert_eq!(usize::try_from(BROWSER_MAX_U32).unwrap(), BROWSER_MAX);
    }
}
