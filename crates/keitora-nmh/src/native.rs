// SPDX-License-Identifier: MIT OR Apache-2.0

//! Native messaging framing, as Chrome and Edge speak it with a host over
//! its standard input and output: a 4-byte length in native byte order
//! (little-endian on every Windows machine Keitora runs on), then that many
//! bytes of UTF-8 JSON.

use std::fmt;
use std::io::{self, Read, Write};

use keitora_ipc::MAX_FRAME_LEN;

/// The largest message Chrome accepts from a host: 1 MiB. A longer one makes
/// it drop the connection, so the host never writes one.
pub(crate) const BROWSER_MAX: usize = 1_048_576;

/// Why the browser's input couldn't be read.
#[derive(Debug)]
pub(crate) enum ReadError {
    /// A message declared a length over [`MAX_FRAME_LEN`]. Its body was
    /// neither read nor allocated.
    TooLong,
    /// The input ended inside a message.
    Truncated,
    /// Reading failed.
    Io,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLong => "the browser sent a message longer than the limit",
            Self::Truncated => "the browser's input ended inside a message",
            Self::Io => "couldn't read the browser's messages",
        })
    }
}

/// Reads the next message from `input` and returns its body, or `None` if
/// the input ends before a message starts.
///
/// The declared length is checked before anything is allocated: one over
/// [`MAX_FRAME_LEN`], the most a pipe frame may hold, is
/// [`ReadError::TooLong`].
///
/// # Errors
///
/// [`ReadError::TooLong`], [`ReadError::Truncated`] if the input ends inside
/// the length or the body, and [`ReadError::Io`] if reading fails.
pub(crate) fn read_message(input: &mut impl Read) -> Result<Option<Vec<u8>>, ReadError> {
    let mut length = [0_u8; 4];
    let mut filled = 0_usize;
    while let Some(rest) = length.get_mut(filled..).filter(|rest| !rest.is_empty()) {
        match input.read(rest) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(ReadError::Truncated),
            Ok(count) => filled = filled.saturating_add(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(ReadError::Io),
        }
    }
    let length = usize::try_from(u32::from_le_bytes(length)).map_err(|_| ReadError::TooLong)?;
    if length > MAX_FRAME_LEN {
        return Err(ReadError::TooLong);
    }
    let mut body = vec![0_u8; length];
    input.read_exact(&mut body).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            ReadError::Truncated
        } else {
            ReadError::Io
        }
    })?;
    Ok(Some(body))
}

/// Writes `body` to `output` as one message and flushes it.
///
/// # Errors
///
/// The error of the write, or [`io::ErrorKind::InvalidInput`] if `body` is
/// longer than [`BROWSER_MAX`], in which case nothing is written.
pub(crate) fn write_message(output: &mut impl Write, body: &[u8]) -> io::Result<()> {
    if body.len() > BROWSER_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a message over the browser's limit",
        ));
    }
    let length = u32::try_from(body.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
    output.write_all(&length.to_le_bytes())?;
    output.write_all(body)?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(body: &[u8]) -> Vec<u8> {
        let mut bytes = u32::try_from(body.len())
            .expect("a short body")
            .to_le_bytes()
            .to_vec();
        bytes.extend_from_slice(body);
        bytes
    }

    /// Reads one byte per call, as a pipe fed byte by byte would.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            match (self.0.split_first(), buffer.first_mut()) {
                (Some((byte, rest)), Some(slot)) => {
                    *slot = *byte;
                    self.0 = rest;
                    Ok(1)
                }
                _ => Ok(0),
            }
        }
    }

    #[test]
    fn messages_are_read_in_order_and_the_end_between_them_is_clean() {
        let mut bytes = message(b"{\"a\":1}");
        bytes.extend(message(b""));
        bytes.extend(message(b"[2]"));
        let mut input = bytes.as_slice();
        assert_eq!(
            read_message(&mut input).unwrap(),
            Some(b"{\"a\":1}".to_vec())
        );
        assert_eq!(read_message(&mut input).unwrap(), Some(Vec::new()));
        assert_eq!(read_message(&mut input).unwrap(), Some(b"[2]".to_vec()));
        assert_eq!(read_message(&mut input).unwrap(), None);
    }

    #[test]
    fn a_message_read_a_byte_at_a_time_is_whole() {
        let bytes = message(b"{\"split\":true}");
        let mut input = Trickle(&bytes);
        assert_eq!(
            read_message(&mut input).unwrap(),
            Some(b"{\"split\":true}".to_vec())
        );
        assert_eq!(read_message(&mut input).unwrap(), None);
    }

    #[test]
    fn an_end_inside_the_length_or_the_body_is_truncated() {
        let bytes = message(b"{\"a\":1}");
        for cut in [1, 3, 4, 6] {
            let mut input = bytes.get(..cut).expect("in range");
            assert!(
                matches!(read_message(&mut input), Err(ReadError::Truncated)),
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn a_length_over_the_frame_limit_is_refused_before_the_body() {
        for length in [MAX_FRAME_LEN + 1, u32::MAX as usize] {
            let mut bytes = u32::try_from(length).expect("fits").to_le_bytes().to_vec();
            bytes.extend_from_slice(b"{}");
            let mut input = bytes.as_slice();
            assert!(matches!(read_message(&mut input), Err(ReadError::TooLong)));
            assert_eq!(input, b"{}", "the body wasn't read");
        }
    }

    #[test]
    fn a_message_is_written_with_its_length_first() {
        let mut output = Vec::new();
        write_message(&mut output, b"{\"b\":2}").unwrap();
        assert_eq!(output, message(b"{\"b\":2}"));
    }

    #[test]
    fn a_body_over_the_browser_s_limit_is_not_written() {
        let mut output = Vec::new();
        write_message(&mut output, &vec![b'a'; BROWSER_MAX]).unwrap();
        assert_eq!(output.len(), BROWSER_MAX + 4);
        let mut output = Vec::new();
        let error = write_message(&mut output, &vec![b'a'; BROWSER_MAX + 1]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(output.is_empty());
    }

    #[test]
    fn errors_say_nothing_about_the_input() {
        for error in [ReadError::TooLong, ReadError::Truncated, ReadError::Io] {
            assert!(!error.to_string().is_empty());
        }
    }
}
