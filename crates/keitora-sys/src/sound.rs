// SPDX-License-Identifier: MIT OR Apache-2.0

//! Sounds played by this process.

use std::io;
use std::ptr;

use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

/// Bytes of the `fmt ` chunk of PCM audio.
const PCM_FORMAT_LEN: usize = 16;

/// The format tag of PCM audio, in the first two bytes of the `fmt ` chunk.
const PCM: [u8; 2] = 1_u16.to_le_bytes();

/// Plays `wav`, a complete PCM WAV file, with `PlaySoundW` from memory. It
/// returns without waiting for the sound to end, replaces the sound this
/// function is already playing, if any, and never plays Windows' default
/// sound instead.
///
/// Windows reads the file while it sounds, after this returns, so the slice
/// must last as long as the process.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `wav` isn't a complete PCM WAV file:
/// `PlaySoundW` takes no length and trusts the sizes written in the file, so
/// they are checked first. [`io::ErrorKind::Other`] if Windows can't play
/// it, such as with no audio device; `PlaySoundW` doesn't say why.
pub fn play(wav: &'static [u8]) -> io::Result<()> {
    if !is_complete_wav(wav) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a complete PCM WAV file",
        ));
    }
    // SAFETY: with `SND_MEMORY`, the first argument points to a WAV file in
    // memory instead of a name, and Windows reads as much as the file's own
    // sizes say; `is_complete_wav` checked that they all stay inside `wav`.
    // `SND_ASYNC` makes it read after this call, and `wav` is `'static`, so
    // it is never freed or changed. The module is null, as it must be without
    // `SND_RESOURCE`.
    let played = unsafe {
        PlaySoundW(
            wav.as_ptr().cast(),
            ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        )
    };
    if played == 0 {
        // Not the last Win32 error, which `PlaySoundW` doesn't promise to set.
        Err(io::Error::other("Windows couldn't play the sound"))
    } else {
        Ok(())
    }
}

/// Whether `file` is a RIFF/WAVE file that fills the slice exactly, whose
/// chunks all fit in it, with a PCM `fmt ` chunk and a `data` chunk.
///
/// Only PCM, because the `fmt ` chunk of any other format has one more size
/// in it, which this doesn't check.
fn is_complete_wav(file: &[u8]) -> bool {
    let Some((header, mut rest)) = file.split_first_chunk::<12>() else {
        return false;
    };
    let [b'R', b'I', b'F', b'F', s0, s1, s2, s3, form @ ..] = *header else {
        return false;
    };
    // The RIFF size counts everything after itself, so the form type too.
    if form != *b"WAVE" || size([s0, s1, s2, s3]) != rest.len().checked_add(form.len()) {
        return false;
    }

    let (mut has_format, mut has_data) = (false, false);
    while !rest.is_empty() {
        let Some((id, content, after)) = split_chunk(rest) else {
            return false;
        };
        match id {
            b"fmt " if content.len() < PCM_FORMAT_LEN || !content.starts_with(&PCM) => {
                return false;
            }
            b"fmt " => has_format = true,
            b"data" => has_data = true,
            _ => {}
        }
        rest = after;
    }
    has_format && has_data
}

/// Splits the first chunk off `bytes`: its id, its content and what follows
/// it. `None` if the chunk doesn't fit in `bytes`.
fn split_chunk(bytes: &[u8]) -> Option<(&[u8; 4], &[u8], &[u8])> {
    let (id, bytes) = bytes.split_first_chunk::<4>()?;
    let (len, bytes) = bytes.split_first_chunk::<4>()?;
    let (content, after) = bytes.split_at_checked(size(*len)?)?;
    if content.len().is_multiple_of(2) {
        Some((id, content, after))
    } else {
        // A chunk of odd size is followed by a padding byte.
        Some((id, content, after.get(1..)?))
    }
}

/// A size as RIFF files write it, or `None` if it doesn't fit in a `usize`.
fn size(bytes: [u8; 4]) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(bytes)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A RIFF/WAVE file with these chunks, already with their headers.
    fn riff(chunks: &[&[u8]]) -> Vec<u8> {
        let body = [&b"WAVE"[..], &chunks.concat()].concat();
        let len = u32::try_from(body.len()).expect("a small file");
        [&b"RIFF"[..], &len.to_le_bytes(), &body].concat()
    }

    /// PCM, mono, 8,000 samples a second, 8 bits.
    const FORMAT: &[u8] = b"fmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0";
    const DATA: &[u8] = b"data\x02\0\0\0\x80\x80";

    // These test the check only: nothing here plays.

    #[test]
    fn a_file_with_a_format_and_data_is_complete() {
        assert!(is_complete_wav(&riff(&[FORMAT, DATA])));
        assert!(is_complete_wav(&riff(&[
            b"LIST\x01\0\0\0a\0",
            FORMAT,
            DATA,
            b"note\0\0\0\0"
        ])));
    }

    #[test]
    fn an_odd_chunk_without_its_padding_is_refused() {
        assert!(!is_complete_wav(&riff(&[FORMAT, b"data\x01\0\0\0\x80"])));
    }

    #[test]
    fn bytes_after_the_riff_size_or_the_last_chunk_are_refused() {
        let mut longer = riff(&[FORMAT, DATA]);
        longer.push(0);
        assert!(!is_complete_wav(&longer));
        assert!(!is_complete_wav(&riff(&[FORMAT, DATA, b"LIST\0\0"])));
    }

    #[test]
    fn every_format_chunk_must_be_whole_and_pcm() {
        let mut extensible = FORMAT.to_vec();
        extensible[8..10].copy_from_slice(&0xfffe_u16.to_le_bytes());
        assert!(!is_complete_wav(&riff(&[&extensible, DATA])));
        assert!(!is_complete_wav(&riff(&[
            FORMAT,
            b"fmt \x02\0\0\0\x01\0",
            DATA
        ])));
    }
}
