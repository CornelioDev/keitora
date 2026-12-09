// SPDX-License-Identifier: MIT OR Apache-2.0

//! Drives and files: what kind of drive a root is, and the long, normalized
//! name of a local file, read without following reparse points.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_COMPLETE_IF_OPLOCKED, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT,
    NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetDriveTypeW, GetFinalPathNameByHandleW, SYNCHRONIZE, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::WindowsProgramming::{
    DRIVE_CDROM, DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOTE, DRIVE_REMOVABLE,
};

/// How many UTF-16 units [`LocalFile::normalized_path`] makes room for at
/// first.
const FIRST_PATH_CAPACITY: usize = 1024;

/// The longest path, in UTF-16 units, with its NUL.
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

/// A file opened for reading its attributes and name only, closed when
/// dropped.
#[derive(Debug)]
pub struct LocalFile {
    /// The handle, never null.
    handle: OwnedHandle,
}

/// Opens the existing file at `nt_path`, an NT path such as
/// `\Device\HarddiskVolume3\Games\GAME~1.EXE` (as
/// [`ProcessHandle::native_image_path`](crate::process::ProcessHandle::native_image_path)
/// gives it), from `NtCreateFile`, refusing every file-system reparse point.
///
/// - `OBJ_DONT_REPARSE`: if any component of the path, the file included,
///   is a reparse point (a junction, a symbolic link, a mount point), the
///   open fails instead of following it. So a path on a local volume stays
///   on it: no link can send it to a network share. Object-manager links,
///   such as the `C:` of `\??\C:\…`, are still followed (measured on
///   Windows 11), which is why the path must start with the volume's device
///   (`\Device\HarddiskVolume3`), where no user can create a link.
/// - `FILE_COMPLETE_IF_OPLOCKED`: if someone holds an opportunistic lock on
///   the file, the open returns at once instead of waiting for the lock to
///   be broken.
/// - Access is `FILE_READ_ATTRIBUTES` and `SYNCHRONIZE` only, sharing
///   everything, so it disturbs no one who has the file open.
///
/// Together, on a local volume, it waits on no network and no other
/// process. A path on a network redirector (`\Device\Mup\…`) would still
/// reach the network: callers must check that the file is local first.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `nt_path` has a NUL or is longer than
/// an NT path can be; otherwise the Win32 error of the NT status, such as
/// `ERROR_REPARSE_POINT_ENCOUNTERED` (4395) for a reparse point.
pub fn open_without_reparse(nt_path: &OsStr) -> io::Result<LocalFile> {
    let wide: Vec<u16> = nt_path.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a path can't contain NUL",
        ));
    }
    let bytes = wide
        .len()
        .checked_mul(2)
        .and_then(|bytes| u16::try_from(bytes).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path is too long"))?;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        // `NtCreateFile` only reads the name.
        Buffer: wide.as_ptr().cast_mut(),
    };
    let attributes = OBJECT_ATTRIBUTES {
        Length: u32::try_from(size_of::<OBJECT_ATTRIBUTES>())
            .map_err(|_| io::Error::other("OBJECT_ATTRIBUTES is too large"))?,
        RootDirectory: ptr::null_mut(),
        ObjectName: &raw const name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut status_block = IO_STATUS_BLOCK::default();
    let mut raw: HANDLE = ptr::null_mut();
    // SAFETY: `raw` and `status_block` are valid places for what the call
    // writes; `attributes` and the `name` and `wide` it points to live past
    // the call, which only reads them; no allocation size and no extended
    // attributes are passed (null and 0).
    let status = unsafe {
        NtCreateFile(
            &raw mut raw,
            FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &raw const attributes,
            &raw mut status_block,
            ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_COMPLETE_IF_OPLOCKED,
            ptr::null(),
            0,
        )
    };
    // Success and information statuses are not negative; with
    // `FILE_COMPLETE_IF_OPLOCKED`, `STATUS_OPLOCK_BREAK_IN_PROGRESS` is one.
    if status < 0 {
        return Err(status_error(status));
    }
    if raw.is_null() {
        return Err(io::Error::other("NtCreateFile returned no handle"));
    }
    // SAFETY: `raw` is a file handle that `NtCreateFile` just returned and
    // that only this function owns, so the `OwnedHandle` is its sole owner
    // and closes it exactly once.
    let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
    Ok(LocalFile { handle })
}

impl LocalFile {
    /// The file's full path with every component in its long, normalized
    /// form, from `GetFinalPathNameByHandleW` with `FILE_NAME_NORMALIZED` and
    /// `VOLUME_NAME_DOS`, such as `\\?\C:\Games\Epic Games Launcher.exe`.
    ///
    /// The file system answers from the open file, on its own volume.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error, for instance when the volume has no drive
    /// letter.
    pub fn normalized_path(&self) -> io::Result<OsString> {
        let mut capacity = FIRST_PATH_CAPACITY;
        loop {
            let mut buffer = vec![0_u16; capacity];
            let size = u32::try_from(buffer.len())
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            // SAFETY: the handle is an open file handle; `buffer` is
            // writable for `size` UTF-16 units and lives past the call.
            let written = unsafe {
                GetFinalPathNameByHandleW(
                    self.handle.as_raw_handle(),
                    buffer.as_mut_ptr(),
                    size,
                    FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
                )
            };
            let written = usize::try_from(written)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            if written == 0 {
                return Err(io::Error::last_os_error());
            }
            if written < capacity {
                let path = buffer
                    .get(..written)
                    .ok_or_else(|| io::Error::other("the path overran its buffer"))?;
                return Ok(OsString::from_wide(path));
            }
            // Too small: `written` is the size needed, with the NUL.
            if written > MAX_PATH_CAPACITY || capacity >= MAX_PATH_CAPACITY {
                return Err(io::Error::other("the path is longer than any path"));
            }
            capacity = written;
        }
    }
}

/// The Win32 error of the NT status `status`, from `RtlNtStatusToDosError`.
fn status_error(status: NTSTATUS) -> io::Error {
    // SAFETY: a pure translation of a status code; it reads no memory of
    // ours.
    let code = unsafe { RtlNtStatusToDosError(status) };
    i32::try_from(code).map_or_else(
        |_| io::Error::other("an NT status with no Win32 error"),
        io::Error::from_raw_os_error,
    )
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
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::*;
    use crate::process::{ProcessAccess, ProcessHandle, current_process_id};

    /// `path` without a leading `\\?\`, lower-cased, for comparing.
    fn comparable(path: &OsStr) -> String {
        let text = path.to_string_lossy().to_lowercase();
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }

    /// The NT path of the volume that holds this test binary, such as
    /// `\Device\HarddiskVolume3`, and the binary's drive path.
    fn volume_and_exe() -> (String, PathBuf) {
        let process =
            ProcessHandle::open(current_process_id(), ProcessAccess::Inspect).expect("opens");
        let native = process
            .native_image_path()
            .expect("the native path")
            .to_string_lossy()
            .into_owned();
        let exe = std::env::current_exe().expect("the test binary's path");
        let drive_relative = exe.to_str().expect("UTF-8").get(2..).expect("a drive path");
        let volume = native
            .get(
                ..native
                    .len()
                    .checked_sub(drive_relative.len())
                    .expect("longer"),
            )
            .expect("the native path ends with the drive path")
            .to_owned();
        (volume, exe)
    }

    /// The NT path of `path`, which must be on the test binary's volume.
    fn nt_path(volume: &str, path: &Path) -> OsString {
        let text = path.to_str().expect("UTF-8");
        OsString::from(format!("{volume}{}", text.get(2..).expect("a drive path")))
    }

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
    fn opens_a_native_path_and_reads_its_normalized_name() {
        let (volume, exe) = volume_and_exe();
        let file = open_without_reparse(&nt_path(&volume, &exe)).expect("opens");
        assert_eq!(
            comparable(&file.normalized_path().expect("the name")),
            comparable(exe.as_os_str())
        );
    }

    #[test]
    fn refuses_a_junction_on_the_way() {
        let (volume, exe) = volume_and_exe();
        let root = exe
            .parent()
            .expect("a folder")
            .join(format!("keitora-sys-reparse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let real = root.join("real");
        std::fs::create_dir_all(&real).expect("a folder");
        std::fs::write(real.join("file.exe"), b"x").expect("a file");
        let link = root.join("link");
        // A junction needs no privilege, unlike a symbolic link.
        let made = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .expect("cmd runs");
        assert!(made.status.success(), "{made:?}");

        let direct = open_without_reparse(&nt_path(&volume, &real.join("file.exe")));
        let through_link = open_without_reparse(&nt_path(&volume, &link.join("file.exe")));
        let _ = std::fs::remove_dir_all(&root);

        direct.expect("the real path opens");
        let error = through_link.expect_err("a junction is never followed");
        // ERROR_REPARSE_POINT_ENCOUNTERED
        assert_eq!(error.raw_os_error(), Some(4395), "{error}");
    }

    #[test]
    fn a_missing_file_or_a_nul_is_an_error() {
        let (volume, exe) = volume_and_exe();
        let missing = exe.with_file_name("zq-no-such-file-7731.exe");
        assert!(open_without_reparse(&nt_path(&volume, &missing)).is_err());
        let error = open_without_reparse(OsStr::new("\\Device\\a\0b")).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
