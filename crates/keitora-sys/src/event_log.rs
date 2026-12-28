// SPDX-License-Identifier: MIT OR Apache-2.0

//! Windows' event log, for what an administrator must be able to read when a
//! program has nowhere else to say it.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::{FALSE, HANDLE};
use windows_sys::Win32::System::EventLog::{
    DeregisterEventSource, EVENTLOG_ERROR_TYPE, RegisterEventSourceW, ReportEventW,
};

/// The longest text of an event, in UTF-16 units. `ReportEventW` takes at most
/// 31,839 characters a string.
const MAX_TEXT: usize = 16_384;

/// The longest name of a source, in UTF-16 units. They are registry key names,
/// which have at most 255 characters.
const MAX_SOURCE: usize = 255;

/// The id of every event. It selects a text in a source's message file, which a
/// source that isn't registered doesn't have.
const EVENT_ID: u32 = 1;

/// Writes an error event with `text` from `source` to the local computer's log
/// `Application`, with `RegisterEventSourceW` and `ReportEventW`.
///
/// The source needs no registration, and none is made. For one without it,
/// Windows writes to `Application`, and Event Viewer shows a notice of its own
/// before `text`. Any account may write there.
///
/// Both are cut at a length that Windows accepts, and a NUL in them, which would
/// end the string, becomes U+FFFD.
///
/// # Errors
///
/// The Win32 error, as when the event log's service isn't running.
pub fn report_error(source: &str, text: &str) -> io::Result<()> {
    let source = EventSource::open(source)?;
    let text = to_wide_cut(text, MAX_TEXT);
    let strings = [text.as_ptr()];
    // SAFETY: `source.0` is an open event source; `strings` holds the one
    // pointer that the count of 1 says, to `text`, a NUL-terminated UTF-16
    // string; both live past the call, which only reads them. The account and
    // the raw data are optional, and passed as null with a size of 0.
    let reported = unsafe {
        ReportEventW(
            source.0,
            EVENTLOG_ERROR_TYPE,
            0,
            EVENT_ID,
            ptr::null_mut(),
            1,
            0,
            strings.as_ptr(),
            ptr::null(),
        )
    };
    if reported == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// An open event source, closed when dropped.
struct EventSource(HANDLE);

impl EventSource {
    /// Opens the source `name` of the local computer.
    fn open(name: &str) -> io::Result<Self> {
        let name = to_wide_cut(name, MAX_SOURCE);
        // SAFETY: a null server is the local computer; `name` is a
        // NUL-terminated UTF-16 string that lives past the call.
        let handle = unsafe { RegisterEventSourceW(ptr::null(), name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }
}

impl Drop for EventSource {
    fn drop(&mut self) {
        // SAFETY: the handle came from `RegisterEventSourceW`, this value owns
        // it alone, and it is closed once, here.
        let _ = unsafe { DeregisterEventSource(self.0) };
    }
}

/// `text` as a NUL-terminated UTF-16 string of at most `max` units before the
/// NUL, cut between characters, with each NUL in it replaced by U+FFFD.
fn to_wide_cut(text: &str, max: usize) -> Vec<u16> {
    let mut wide = Vec::new();
    for character in text.chars() {
        let character = if character == '\0' {
            char::REPLACEMENT_CHARACTER
        } else {
            character
        };
        if wide.len().saturating_add(character.len_utf16()) > max {
            break;
        }
        wide.extend_from_slice(character.encode_utf16(&mut [0; 2]));
    }
    wide.push(0);
    wide
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_between_characters_and_ends_at_its_only_nul() {
        assert_eq!(to_wide_cut("", 4), [0]);
        assert_eq!(to_wide_cut("a\0b", 4), [0x61, 0xFFFD, 0x62, 0]);
        assert_eq!(to_wide_cut("abcde", 4), [0x61, 0x62, 0x63, 0x64, 0]);
        // Two units, of which only the first would fit.
        assert_eq!(to_wide_cut("abc\u{1F345}", 4), [0x61, 0x62, 0x63, 0]);
    }

    /// It leaves two events in the log, so it only runs on CI, whose computers
    /// are thrown away.
    #[test]
    fn writes_an_event_whatever_the_text() {
        if std::env::var_os("CI").is_none() {
            eprintln!("skipped: only on CI, as it writes to this computer's event log");
            return;
        }
        report_error("Keitora-test", "a unit test of keitora-sys").expect("writes");
        report_error("Keitora-test", &"\0x".repeat(100_000)).expect("writes a cut text");
    }
}
