// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.15's Win32 wrapper, which plays an alarm. Test
//! depth: critical (`keitora-sys`).
//!
//! # The API these tests expect (crate `keitora_sys`)
//!
//! ```text
//! pub mod sound {
//!     /// Plays `wav`, a complete WAV file in memory, with `PlaySoundW`:
//!     /// returns at once, replaces the sound this process is playing, and
//!     /// never plays Windows' default sound instead.
//!     pub fn play(wav: &'static [u8]) -> std::io::Result<()>;
//! }
//! ```
//!
//! `PlaySoundW` gets no length: it trusts the sizes written in the file and
//! would read past the slice. So `play` refuses, with
//! `ErrorKind::InvalidInput`, whatever isn't a complete WAV file. When Windows
//! can't play a complete one (no audio device, as on CI), the error is of any
//! other kind.
//!
//! # Criteria covered
//!
//! - **SN-1** A file cut short, or whose sizes go past the slice, is refused:
//!   - `a_wav_cut_short_at_any_byte_is_refused`
//!   - `a_riff_size_past_the_slice_is_refused`
//!   - `a_chunk_size_past_the_slice_is_refused`
//! - **SN-2** What isn't a WAV file, or lacks its format or its data, is
//!   refused:
//!   - `wrong_riff_or_wave_tags_are_refused`
//!   - `a_wav_without_a_whole_format_or_without_data_is_refused`
//! - **SN-3** A complete file isn't refused, and playing it doesn't wait for
//!   it to end:
//!   - `a_complete_wav_is_not_refused`
//!   - `playing_returns_before_the_sound_ends_and_a_new_one_can_replace_it`
//!
//! The files these tests play are silent. That a sound is heard, and that a
//! new one replaces it, is left to a check of the real app.

#![cfg(test)]

use std::io::ErrorKind;
use std::time::{Duration, Instant};

use keitora_sys::sound::play;

/// Samples a second of the test files, one byte each.
const RATE: u32 = 8_000;

/// Where the RIFF size is.
const RIFF_SIZE: usize = 4;

/// The `fmt ` chunk's content: PCM, mono, 8 bits.
fn format() -> Vec<u8> {
    let mut format = Vec::new();
    format.extend(1_u16.to_le_bytes());
    format.extend(1_u16.to_le_bytes());
    format.extend(RATE.to_le_bytes());
    format.extend(RATE.to_le_bytes());
    format.extend(1_u16.to_le_bytes());
    format.extend(8_u16.to_le_bytes());
    format
}

/// `samples` samples of silence.
fn silence(samples: usize) -> Vec<u8> {
    vec![128; samples]
}

/// A RIFF/WAVE file with these chunks, its sizes right.
fn riff(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    for (id, content) in chunks {
        body.extend(*id);
        body.extend(size(content.len()));
        body.extend(content);
        if !content.len().is_multiple_of(2) {
            body.push(0);
        }
    }
    let mut file = b"RIFF".to_vec();
    file.extend(size(body.len()));
    file.extend(body);
    file
}

fn size(len: usize) -> [u8; 4] {
    u32::try_from(len).expect("a small file").to_le_bytes()
}

/// A complete, silent file: 44 bytes of headers and 100 samples.
fn silent_wav() -> Vec<u8> {
    riff(&[(b"fmt ", format()), (b"data", silence(100))])
}

/// `file` with `bytes` written at `at`.
fn patched(mut file: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    let end = at.checked_add(bytes.len()).expect("an offset");
    file.get_mut(at..end)
        .expect("inside the file")
        .copy_from_slice(bytes);
    file
}

/// Checks that `file` is refused. It is leaked, as `play` takes a `'static`
/// slice; its capacity is its length, so nothing after it belongs to it.
fn assert_refused(file: Vec<u8>, what: &str) {
    let file: &'static [u8] = Box::leak(file.into_boxed_slice());
    let error = match play(file) {
        Ok(()) => panic!("{what}: played instead of refused"),
        Err(error) => error,
    };
    assert_eq!(error.kind(), ErrorKind::InvalidInput, "{what}: {error}");
}

/// Plays `file`, which is complete: it either plays or, with no audio
/// device, fails in Windows, but isn't refused.
fn assert_not_refused(file: Vec<u8>, what: &str) {
    if let Err(error) = play(Box::leak(file.into_boxed_slice())) {
        assert_ne!(error.kind(), ErrorKind::InvalidInput, "{what}: {error}");
    }
}

// ---------------------------------------------------------------------------
// SN-1: sizes
// ---------------------------------------------------------------------------

#[test]
fn a_wav_cut_short_at_any_byte_is_refused() {
    let whole = silent_wav();
    for len in 0..whole.len() {
        assert_refused(whole[..len].to_vec(), &format!("only {len} bytes"));
    }
}

#[test]
fn a_riff_size_past_the_slice_is_refused() {
    let whole = silent_wav();
    let right = u32::try_from(whole.len() - 8).expect("a small file");
    for wrong in [right + 1, right + 1_000, u32::MAX - 7, u32::MAX] {
        assert_refused(
            patched(whole.clone(), RIFF_SIZE, &wrong.to_le_bytes()),
            &format!("a RIFF size of {wrong} instead of {right}"),
        );
    }
}

#[test]
fn a_chunk_size_past_the_slice_is_refused() {
    let list = || {
        riff(&[
            (b"LIST", vec![0; 4]),
            (b"fmt ", format()),
            (b"data", silence(100)),
        ])
    };
    // Where each chunk's size is: after the 12 bytes of the RIFF header and
    // the chunks before it, each with 8 of its own.
    for (what, file, at) in [
        ("fmt ", silent_wav(), 16),
        ("data", silent_wav(), 40),
        ("a chunk of another kind", list(), 16),
    ] {
        for wrong in [1_000_u32, u32::MAX - 7, u32::MAX - 1, u32::MAX] {
            assert_refused(
                patched(file.clone(), at, &wrong.to_le_bytes()),
                &format!("{what} of {wrong} bytes"),
            );
        }
    }
    assert_refused(
        patched(silent_wav(), 40, &101_u32.to_le_bytes()),
        "data one byte longer than the file",
    );
}

// ---------------------------------------------------------------------------
// SN-2: content
// ---------------------------------------------------------------------------

#[test]
fn wrong_riff_or_wave_tags_are_refused() {
    for tag in [b"RIFX", b"riff", b"OggS", &[0; 4]] {
        assert_refused(patched(silent_wav(), 0, tag), "a wrong RIFF tag");
    }
    for tag in [b"AVI ", b"wave", &[0; 4]] {
        assert_refused(patched(silent_wav(), 8, tag), "a wrong WAVE tag");
    }
}

#[test]
fn a_wav_without_a_whole_format_or_without_data_is_refused() {
    assert_refused(riff(&[]), "no chunk");
    assert_refused(riff(&[(b"data", silence(100))]), "no format");
    assert_refused(riff(&[(b"fmt ", format())]), "no data");
    for len in [0, 2, 14] {
        assert_refused(
            riff(&[(b"fmt ", format()[..len].to_vec()), (b"data", silence(100))]),
            &format!("a PCM format of {len} bytes instead of 16"),
        );
    }
}

// ---------------------------------------------------------------------------
// SN-3: complete files
// ---------------------------------------------------------------------------

#[test]
fn a_complete_wav_is_not_refused() {
    assert_not_refused(silent_wav(), "a format and its data");
    assert_not_refused(
        riff(&[
            (b"LIST", vec![0; 5]),
            (b"fmt ", format()),
            (b"data", silence(100)),
        ]),
        "another chunk first, of odd size and padded",
    );
}

#[test]
fn playing_returns_before_the_sound_ends_and_a_new_one_can_replace_it() {
    let twenty_seconds = || {
        let samples = usize::try_from(RATE).expect("a small rate") * 20;
        riff(&[(b"fmt ", format()), (b"data", silence(samples))])
    };
    let start = Instant::now();
    assert_not_refused(twenty_seconds(), "twenty seconds of silence");
    assert_not_refused(twenty_seconds(), "another one while it plays");
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "it waited {:?} for a sound of 20 seconds",
        start.elapsed()
    );
}
