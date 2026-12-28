// SPDX-License-Identifier: MIT OR Apache-2.0

//! Drives and files: what kind of drive a root is, the long, normalized
//! name of a local file, directories listed and read without following
//! reparse points, a file or directory held open as itself with its
//! attributes and link count, a directory created with a security
//! descriptor, and a file or directory renamed without replacing another.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::offset_of;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_COMPLETE_IF_OPLOCKED, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
    FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_OPTIONS, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    ERROR_NO_MORE_FILES, FALSE, HANDLE, NTSTATUS, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE,
    RtlNtStatusToDosError, STATUS_OPLOCK_BREAK_IN_PROGRESS, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES,
    FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo,
    GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx,
    GetFinalPathNameByHandleW, MoveFileExW, READ_CONTROL, SYNCHRONIZE, VOLUME_NAME_DOS, WRITE_DAC,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::security::SecurityDescriptor;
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
    let (handle, _status) = open_no_reparse(
        None,
        nt_path,
        FILE_READ_ATTRIBUTES | SYNCHRONIZE,
        FILE_NON_DIRECTORY_FILE,
    )?;
    Ok(LocalFile { handle })
}

/// Opens the existing file or directory `name` with `NtCreateFile`, never
/// following a file-system reparse point (`OBJ_DONT_REPARSE`), sharing
/// everything, synchronous, and without waiting for an opportunistic lock
/// another process holds (`FILE_COMPLETE_IF_OPLOCKED`). `name` is an NT
/// path when `root` is `None`, otherwise a name relative to the directory
/// `root`. `options` adds to those create options, such as
/// `FILE_DIRECTORY_FILE`.
///
/// Returns the handle and the success or information status, which is
/// `STATUS_OPLOCK_BREAK_IN_PROGRESS` when the open broke someone's
/// opportunistic lock.
fn open_no_reparse(
    root: Option<&OwnedHandle>,
    name: &OsStr,
    access: FILE_ACCESS_RIGHTS,
    options: NTCREATEFILE_CREATE_OPTIONS,
) -> io::Result<(OwnedHandle, NTSTATUS)> {
    let wide: Vec<u16> = name.encode_wide().collect();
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
        RootDirectory: root.map_or(ptr::null_mut(), AsRawHandle::as_raw_handle),
        ObjectName: &raw const name,
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        SecurityDescriptor: ptr::null(),
        SecurityQualityOfService: ptr::null(),
    };
    let mut status_block = IO_STATUS_BLOCK::default();
    let mut raw: HANDLE = ptr::null_mut();
    // SAFETY: `raw` and `status_block` are valid places for what the call
    // writes; `attributes` and the `name` and `wide` it points to live past
    // the call, which only reads them; the root directory, if any, is an
    // open handle borrowed for the call; no allocation size and no extended
    // attributes are passed (null and 0).
    let status = unsafe {
        NtCreateFile(
            &raw mut raw,
            access,
            &raw const attributes,
            &raw mut status_block,
            ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_COMPLETE_IF_OPLOCKED,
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
    Ok((handle, status))
}

/// How many bytes [`Directory::read_entries`] asks for at a time.
const DIRECTORY_BUFFER: usize = 64 * 1024;

/// A directory opened for listing its entries and opening them by name,
/// never through a reparse point; closed when dropped.
///
/// Every open goes through `NtCreateFile` with `OBJ_DONT_REPARSE`, and the
/// entries are opened relative to this handle, so a folder of the tree
/// can't be swapped for a junction or a symbolic link between listing it and
/// opening what is in it: such a link makes the open fail instead of being
/// followed. With `FILE_COMPLETE_IF_OPLOCKED`, no open waits for another
/// process's opportunistic lock.
#[derive(Debug)]
pub struct Directory {
    /// The handle, opened with `FILE_LIST_DIRECTORY`; never null.
    handle: OwnedHandle,
}

/// One entry of a [`Directory`], as [`Directory::read_entries`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    /// Its name, without a path.
    pub name: OsString,
    /// Its file attributes (`FILE_ATTRIBUTE_*`).
    pub attributes: u32,
    /// Its size in bytes, as the directory recorded it: a file may have
    /// grown or shrunk since.
    pub len: u64,
}

impl DirectoryEntry {
    /// Whether it is a directory (`FILE_ATTRIBUTE_DIRECTORY`).
    #[must_use]
    pub const fn is_directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// Whether it is a reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`): a
    /// junction, a symbolic link, a mount point or another kind.
    #[must_use]
    pub const fn is_reparse_point(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    /// Whether it is the directory itself (`.`) or its parent (`..`).
    #[must_use]
    pub fn is_dot(&self) -> bool {
        self.name == "." || self.name == ".."
    }
}

impl Directory {
    /// Opens the directory at `nt_path`, an NT path such as
    /// `\??\C:\ProgramData\Microsoft`, for listing, from `NtCreateFile` with
    /// `OBJ_DONT_REPARSE`: if any component of the path, the directory
    /// included, is a file-system reparse point, the open fails with
    /// `ERROR_REPARSE_POINT_ENCOUNTERED` (4395) instead of following it.
    /// Object-manager links, such as the `C:` of `\??\C:\…`, are followed,
    /// as [`open_without_reparse`] says; callers check that the drive is
    /// local.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `nt_path` has a NUL or is too
    /// long; [`io::ErrorKind::WouldBlock`] if the open broke another
    /// process's opportunistic lock; otherwise the Win32 error of the NT
    /// status, such as `ERROR_DIRECTORY` (267) for a file.
    pub fn open(nt_path: &OsStr) -> io::Result<Self> {
        Self::open_in(None, nt_path)
    }

    /// Opens the directory `name`, an entry of this one, for listing; as
    /// [`Directory::open`], relative to this directory's handle.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `name` isn't a single entry name
    /// (empty, `.`, `..`, or with a separator or a NUL); otherwise those of
    /// [`Directory::open`].
    pub fn open_directory(&self, name: &OsStr) -> io::Result<Self> {
        check_entry_name(name)?;
        Self::open_in(Some(&self.handle), name)
    }

    /// The directory `name`, opened in `root` or at an NT path.
    fn open_in(root: Option<&OwnedHandle>, name: &OsStr) -> io::Result<Self> {
        let (handle, status) = open_no_reparse(
            root,
            name,
            FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_DIRECTORY_FILE,
        )?;
        refuse_oplock_break(status)?;
        Ok(Self { handle })
    }

    /// Opens the file `name`, an entry of this directory, for reading, from
    /// `NtCreateFile` with `OBJ_DONT_REPARSE` relative to this directory's
    /// handle: a file that is a reparse point isn't opened. It asks for
    /// `FILE_READ_DATA`, `FILE_READ_ATTRIBUTES` and `SYNCHRONIZE` only, and
    /// shares everything. A file another process holds open without sharing
    /// read access fails at once (`ERROR_SHARING_VIOLATION`).
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] if `name` isn't a single entry name;
    /// [`io::ErrorKind::WouldBlock`] if the open broke another process's
    /// opportunistic lock, so that reading it could wait for that process;
    /// otherwise the Win32 error of the NT status.
    pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
        check_entry_name(name)?;
        let (handle, status) = open_no_reparse(
            Some(&self.handle),
            name,
            FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            FILE_NON_DIRECTORY_FILE,
        )?;
        refuse_oplock_break(status)?;
        Ok(File::from(handle))
    }

    /// The next entries of the directory, `.` and `..` included, or `None`
    /// once every entry was listed; from `GetFileInformationByHandleEx` with
    /// `FileFullDirectoryInfo`. Each call continues where the last one
    /// stopped, at most 64 KiB of entries at a time.
    ///
    /// # Errors
    ///
    /// The Win32 error, other than `ERROR_NO_MORE_FILES`.
    pub fn read_entries(&mut self) -> io::Result<Option<Vec<DirectoryEntry>>> {
        // `u64` items give the buffer the alignment `FILE_FULL_DIR_INFO`
        // needs.
        let mut buffer = vec![0_u64; DIRECTORY_BUFFER.div_ceil(8)];
        let size = u32::try_from(size_of_val(buffer.as_slice()))
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        // SAFETY: the handle is an open directory with `FILE_LIST_DIRECTORY`,
        // opened for synchronous I/O; `buffer` is writable for `size` bytes,
        // aligned for `FILE_FULL_DIR_INFO`, and lives past the call.
        let read = unsafe {
            GetFileInformationByHandleEx(
                self.handle.as_raw_handle(),
                FileFullDirectoryInfo,
                buffer.as_mut_ptr().cast::<c_void>(),
                size,
            )
        };
        if read == FALSE {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == i32::try_from(ERROR_NO_MORE_FILES).ok() {
                return Ok(None);
            }
            return Err(error);
        }
        let bytes: Vec<u8> = buffer.iter().flat_map(|word| word.to_ne_bytes()).collect();
        Ok(Some(parse_full_dir_info(&bytes)))
    }
}

/// The entries of a buffer of `FILE_FULL_DIR_INFO` records, as Windows
/// filled it: each record's `NextEntryOffset` leads to the next, 0 ends the
/// list. Read field by field from the bytes, with every offset checked; a
/// record that doesn't fit ends the list there.
fn parse_full_dir_info(bytes: &[u8]) -> Vec<DirectoryEntry> {
    let mut entries = Vec::new();
    let mut at = 0_usize;
    while let Some(record) = bytes.get(at..) {
        let field = |offset: usize| -> Option<u32> {
            let raw = record.get(offset..offset.checked_add(4)?)?;
            Some(u32::from_ne_bytes(raw.try_into().ok()?))
        };
        let (Some(next), Some(attributes), Some(name_len)) = (
            field(offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset)),
            field(offset_of!(FILE_FULL_DIR_INFO, FileAttributes)),
            field(offset_of!(FILE_FULL_DIR_INFO, FileNameLength)),
        ) else {
            break;
        };
        let len_at = offset_of!(FILE_FULL_DIR_INFO, EndOfFile);
        let len = record
            .get(len_at..len_at.saturating_add(8))
            .and_then(|raw| raw.try_into().ok())
            .map_or(0, i64::from_ne_bytes);
        let name_at = offset_of!(FILE_FULL_DIR_INFO, FileName);
        let name = usize::try_from(name_len)
            .ok()
            .and_then(|name_len| record.get(name_at..name_at.checked_add(name_len)?));
        let Some(name) = name else { break };
        let (pairs, _) = name.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_ne_bytes(*pair)).collect();
        entries.push(DirectoryEntry {
            name: OsString::from_wide(&units),
            attributes,
            len: u64::try_from(len).unwrap_or(0),
        });
        if next == 0 {
            break;
        }
        let Some(following) = usize::try_from(next)
            .ok()
            .and_then(|next| at.checked_add(next))
        else {
            break;
        };
        at = following;
    }
    entries
}

/// Fails unless `name` is the name of one directory entry: not empty, not
/// `.` or `..`, and without a separator or a NUL, so that an open relative
/// to a directory can't leave it.
fn check_entry_name(name: &OsStr) -> io::Result<()> {
    let wide: Vec<u16> = name.encode_wide().collect();
    let dot = u16::from(b'.');
    let invalid = wide.is_empty()
        || wide == [dot]
        || wide == [dot, dot]
        || wide
            .iter()
            .any(|&unit| unit == 0 || unit == u16::from(b'\\') || unit == u16::from(b'/'));
    if invalid {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not the name of one directory entry",
        ));
    }
    Ok(())
}

/// Fails with [`io::ErrorKind::WouldBlock`] if `status`, the status of an
/// open, says it broke another process's opportunistic lock: using the
/// handle could then wait for that process.
fn refuse_oplock_break(status: NTSTATUS) -> io::Result<()> {
    if status == STATUS_OPLOCK_BREAK_IN_PROGRESS {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "the open broke another process's opportunistic lock",
        ));
    }
    Ok(())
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

/// What a handle from [`open_itself`] may do with its file or directory.
///
/// All but [`ItselfAccess::OnlySecurity`] include `FILE_READ_DATA`
/// (`FILE_LIST_DIRECTORY` on a directory), though nothing is read through the
/// handle: Windows only applies a
/// handle's share mode to others while it holds a right to the data, so
/// without it the handle wouldn't keep anyone from deleting or renaming its
/// file (measured on Windows 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItselfAccess {
    /// Read its owner and DACL (`READ_CONTROL`) and its attributes and link
    /// count (`FILE_READ_ATTRIBUTES`).
    ReadSecurity,
    /// The same, and replace its DACL (`WRITE_DAC`).
    ChangeDacl,
    /// Read what [`ItselfAccess::ReadSecurity`] does, of a file whose DACL
    /// denies reading its data. The handle keeps no one from deleting or
    /// renaming it.
    OnlySecurity,
}

/// Opens the existing file or directory at `path` itself, from `CreateFileW`
/// (through the standard library's `OpenOptions`):
///
/// - if it is a reparse point, such as a symbolic link or a junction, the
///   link itself is opened, never what it leads to
///   (`FILE_FLAG_OPEN_REPARSE_POINT`); reparse points in the folders above
///   it are still followed, as in any path;
/// - a directory opens like a file (`FILE_FLAG_BACKUP_SEMANTICS`);
/// - it shares reading and writing, but not deleting: while the handle is
///   open, no one can delete or rename the file or directory, so its path
///   keeps leading to it, and others, such as SQLite, can still open it to
///   read and write;
/// - nothing is read or written through it, so it takes no part in
///   anyone's byte-range locks, such as SQLite's.
///
/// # Errors
///
/// The Win32 error, such as `ERROR_FILE_NOT_FOUND`, `ERROR_ACCESS_DENIED`
/// if its DACL doesn't grant these rights, or `ERROR_SHARING_VIOLATION` if
/// someone has it open without sharing reading and writing, or with the
/// right to delete it.
pub fn open_itself(path: &Path, access: ItselfAccess) -> io::Result<File> {
    let rights = match access {
        ItselfAccess::ReadSecurity => FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES,
        ItselfAccess::ChangeDacl => {
            FILE_READ_DATA | READ_CONTROL | FILE_READ_ATTRIBUTES | WRITE_DAC
        }
        ItselfAccess::OnlySecurity => READ_CONTROL | FILE_READ_ATTRIBUTES,
    };
    OpenOptions::new()
        .access_mode(rights)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// What [`file_information`] reads of a file or directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileInformation {
    /// Its attributes (`FILE_ATTRIBUTE_*`).
    pub attributes: u32,
    /// How many names (hard links) it has: 1 for a file no one linked.
    pub links: u32,
}

impl FileInformation {
    /// Whether it is a directory (`FILE_ATTRIBUTE_DIRECTORY`), a junction
    /// included.
    #[must_use]
    pub fn is_directory(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// Whether it is a reparse point (`FILE_ATTRIBUTE_REPARSE_POINT`), such
    /// as a symbolic link or a junction.
    #[must_use]
    pub fn is_reparse_point(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
}

/// The attributes and link count of the file or directory `file` holds
/// open, from `GetFileInformationByHandle`. The handle needs
/// `FILE_READ_ATTRIBUTES`, which [`open_itself`] gives it.
///
/// # Errors
///
/// The Win32 error, such as `ERROR_ACCESS_DENIED`.
pub fn file_information(file: &File) -> io::Result<FileInformation> {
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is an open handle borrowed for the call, and
    // `information` is a valid place for the structure Windows writes.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut information) };
    if read == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(FileInformation {
        attributes: information.dwFileAttributes,
        links: information.nNumberOfLinks,
    })
}

/// Creates the directory `path`, protected by `descriptor`, from
/// `CreateDirectoryW`. Its parent must exist. Its owner is the creator's
/// default owner unless `descriptor` names one; its DACL is the
/// descriptor's, and a protected DACL (`P` in SDDL) inherits nothing from
/// the parent.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `path` has a NUL; otherwise the Win32
/// error, such as `ERROR_ALREADY_EXISTS` or `ERROR_PATH_NOT_FOUND`.
pub fn create_directory(path: &Path, descriptor: &SecurityDescriptor) -> io::Result<()> {
    let wide = to_wide(path.as_os_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a path can't contain NUL"))?;
    let attributes = descriptor.attributes()?;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path and `attributes` points
    // to the descriptor, which `descriptor` keeps alive; both live past the
    // call, which only reads them.
    let created = unsafe { CreateDirectoryW(wide.as_ptr(), &raw const attributes) };
    if created == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Renames the file or directory `from` to `to`, on the same volume, from
/// `MoveFileExW` with no flags: unlike `std::fs::rename`, it never replaces
/// what is already at `to`, not even an empty directory. A reparse point,
/// such as a junction, is renamed itself, never what it leads to.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if a path has a NUL; otherwise the Win32
/// error, such as `ERROR_ALREADY_EXISTS`, `ERROR_ACCESS_DENIED`, or
/// `ERROR_SHARING_VIOLATION` if someone has it open without sharing deleting.
pub fn rename_without_replacing(from: &Path, to: &Path) -> io::Result<()> {
    let nul = || io::Error::new(io::ErrorKind::InvalidInput, "a path can't contain NUL");
    let from = to_wide(from.as_os_str()).ok_or_else(nul)?;
    let to = to_wide(to.as_os_str()).ok_or_else(nul)?;
    // SAFETY: both are NUL-terminated UTF-16 paths that live past the call,
    // which only reads them.
    let renamed = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if renamed == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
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

    /// A fresh folder for a test, next to the test binary.
    fn scratch(name: &str) -> PathBuf {
        let exe = std::env::current_exe().expect("the test binary's path");
        let root = exe
            .parent()
            .expect("a folder")
            .join(format!("keitora-sys-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        root
    }

    /// `path`, a drive path, as an NT path under `\??\`.
    fn dos_nt_path(path: &Path) -> OsString {
        let mut nt = OsString::from(r"\??\");
        nt.push(path.as_os_str());
        nt
    }

    /// Makes `link` a junction to `target`.
    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .expect("cmd runs");
        assert!(made.status.success(), "{made:?}");
    }

    /// Every entry of `dir`, without `.` and `..`, sorted by name.
    fn all_entries(dir: &mut Directory) -> Vec<DirectoryEntry> {
        let mut entries = Vec::new();
        while let Some(batch) = dir.read_entries().expect("lists") {
            entries.extend(batch.into_iter().filter(|entry| !entry.is_dot()));
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    #[test]
    fn a_directory_lists_its_entries_and_opens_them_by_name() {
        use std::io::Read as _;
        let root = scratch("directory-list");
        std::fs::write(root.join("a.lnk"), b"hello").expect("a file");
        std::fs::create_dir(root.join("sub")).expect("a folder");
        std::fs::write(root.join("sub").join("caf\u{e9}.txt"), b"x").expect("a file");
        junction(&root.join("link"), &root.join("sub"));

        let mut dir = Directory::open(&dos_nt_path(&root)).expect("opens the folder");
        let entries = all_entries(&mut dir);
        let names: Vec<&OsStr> = entries.iter().map(|entry| entry.name.as_os_str()).collect();
        assert_eq!(names, ["a.lnk", "link", "sub"]);
        let file = &entries[0];
        assert_eq!(file.len, 5);
        assert!(!file.is_directory() && !file.is_reparse_point());
        assert!(
            entries[1].is_reparse_point(),
            "the junction is a reparse point"
        );
        assert!(entries[2].is_directory() && !entries[2].is_reparse_point());
        assert!(
            dir.read_entries().expect("lists").is_none(),
            "the end stays the end"
        );

        let mut text = String::new();
        dir.open_file(OsStr::new("a.lnk"))
            .expect("opens the file")
            .read_to_string(&mut text)
            .expect("reads");
        assert_eq!(text, "hello");

        let mut sub = dir
            .open_directory(OsStr::new("sub"))
            .expect("opens the subfolder");
        let inside = all_entries(&mut sub);
        assert_eq!(inside.len(), 1);
        assert_eq!(inside[0].name, "caf\u{e9}.txt");

        // The junction is never followed, as a folder or on the way to a file.
        let through = dir
            .open_directory(OsStr::new("link"))
            .expect_err("a junction");
        assert_eq!(through.raw_os_error(), Some(4395), "{through}");
        let as_root = Directory::open(&dos_nt_path(&root.join("link"))).expect_err("a junction");
        assert_eq!(as_root.raw_os_error(), Some(4395), "{as_root}");
        let on_the_way = Directory::open(&dos_nt_path(&root.join("link").join(".")));
        assert!(on_the_way.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_isnt_a_directory_and_a_directory_isnt_a_file() {
        let root = scratch("directory-kinds");
        std::fs::write(root.join("file"), b"x").expect("a file");
        std::fs::create_dir(root.join("folder")).expect("a folder");
        let dir = Directory::open(&dos_nt_path(&root)).expect("opens");
        assert!(dir.open_directory(OsStr::new("file")).is_err());
        assert!(dir.open_file(OsStr::new("folder")).is_err());
        assert!(dir.open_file(OsStr::new("missing")).is_err());
        assert!(Directory::open(&dos_nt_path(&root.join("file"))).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_one_entry_name_opens_relative_to_a_directory() {
        let root = scratch("directory-names");
        std::fs::create_dir(root.join("sub")).expect("a folder");
        std::fs::write(root.join("sub").join("f"), b"x").expect("a file");
        let dir = Directory::open(&dos_nt_path(&root)).expect("opens");
        for name in ["", ".", "..", r"sub\f", "sub/f", "a\0b"] {
            let error = dir.open_file(OsStr::new(name)).expect_err(name);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
            let error = dir.open_directory(OsStr::new(name)).expect_err(name);
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_held_without_sharing_fails_at_once() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let root = scratch("directory-held");
        std::fs::write(root.join("held"), b"x").expect("a file");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.join("held"))
            .expect("holds the file");
        let dir = Directory::open(&dos_nt_path(&root)).expect("opens");
        let error = dir.open_file(OsStr::new("held")).expect_err("held");
        // ERROR_SHARING_VIOLATION
        assert_eq!(error.raw_os_error(), Some(32), "{error}");
        drop(held);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_directory_buffer_ends_the_list() {
        assert!(parse_full_dir_info(&[]).is_empty());
        assert!(parse_full_dir_info(&[0; 10]).is_empty());
        // A record that names more bytes than the buffer has.
        let mut record = vec![0_u8; 80];
        let name_len_at = offset_of!(FILE_FULL_DIR_INFO, FileNameLength);
        record[name_len_at..][..4].copy_from_slice(&1000_u32.to_ne_bytes());
        assert!(parse_full_dir_info(&record).is_empty());
        // A record whose next offset leaves the buffer.
        let mut record = vec![0_u8; 80];
        record[0..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        record[name_len_at..][..4].copy_from_slice(&2_u32.to_ne_bytes());
        let name_at = offset_of!(FILE_FULL_DIR_INFO, FileName);
        record[name_at..][..2].copy_from_slice(&u16::from(b'a').to_ne_bytes());
        let entries = parse_full_dir_info(&record);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "a");
    }

    #[test]
    fn a_missing_file_or_a_nul_is_an_error() {
        let (volume, exe) = volume_and_exe();
        let missing = exe.with_file_name("zq-no-such-file-7731.exe");
        assert!(open_without_reparse(&nt_path(&volume, &missing)).is_err());
        let error = open_without_reparse(OsStr::new("\\Device\\a\0b")).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    #[test]
    fn a_file_held_as_itself_cant_be_deleted_or_renamed_but_opens_for_writing() {
        let root = scratch("itself-file");
        let file = root.join("held.bin");
        std::fs::write(&file, b"x").expect("a file");
        let held = open_itself(&file, ItselfAccess::ReadSecurity).expect("opens");
        let information = file_information(&held).expect("reads");
        assert_eq!(information.links, 1);
        assert!(!information.is_directory() && !information.is_reparse_point());

        let deleted = std::fs::remove_file(&file);
        let renamed = std::fs::rename(&file, root.join("moved.bin"));
        let written = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file)
            .map(drop);
        std::fs::hard_link(&file, root.join("second-name.bin")).expect("a hard link");
        let links = file_information(&held).expect("reads").links;
        drop(held);
        let _ = std::fs::remove_dir_all(&root);

        // ERROR_SHARING_VIOLATION
        assert_eq!(deleted.expect_err("held").raw_os_error(), Some(32));
        assert_eq!(renamed.expect_err("held").raw_os_error(), Some(32));
        written.expect("others still read and write it");
        assert_eq!(links, 2, "the link count is read from the handle");
    }

    #[test]
    fn a_junction_opens_as_itself_and_a_folder_as_a_directory() {
        let root = scratch("itself-junction");
        let target = root.join("target");
        std::fs::create_dir(&target).expect("a folder");
        let link = root.join("link");
        junction(&link, &target);

        let folder = open_itself(&target, ItselfAccess::ReadSecurity)
            .and_then(|held| file_information(&held));
        let itself =
            open_itself(&link, ItselfAccess::ReadSecurity).and_then(|held| file_information(&held));
        let missing = open_itself(&root.join("missing"), ItselfAccess::ReadSecurity);
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&root);

        let folder = folder.expect("a folder opens");
        assert!(folder.is_directory() && !folder.is_reparse_point());
        let itself = itself.expect("a junction opens");
        assert!(
            itself.is_reparse_point() && itself.is_directory(),
            "the junction itself, not its target: {itself:?}"
        );
        assert_eq!(missing.expect_err("missing").raw_os_error(), Some(2));
    }

    #[test]
    fn a_rename_never_replaces_what_is_there_and_moves_a_junction_itself() {
        let dir = scratch("rename");
        let from = dir.join("from");
        let target = dir.join("target");
        std::fs::create_dir(&target).expect("creates");
        junction(&from, &target);
        let taken = dir.join("taken");
        std::fs::create_dir(&taken).expect("creates");
        // An empty directory, which `std::fs::rename` could replace.
        assert!(rename_without_replacing(&from, &taken).is_err());
        assert!(std::fs::symlink_metadata(&from).is_ok(), "still there");

        let to = dir.join("to");
        rename_without_replacing(&from, &to).expect("renames");
        assert!(std::fs::symlink_metadata(&from).is_err(), "gone");
        let moved = std::fs::symlink_metadata(&to).expect("renamed");
        assert!(moved.file_type().is_symlink(), "the junction itself");
        assert!(target.is_dir(), "its target is left alone");

        let error = rename_without_replacing(Path::new("a\0b"), &to).expect_err("a NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        std::fs::remove_dir(&to).expect("removes the junction");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directory_is_created_with_its_descriptor() {
        use std::os::windows::io::AsHandle as _;

        use crate::security::{current_process_sid, handle_file_security};

        let root = scratch("create-directory");
        let sid = current_process_sid().expect("a SID");
        let descriptor =
            SecurityDescriptor::from_sddl(&format!("D:P(A;OICI;FA;;;{sid})")).expect("valid SDDL");
        let dir = root.join("made");
        create_directory(&dir, &descriptor).expect("creates");
        let again = create_directory(&dir, &descriptor);
        let security = open_itself(&dir, ItselfAccess::ReadSecurity)
            .and_then(|held| handle_file_security(held.as_handle()));
        let nul = create_directory(Path::new("a\0b"), &descriptor);
        let _ = std::fs::remove_dir_all(&root);

        // ERROR_ALREADY_EXISTS
        assert_eq!(again.expect_err("exists").raw_os_error(), Some(183));
        let dacl = security.expect("reads").dacl.expect("a DACL");
        // One ACE, not inherited (flags OI | CI only): nothing from the
        // parent.
        assert_eq!(u16::from_le_bytes([dacl[4], dacl[5]]), 1, "{dacl:?}");
        assert_eq!(dacl[9], 0x03, "{dacl:?}");
        assert_eq!(nul.expect_err("NUL").kind(), io::ErrorKind::InvalidInput);
    }
}
