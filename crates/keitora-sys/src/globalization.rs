// SPDX-License-Identifier: MIT OR Apache-2.0

//! Text in the system's code pages: reading bytes that Windows wrote in the
//! system's ANSI code page, such as the ANSI path of a shortcut file.

use std::io;

use windows_sys::Win32::Globalization::{CP_ACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};

/// `bytes`, text in the system's ANSI code page (`CP_ACP`, such as 1252 on
/// a Western European system), as a `String`, from `MultiByteToWideChar`
/// with `MB_ERR_INVALID_CHARS`.
///
/// The ANSI code page is the system's, the same for every account, the
/// service's included; it is the one Windows uses to write the ANSI forms of
/// paths. Empty input is the empty string, without a call.
///
/// # Errors
///
/// The Win32 error if `bytes` isn't valid in the code page
/// (`ERROR_NO_UNICODE_TRANSLATION`), [`io::ErrorKind::InvalidInput`] if it
/// is longer than `i32::MAX` bytes, and [`io::ErrorKind::InvalidData`] if
/// the result isn't valid UTF-16.
pub fn decode_ansi(bytes: &[u8]) -> io::Result<String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    let input_len = i32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "the text is too long"))?;
    // No code page gives more UTF-16 units than it has bytes: one unit per
    // byte at most in single-byte code pages, and a surrogate pair needs at
    // least two bytes in every multi-byte one.
    let mut wide = vec![0_u16; bytes.len()];
    // SAFETY: `bytes` is readable for `input_len` bytes and `wide` is
    // writable for `input_len` UTF-16 units; both live past the call, which
    // writes nothing beyond the length it is given.
    let written = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MB_ERR_INVALID_CHARS,
            bytes.as_ptr(),
            input_len,
            wide.as_mut_ptr(),
            input_len,
        )
    };
    let written = usize::try_from(written).unwrap_or(0);
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    let units = wide
        .get(..written)
        .ok_or_else(|| io::Error::other("the conversion overran its buffer"))?;
    String::from_utf16(units)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not valid UTF-16"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_reads_the_same_in_every_code_page() {
        assert_eq!(
            decode_ansi(br"C:\Program Files\Zq\zq.exe").expect("decodes"),
            r"C:\Program Files\Zq\zq.exe"
        );
        assert_eq!(decode_ansi(b"").expect("decodes"), "");
    }

    #[test]
    fn a_byte_beyond_ascii_reads_in_the_systems_code_page() {
        // `0xE9` is a whole character in every single-byte code page and
        // the start of one in double-byte ones, so it gives a character or
        // an error, never a panic.
        if let Ok(text) = decode_ansi(b"caf\xE9") {
            assert!(text.starts_with("caf"), "{text}");
        }
        // A lone lead byte, where the code page has them, is an error.
        let _ = decode_ansi(&[0x81]);
    }
}
