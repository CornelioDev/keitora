// SPDX-License-Identifier: MIT OR Apache-2.0

//! The registry: reading a text value of `HKEY_LOCAL_MACHINE`, which only
//! administrators can write.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

/// How many bytes [`local_machine_string`] makes room for at first.
const FIRST_CAPACITY: usize = 1024;

/// The most bytes [`local_machine_string`] reads: a path of the longest
/// length Windows allows, with its NUL.
const MAX_CAPACITY: usize = 65_536;

/// The text value `value` of the key `subkey` of `HKEY_LOCAL_MACHINE`, such
/// as `ProfileImagePath` of
/// `SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\<SID>`, from
/// `RegGetValueW` restricted to `REG_SZ`.
///
/// A `REG_EXPAND_SZ` value is expanded, with the calling process's
/// environment (`%SystemDrive%` and the like), and read as `REG_SZ`; a value
/// of any other type is an error. The text ends at its first NUL.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `subkey` or `value` has a NUL; the
/// Win32 error otherwise, such as `ERROR_FILE_NOT_FOUND` (2) when the key
/// or the value doesn't exist, or `ERROR_UNSUPPORTED_TYPE` when the value
/// isn't text; an error if it is longer than 64 KiB.
pub fn local_machine_string(subkey: &str, value: &str) -> io::Result<OsString> {
    let subkey = to_wide(OsStr::new(subkey))?;
    let value = to_wide(OsStr::new(value))?;
    let mut capacity = FIRST_CAPACITY;
    loop {
        // `u16` items give the buffer the alignment of UTF-16 text.
        let mut buffer = vec![0_u16; capacity.div_ceil(2)];
        let mut size = u32::try_from(size_of_val(buffer.as_slice()))
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        // SAFETY: `subkey` and `value` are NUL-terminated UTF-16 strings that
        // live past the call; `buffer` is writable for `size` bytes and
        // lives past it; `size` is a valid in/out place for the length; the
        // type out parameter is optional and passed as null.
        let error = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                buffer.as_mut_ptr().cast::<c_void>(),
                &raw mut size,
            )
        };
        if error == ERROR_SUCCESS {
            let units = usize::try_from(size)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?
                .checked_div(2)
                .unwrap_or(0);
            let text = buffer
                .get(..units)
                .ok_or_else(|| io::Error::other("the value overran its buffer"))?;
            let end = text.iter().position(|&unit| unit == 0).unwrap_or(units);
            let text = text.get(..end).unwrap_or_default();
            return Ok(OsString::from_wide(text));
        }
        // Too small: `size` is then the size needed, in bytes.
        let needed = usize::try_from(size).unwrap_or(usize::MAX);
        if error != ERROR_MORE_DATA || needed > MAX_CAPACITY || needed <= capacity {
            return Err(io::Error::from_raw_os_error(
                i32::try_from(error).unwrap_or(i32::MAX),
            ));
        }
        capacity = needed;
    }
}

/// `text` as a NUL-terminated UTF-16 string.
fn to_wide(text: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a registry name can't contain NUL",
        ));
    }
    wide.push(0);
    Ok(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key of Windows's own version, present on every installation.
    const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    #[test]
    fn reads_a_text_value() {
        let root = local_machine_string(CURRENT_VERSION, "SystemRoot").expect("reads");
        let text = root.to_string_lossy();
        assert_eq!(text.get(1..3), Some(r":\"), "{text}");
    }

    #[test]
    fn expands_an_expandable_value() {
        // `ProgramData` of `ProfileList` is `%SystemDrive%\ProgramData`.
        let data = local_machine_string(&format!(r"{CURRENT_VERSION}\ProfileList"), "ProgramData")
            .expect("reads");
        let text = data.to_string_lossy();
        assert!(!text.contains('%'), "{text}");
        assert_eq!(text.get(1..3), Some(r":\"), "{text}");
    }

    #[test]
    fn a_missing_value_or_key_is_not_found() {
        for (key, value) in [
            (CURRENT_VERSION, "ZqNoSuchValue7731"),
            (r"SOFTWARE\ZqNoSuchKey7731", "Value"),
        ] {
            let error = local_machine_string(key, value).expect_err("missing");
            assert_eq!(error.raw_os_error(), Some(2), "{key} {value}: {error}");
        }
    }

    #[test]
    fn a_value_that_isnt_text_is_an_error() {
        // `InstallDate` is a `REG_DWORD`.
        assert!(local_machine_string(CURRENT_VERSION, "InstallDate").is_err());
    }

    #[test]
    fn a_nul_is_refused() {
        let error = local_machine_string("a\0b", "c").expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let error = local_machine_string(CURRENT_VERSION, "c\0").expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
