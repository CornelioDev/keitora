// SPDX-License-Identifier: MIT OR Apache-2.0

//! The folders Windows keeps for a purpose, wherever they are on this computer.

use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::path::PathBuf;
use std::ptr;

use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramData, SHGetKnownFolderPath};
use windows_sys::core::PWSTR;

/// The longest path Windows allows, in UTF-16 units.
const MAX_PATH_UNITS: usize = 32_768;

/// The folder of the data that programs share between users, usually
/// `C:\ProgramData`, from `SHGetKnownFolderPath` with `FOLDERID_ProgramData`.
///
/// Windows doesn't read the environment variable `ProgramData` for it. It does
/// read `SystemDrive`: the folder is kept in the registry as
/// `%SystemDrive%\ProgramData` (seen on Windows 11). So a caller that doesn't
/// trust its environment must check that variable.
///
/// # Errors
///
/// The `HRESULT` of the call, as when the folder doesn't exist.
pub fn program_data() -> io::Result<PathBuf> {
    let mut path = TaskMemory(ptr::null_mut());
    // SAFETY: the id is a constant that lives past the call; no flags and no
    // token (null: the calling user, though this folder is the same for all);
    // `path.0` is a valid place for the string's pointer, which `path` frees,
    // also after a failure, as the call's documentation asks for.
    let result =
        unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, 0, ptr::null_mut(), &mut path.0) };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    path.to_os_string().map(PathBuf::from)
}

/// A string that Windows allocated for its caller to free with
/// `CoTaskMemFree`, or null; freed when dropped.
struct TaskMemory(PWSTR);

impl TaskMemory {
    /// A copy of the string.
    fn to_os_string(&self) -> io::Result<OsString> {
        if self.0.is_null() {
            return Err(io::Error::other("Windows returned no path"));
        }
        let mut units = Vec::new();
        for index in 0..MAX_PATH_UNITS {
            // SAFETY: the string isn't null and ends with a NUL, and no unit
            // before this one was it, so this one is still in the string.
            let unit = unsafe { self.0.wrapping_add(index).read() };
            if unit == 0 {
                return Ok(OsString::from_wide(&units));
            }
            units.push(unit);
        }
        Err(io::Error::other("the path is longer than any path"))
    }
}

impl Drop for TaskMemory {
    fn drop(&mut self) {
        // SAFETY: the pointer is null, which is allowed, or a string that
        // `SHGetKnownFolderPath` allocated for its caller to free this way; this
        // value owns it alone and frees it once, here.
        unsafe { CoTaskMemFree(self.0.cast::<c_void>()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_data_folder() {
        let folder = program_data().expect("finds it");
        assert!(folder.is_absolute(), "{}", folder.display());
        assert!(folder.is_dir(), "{}", folder.display());
    }
}
