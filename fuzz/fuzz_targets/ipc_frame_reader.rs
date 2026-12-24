// SPDX-License-Identifier: MIT OR Apache-2.0

//! Fuzzes `keitora_ipc::FrameReader`, which cuts what a client writes to the
//! service's pipe (and what the service writes back) into frames.
//!
//! The input's first byte picks how the rest is split into reads; the rest
//! is the stream. Checks, besides "no panic":
//!
//! - the frames are the stream's non-empty lines, in order, without their
//!   `\n`, however the stream is split into reads;
//! - after each read, the reader holds exactly the unfinished line, and
//!   never more than `MAX_FRAME_LEN` bytes.
//!
//! The limit itself (a line over 8 MiB) is past what libFuzzer generates;
//! the unit tests in `crates/keitora-ipc/src/frame/tests.rs` cover it.

#![no_main]
#![forbid(unsafe_code)]

use keitora_ipc::{FrameReader, MAX_FRAME_LEN, ProtocolError};
use libfuzzer_sys::fuzz_target;

/// The frames a stream holds, as a reader must return them: each complete,
/// non-empty line, without its `\n`.
fn expected_frames(stream: &[u8]) -> Vec<Result<Vec<u8>, ProtocolError>> {
    let mut lines: Vec<&[u8]> = stream.split(|&byte| byte == b'\n').collect();
    // The last piece has no `\n` after it, so it isn't a frame yet.
    lines.pop();
    lines
        .into_iter()
        .filter(|line| !line.is_empty())
        .map(|line| Ok(line.to_vec()))
        .collect()
}

/// The bytes after the stream's last `\n`: the line a reader still holds.
fn unfinished_line(stream: &[u8]) -> &[u8] {
    match stream.iter().rposition(|&byte| byte == b'\n') {
        Some(newline) => &stream[newline + 1..],
        None => stream,
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&split, stream)) = data.split_first() else {
        return;
    };
    let expected = expected_frames(stream);

    // The whole stream in one read.
    let mut reader = FrameReader::new();
    assert_eq!(reader.push(stream), expected);
    assert_eq!(reader.buffered_len(), unfinished_line(stream).len());

    // The same stream in reads of 1 to 16 bytes, as a slow pipe gives it.
    let mut reader = FrameReader::new();
    let mut frames = Vec::new();
    let mut read_so_far = 0;
    for chunk in stream.chunks(usize::from(split % 16) + 1) {
        frames.extend(reader.push(chunk));
        read_so_far += chunk.len();
        assert_eq!(
            reader.buffered_len(),
            unfinished_line(&stream[..read_so_far]).len()
        );
        assert!(reader.buffered_len() <= MAX_FRAME_LEN);
    }
    assert_eq!(frames, expected);
});
