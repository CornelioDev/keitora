// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fuzzes `keitora_ipc::decode`, which the service runs on every frame a
//! client writes to its pipe, and the clients on every frame the service
//! writes back. The input is one frame, without its `\n`.
//!
//! Checks, besides "no panic, no overflow, no runaway allocation":
//!
//! - a frame that decodes encodes again as one line of at most
//!   `MAX_FRAME_LEN` bytes, which decodes to the same envelope and encodes to
//!   the same bytes: what the service reads is what it would write;
//! - a frame that doesn't decode is answered with an `error` response that
//!   encodes and decodes to the same envelope.

#![no_main]
#![forbid(unsafe_code)]

use keitora_ipc::{Envelope, MAX_FRAME_LEN, Message, Response, decode, encode};
use libfuzzer_sys::fuzz_target;

/// Encodes `envelope` and checks the frame: one line, within the limit,
/// that decodes back to `envelope`. Returns the frame, `\n` included.
fn encode_and_check(envelope: &Envelope) -> Vec<u8> {
    let frame = encode(envelope).expect("a decoded or answering envelope encodes");
    let (newline, line) = frame.split_last().expect("a frame isn't empty");
    assert_eq!(*newline, b'\n', "a frame ends with a newline");
    assert!(!line.contains(&b'\n'), "a frame is one line");
    assert!(line.len() <= MAX_FRAME_LEN);
    let decoded = decode(line).expect("an encoded frame decodes");
    assert_eq!(&decoded, envelope, "decode(encode(x)) == x");
    frame
}

fuzz_target!(|frame: &[u8]| {
    match decode(frame) {
        Ok(envelope) => {
            let encoded = encode_and_check(&envelope);
            // The encoding is canonical: a second round gives the same bytes.
            let line = &encoded[..encoded.len() - 1];
            assert_eq!(
                encode(&decode(line).expect("decodes")).expect("encodes"),
                encoded
            );
        }
        Err(rejected) => {
            let answer = rejected.into_response();
            assert!(
                matches!(answer.message(), Message::Response(Response::Error { .. })),
                "a rejected frame is answered with an error"
            );
            encode_and_check(&answer);
        }
    }
});
