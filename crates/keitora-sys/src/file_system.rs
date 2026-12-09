// SPDX-License-Identifier: MIT OR Apache-2.0

//! Drives and path names: what kind of drive a root is, and the long form
//! of a path written with 8.3 short names.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};

use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLongPathNameW};
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};

/// How many UTF-16 units [`long_path_name`] makes room for at first.
const FIRST_PATH_CAPACITY: usize = 1024;

/// The longest Win32 path, in UTF-16 units, with its NUL.
const MAX_PATH_CAPACITY: usize = 32_768;

/// What kind of drive a root directory is on, from `GetDriveTypeW`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveType {
    /// A removable drive, such as a USB stick.
    Removable,
    /// A fixed drive, such as a hard disk or an SSD.
    Fixed,
    /// A network drive.
    Remote,
    /// A CD or DVD drive.
    CdRom,
    /// A RAM disk.
    RamDisk,
    /// The root doesn't exist, isn't a root, or its kind is unknown.
    Unknown,
}

impl DriveType {
    /// Whether the drive is on this machine: anything but
    /// [`DriveType::Remote`] and [`DriveType::Unknown`].
    #[must_use]
    pub const fn is_local(self) -> bool {
        matches!(
            self,
            Self::Removable | Self::Fixed | Self::CdRom | Self::RamDisk
        )
    }
}

/// The kind of drive `root` is, such as `C:\`, from `GetDriveTypeW`. The
/// root needs its trailing backslash.
///
/// A root with a NUL in it is [`DriveType::Unknown`].
#[must_use]
pub fn drive_type(root: &OsStr) -> DriveType {
    let Some(wide) = to_wide(root) else {
        return DriveType::Unknown;
    };
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives past the
    // call, which only reads it.
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    match kind {
        DRIVE_REMOVABLE => DriveType::Removable,
        DRIVE_FIXED => DriveType::Fixed,
        DRIVE_REMOTE => DriveType::Remote,
        DRIVE_CDROM => DriveType::CdRom,
        DRIVE_RAMDISK => DriveType::RamDisk,
        // `DRIVE_NO_ROOT_DIR`, `DRIVE_UNKNOWN`, and any kind added later.
        _ => DriveType::Unknown,
    }
}

/// The long form of `path`, with each 8.3 short name (`PROGRA~1`) replaced
/// by the long name it stands for, from `GetLongPathNameW`.
///
/// It reads the file system: every folder of the path, and the file, must
/// exist and be readable by the caller. Callers that run as `SYSTEM` must
/// not pass a network or UNC path, which would make Windows sign in to a
/// remote server.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `path` has a NUL; otherwise the Win32
/// error, such as `ERROR_FILE_NOT_FOUND`.
pub fn long_path_name(path: &OsStr) -> io::Result<OsString> {
    let wide = to_wide(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path can't contain NUL"))?;
    let mut capacity = FIRST_PATH_CAPACITY;
    loop {
        let mut buffer = vec![0_u16; capacity];
        let size =
            u32::try_from(buffer.len()).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        // SAFETY: `wide` is a NUL-terminated UTF-16 string, and `buffer` is
        // writable for `size` UTF-16 units; both live past the call.
        let written = unsafe { GetLongPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), size) };
        let written =
            usize::try_from(written).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        if written < capacity {
            let long = buffer
                .get(..written)
                .ok_or_else(|| io::Error::other("the long path overran its buffer"))?;
            return Ok(OsString::from_wide(long));
        }
        // Too small: `written` is the size needed, with the NUL.
        if written > MAX_PATH_CAPACITY || capacity >= MAX_PATH_CAPACITY {
            return Err(io::Error::other(
                "the long path is longer than any Win32 path",
            ));
        }
        capacity = written;
    }
}

/// `text` as a NUL-terminated UTF-16 string, or `None` if it holds a NUL.
fn to_wide(text: &OsStr) -> Option<Vec<u16>> {
    let mut wide: Vec<u16> = text.encode_wide().collect();
    if wide.contains(&0) {
        return None;
    }
    wide.push(0);
    Some(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_drive_is_local() {
        let windows = crate::system_information::system_windows_directory().expect("reads");
        let root = windows
            .to_string_lossy()
            .get(..3)
            .expect("a drive")
            .to_owned();
        assert!(drive_type(OsStr::new(&root)).is_local(), "{root}");
    }

    #[test]
    fn a_missing_root_is_unknown() {
        assert_eq!(drive_type(OsStr::new("not a root")), DriveType::Unknown);
        assert_eq!(drive_type(OsStr::new("C:\\\0")), DriveType::Unknown);
        assert!(!DriveType::Remote.is_local());
        assert!(!DriveType::Unknown.is_local());
    }

    #[test]
    fn expands_an_existing_path_and_fails_on_a_missing_one() {
        let exe = std::env::current_exe().expect("the test binary's path");
        let long = long_path_name(exe.as_os_str()).expect("expands");
        assert_eq!(
            long.to_string_lossy().to_lowercase(),
            exe.to_string_lossy().to_lowercase()
        );
        let missing = exe.with_file_name("zq-no-such-file-7731.exe");
        assert!(long_path_name(missing.as_os_str()).is_err());
        let error = long_path_name(OsStr::new("C:\\a\0b")).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
