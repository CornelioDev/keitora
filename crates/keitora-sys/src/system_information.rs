// SPDX-License-Identifier: MIT OR Apache-2.0

//! Facts about the system's installation, such as where Windows is.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt as _;

use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

/// Room for the Windows directory, in UTF-16 units: `MAX_PATH`, which the
/// directory never exceeds, twice over.
const CAPACITY: usize = 520;

/// The system's Windows directory, such as `C:\Windows`, from
/// `GetSystemWindowsDirectoryW`.
///
/// Unlike `GetWindowsDirectoryW`, it is the same for every user, also on a
/// terminal server, and unlike `%SystemRoot%` no process can change it.
///
/// # Errors
///
/// Returns the Win32 error, or an error if the directory doesn't fit in
/// twice `MAX_PATH`, which Windows never installs to.
pub fn system_windows_directory() -> io::Result<OsString> {
    let mut buffer = [0_u16; CAPACITY];
    let size = u32::try_from(buffer.len()).map_err(|_| io::Error::other("a buffer too large"))?;
    // SAFETY: `buffer` is writable for `size` UTF-16 units and lives past
    // the call.
    let written = unsafe { GetSystemWindowsDirectoryW(buffer.as_mut_ptr(), size) };
    let written = usize::try_from(written).map_err(|_| io::Error::other("a length too large"))?;
    if written == 0 {
        return Err(io::Error::last_os_error());
    }
    // Too small: `written` is then the size needed, with the NUL.
    let directory = buffer
        .get(..written)
        .filter(|_| written < CAPACITY)
        .ok_or_else(|| io::Error::other("the Windows directory's path is too long"))?;
    Ok(OsString::from_wide(directory))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_windows_directory() {
        let directory = system_windows_directory().expect("reads");
        let text = directory.to_string_lossy();
        assert!(text.get(1..3) == Some(":\\"), "{text}");
        assert!(
            std::path::Path::new(&directory)
                .join("explorer.exe")
                .is_file()
        );
    }
}
