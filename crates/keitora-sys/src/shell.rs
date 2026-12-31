// SPDX-License-Identifier: MIT OR Apache-2.0

//! Opening things as Windows' shell would.

use std::io;
use std::mem;
use std::ptr;

use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// The only kind of address [`open_web_page`] takes.
const HTTPS: &str = "https://";

/// Opens the web page at `address` in the user's default browser, with
/// `ShellExecuteExW`.
///
/// Only `https://` addresses, so that nothing this opens can be a program or
/// a file. The calling thread should be in a single-threaded apartment
/// ([`crate::com::enter_apartment`]). The call can take a while, such as when
/// the browser is starting, so not on a thread that must stay responsive; it
/// shows no error dialog.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `address` isn't an `https://` address or
/// holds a NUL; otherwise the Win32 error.
pub fn open_web_page(address: &str) -> io::Result<()> {
    if !address.starts_with(HTTPS) || address.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not an https address",
        ));
    }
    let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
    let file: Vec<u16> = address.encode_utf16().chain([0]).collect();
    let size = u32::try_from(mem::size_of::<SHELLEXECUTEINFOW>())
        .map_err(|_| io::Error::other("a structure too large"))?;
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size,
        // Finish before returning, as the thread may end right after, and
        // report a failure instead of showing a dialog.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: ptr::null(),
        lpDirectory: ptr::null(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: `info` is a `SHELLEXECUTEINFOW` with its size set; its two
    // strings are NUL-terminated and, like `info`, live past the call, and
    // every other pointer in it is null.
    let opened = unsafe { ShellExecuteExW(&raw mut info) };
    if opened == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only refusals: nothing here opens anything.

    #[test]
    fn anything_but_an_https_address_is_refused() {
        for address in [
            "",
            "calc.exe",
            r"C:\Windows\System32\calc.exe",
            "file:///C:/Windows/System32/calc.exe",
            "http://example.com",
            "HTTPS://example.com",
            "https://example.com\0calc.exe",
        ] {
            let error = open_web_page(address).expect_err(address);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{address}");
        }
    }
}
