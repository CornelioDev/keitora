// SPDX-License-Identifier: MIT OR Apache-2.0

//! Processes: listing their ids and their parents' ids, opening them with a
//! narrow access mask, and reading or ending the process a handle refers to.
//!
//! A [`ProcessHandle`] refers to one process object for as long as it is
//! open, and Windows doesn't reuse a process id while any handle to its
//! process is open. So a caller that keeps one handle open while it inspects
//! a process and then opens another one to end it, by the same id, reaches
//! the process it inspected, never a new one that took its id.

use std::collections::HashMap;
use std::ffi::{OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES, FALSE, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessInformation, GetProcessTimes, OpenProcess,
    PROCESS_ACCESS_RIGHTS, PROCESS_NAME_FORMAT, PROCESS_NAME_NATIVE, PROCESS_NAME_WIN32,
    PROCESS_PROTECTION_LEVEL_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, PROTECTION_LEVEL_NONE, ProcessProtectionLevelInfo,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};

/// How many process ids [`process_ids`] makes room for at first.
const FIRST_ID_CAPACITY: usize = 1024;

/// The most process ids [`process_ids`] makes room for: far more than
/// Windows runs at once.
const MAX_ID_CAPACITY: usize = 1 << 20;

/// How many UTF-16 units [`ProcessHandle::image_path`] makes room for at
/// first: enough for nearly every path.
const FIRST_PATH_CAPACITY: usize = 1024;

/// The longest Win32 path, in UTF-16 units, with its NUL.
const MAX_PATH_CAPACITY: usize = 32_768;

/// The ids of the processes running now, from `K32EnumProcesses`.
///
/// It is a snapshot: a process may exit, and its id be reused, right after
/// it is taken, so an id only names a process once it is opened.
///
/// # Errors
///
/// Returns the Win32 error if Windows can't list the processes, or
/// [`io::ErrorKind::OutOfMemory`] if there are more than a million.
pub fn process_ids() -> io::Result<Vec<u32>> {
    let mut capacity = FIRST_ID_CAPACITY;
    loop {
        let mut ids = vec![0_u32; capacity];
        let bytes = u32::try_from(size_of_val(ids.as_slice()))
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        let mut written = 0_u32;
        // SAFETY: `ids` is a writable buffer of `bytes` bytes, aligned for
        // `u32`, that lives past the call, and `written` is a valid place for
        // the number of bytes Windows writes.
        let listed = unsafe { K32EnumProcesses(ids.as_mut_ptr(), bytes, &raw mut written) };
        if listed == FALSE {
            return Err(io::Error::last_os_error());
        }
        // A full buffer may have been too small: try again with more room.
        if written < bytes {
            let count = usize::try_from(written)
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?
                .checked_div(size_of::<u32>())
                .unwrap_or(0);
            ids.truncate(count);
            return Ok(ids);
        }
        capacity = capacity.saturating_mul(2);
        if capacity > MAX_ID_CAPACITY {
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        }
    }
}

/// The id of each running process's parent, by process id, from a
/// snapshot of the processes (`CreateToolhelp32Snapshot`, then
/// `Process32FirstW` and `Process32NextW`).
///
/// A parent id is the id of the process that created the process, as
/// Windows recorded it then. That process may have exited since, and its
/// id been given to a newer process: a caller that walks up the tree must
/// check that a parent was created before its child
/// ([`ProcessHandle::creation_time`]). And a program can name another of
/// its user's processes as the parent of one it creates, so a parent id is
/// a hint about who started a process, not proof.
///
/// # Errors
///
/// Returns the Win32 error if the snapshot can't be taken or read.
pub fn parent_process_ids() -> io::Result<HashMap<u32, u32>> {
    // SAFETY: `CreateToolhelp32Snapshot` takes plain values and returns a
    // new handle or `INVALID_HANDLE_VALUE`; it reads no memory of ours.
    let raw: HANDLE = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE || raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `raw` is a snapshot handle that the call above just returned
    // and that only this function owns, so the `OwnedHandle` is its sole
    // owner and closes it exactly once.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let size = u32::try_from(size_of::<PROCESSENTRY32W>())
        .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size,
        ..PROCESSENTRY32W::default()
    };
    let mut parents = HashMap::new();
    // SAFETY: `snapshot` is an open process snapshot; `entry` is a live,
    // aligned `PROCESSENTRY32W` whose `dwSize` is its size, as the call
    // requires.
    let mut read = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) };
    while read != FALSE {
        parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
        // SAFETY: as for `Process32FirstW` above; `dwSize` is still the
        // structure's size, as no call changes it.
        read = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) };
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == i32::try_from(ERROR_NO_MORE_FILES).ok() {
        Ok(parents)
    } else {
        Err(error)
    }
}

/// The current process's id, from `GetCurrentProcessId`.
#[must_use]
pub fn current_process_id() -> u32 {
    // SAFETY: `GetCurrentProcessId` takes no argument and can't fail.
    unsafe { GetCurrentProcessId() }
}

/// The rights a [`ProcessHandle`] is opened with: only the two sets its
/// callers need, so that no caller asks for more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAccess {
    /// `PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE`: enough to read the
    /// image path, the token and the protection level, and to tell whether
    /// the process has exited.
    Inspect,
    /// `PROCESS_TERMINATE` only.
    Terminate,
}

impl ProcessAccess {
    /// The access mask.
    const fn mask(self) -> PROCESS_ACCESS_RIGHTS {
        match self {
            Self::Inspect => PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            Self::Terminate => PROCESS_TERMINATE,
        }
    }
}

/// An open handle to a process, closed when dropped.
#[derive(Debug)]
pub struct ProcessHandle {
    /// The handle, never null.
    handle: OwnedHandle,
    /// The rights it was opened with.
    access: ProcessAccess,
}

impl ProcessHandle {
    /// Opens the process whose id is `id` with `access`, from `OpenProcess`.
    /// The handle isn't inherited by child processes.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error: `ERROR_INVALID_PARAMETER` when no process
    /// has that id, `ERROR_ACCESS_DENIED` when the caller may not open it
    /// with `access`, as for a protected process or one of another user.
    pub fn open(id: u32, access: ProcessAccess) -> io::Result<Self> {
        // SAFETY: `OpenProcess` takes plain values and returns a new handle
        // or null; it reads no memory of ours.
        let raw: HANDLE = unsafe { OpenProcess(access.mask(), FALSE, id) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a process handle that `OpenProcess` just returned
        // and that only this function owns, so the `OwnedHandle` is its sole
        // owner and closes it exactly once.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        Ok(Self { handle, access })
    }

    /// The raw handle, for the other wrappers of this crate.
    pub(crate) fn raw(&self) -> HANDLE {
        self.handle.as_raw_handle()
    }

    /// Fails with `ERROR_ACCESS_DENIED`'s kind unless the handle was opened
    /// with `needed`.
    fn require(&self, needed: ProcessAccess) -> io::Result<()> {
        if self.access == needed {
            Ok(())
        } else {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }

    /// The Win32 path of the process's executable, such as
    /// `C:\Program Files\App\app.exe`, from `QueryFullProcessImageNameW`
    /// with flags 0 (`PROCESS_NAME_WIN32`).
    ///
    /// Windows answers from the kernel's record of the image the process was
    /// created from, never from the process's own memory, which the process
    /// can rewrite. The path is the one the process was started with, so it
    /// may hold 8.3 short names (`PROGRA~1`).
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Inspect`]; otherwise the Win32 error.
    pub fn image_path(&self) -> io::Result<OsString> {
        self.image_name(PROCESS_NAME_WIN32)
    }

    /// The NT path of the process's executable, such as
    /// `DeviceHarddiskVolume3Program FilesApppp.exe`, from
    /// `QueryFullProcessImageNameW` with `PROCESS_NAME_NATIVE`: the same
    /// kernel record as [`ProcessHandle::image_path`], with the volume's
    /// device instead of a drive letter, for opening the file without the
    /// object manager's drive-letter links.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Inspect`]; otherwise the Win32 error.
    pub fn native_image_path(&self) -> io::Result<OsString> {
        self.image_name(PROCESS_NAME_NATIVE)
    }

    /// The image name in `format`, from `QueryFullProcessImageNameW`.
    fn image_name(&self, format: PROCESS_NAME_FORMAT) -> io::Result<OsString> {
        self.require(ProcessAccess::Inspect)?;
        let mut capacity = FIRST_PATH_CAPACITY;
        loop {
            let mut buffer = vec![0_u16; capacity];
            let mut size = u32::try_from(buffer.len())
                .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
            // SAFETY: the handle is open with `PROCESS_QUERY_LIMITED_
            // INFORMATION`; `buffer` is writable for `size` UTF-16 units and
            // lives past the call; `size` is a valid in/out place for its
            // length.
            let queried = unsafe {
                QueryFullProcessImageNameW(self.raw(), format, buffer.as_mut_ptr(), &raw mut size)
            };
            if queried != FALSE {
                let length = usize::try_from(size)
                    .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
                let path = buffer
                    .get(..length)
                    .ok_or_else(|| io::Error::other("the image path overran its buffer"))?;
                return Ok(OsString::from_wide(path));
            }
            let error = io::Error::last_os_error();
            let too_small = error.raw_os_error() == i32::try_from(ERROR_INSUFFICIENT_BUFFER).ok();
            if !too_small || capacity >= MAX_PATH_CAPACITY {
                return Err(error);
            }
            capacity = MAX_PATH_CAPACITY;
        }
    }

    /// When the process was created, in 100 ns units since 1601 (a
    /// `FILETIME`), from `GetProcessTimes`. With the process id, it names a
    /// process for good: ids are reused, but not at the same creation time.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Inspect`]; otherwise the Win32 error.
    pub fn creation_time(&self) -> io::Result<u64> {
        self.require(ProcessAccess::Inspect)?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        // SAFETY: the handle is open with `PROCESS_QUERY_LIMITED_INFORMATION`;
        // the four `FILETIME`s are live, aligned places for what it writes.
        let read = unsafe {
            GetProcessTimes(
                self.raw(),
                &raw mut creation,
                &raw mut exit,
                &raw mut kernel,
                &raw mut user,
            )
        };
        if read == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok((u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime))
    }

    /// Whether the process is a protected process (PPL or full protection),
    /// from `GetProcessInformation` with `ProcessProtectionLevelInfo`.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Inspect`]; otherwise the Win32 error. A caller that
    /// must never touch a protected process treats an error as protected.
    pub fn is_protected(&self) -> io::Result<bool> {
        self.require(ProcessAccess::Inspect)?;
        let mut information = PROCESS_PROTECTION_LEVEL_INFORMATION { ProtectionLevel: 0 };
        let size = u32::try_from(size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>())
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        // SAFETY: the handle is open with `PROCESS_QUERY_LIMITED_INFORMATION`;
        // `information` is a live, aligned `PROCESS_PROTECTION_LEVEL_
        // INFORMATION` of `size` bytes, the structure this class fills in.
        let queried = unsafe {
            GetProcessInformation(
                self.raw(),
                ProcessProtectionLevelInfo,
                (&raw mut information).cast::<c_void>(),
                size,
            )
        };
        if queried == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok(information.ProtectionLevel != PROTECTION_LEVEL_NONE)
    }

    /// Whether the process has exited, from `WaitForSingleObject` with a
    /// timeout of 0.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Inspect`]; otherwise the Win32 error.
    pub fn has_exited(&self) -> io::Result<bool> {
        self.require(ProcessAccess::Inspect)?;
        // SAFETY: the handle is an open process handle with `SYNCHRONIZE`;
        // a timeout of 0 returns at once.
        let waited = unsafe { WaitForSingleObject(self.raw(), 0) };
        match waited {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other(
                "WaitForSingleObject returned an unexpected value",
            )),
        }
    }

    /// Ends the process with `exit_code`, from `TerminateProcess`. Windows
    /// ends it asynchronously: it may still be exiting when this returns.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] unless the handle was opened with
    /// [`ProcessAccess::Terminate`]; otherwise the Win32 error, such as
    /// `ERROR_ACCESS_DENIED` for a process that is already exiting.
    pub fn terminate(&self, exit_code: u32) -> io::Result<()> {
        self.require(ProcessAccess::Terminate)?;
        // SAFETY: the handle is an open process handle with
        // `PROCESS_TERMINATE`; the call reads no memory of ours.
        let ended = unsafe { TerminateProcess(self.raw(), exit_code) };
        if ended == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn lists_the_current_process() {
        let ids = process_ids().expect("the processes are listed");
        assert!(ids.contains(&current_process_id()), "{ids:?}");
        assert!(ids.len() > 1);
    }

    #[test]
    fn reads_the_current_processs_image_path() {
        let process =
            ProcessHandle::open(current_process_id(), ProcessAccess::Inspect).expect("opens");
        let path = process.image_path().expect("reads the path");
        let exe = std::env::current_exe().expect("the test binary's path");
        assert_eq!(
            path.to_string_lossy().to_lowercase(),
            exe.to_string_lossy().to_lowercase()
        );
        let native = process.native_image_path().expect("reads the native path");
        let native = native.to_string_lossy().to_lowercase();
        assert!(native.starts_with(r"\device\"), "{native}");
        let tail = exe.to_string_lossy().to_lowercase();
        assert!(
            native.ends_with(tail.get(2..).expect("a drive path")),
            "{native}"
        );
        let created = process.creation_time().expect("reads the creation time");
        assert!(created > 0);
        assert_eq!(process.creation_time().expect("reads it again"), created);
        assert!(!process.is_protected().expect("reads the protection"));
        assert!(!process.has_exited().expect("waits"));
    }

    #[test]
    fn each_handle_does_only_what_it_was_opened_for() {
        let inspect =
            ProcessHandle::open(current_process_id(), ProcessAccess::Inspect).expect("opens");
        let error = inspect.terminate(1).expect_err("can't terminate");
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        let terminate =
            ProcessHandle::open(current_process_id(), ProcessAccess::Terminate).expect("opens");
        for error in [
            terminate.image_path().map(drop),
            terminate.is_protected().map(drop),
            terminate.has_exited().map(drop),
        ] {
            assert_eq!(
                error.expect_err("can't inspect").kind(),
                io::ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn knows_the_parent_of_a_child_and_of_itself() {
        let mut child = Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd".into()))
            .args(["/d", "/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("starts cmd");
        let parents = parent_process_ids().expect("takes a snapshot");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(parents.get(&child.id()), Some(&current_process_id()));
        assert!(parents.contains_key(&current_process_id()));
    }

    #[test]
    fn a_missing_process_doesnt_open() {
        // Process ids are multiples of 4, so this one never names a process.
        assert!(ProcessHandle::open(3, ProcessAccess::Inspect).is_err());
    }

    #[test]
    fn terminates_a_child_and_sees_it_exit() {
        let mut child = Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd".into()))
            .args(["/d", "/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("starts cmd");
        let inspect = ProcessHandle::open(child.id(), ProcessAccess::Inspect).expect("opens");
        assert!(!inspect.has_exited().expect("waits"));
        let terminate = ProcessHandle::open(child.id(), ProcessAccess::Terminate).expect("opens");
        terminate.terminate(7).expect("terminates");
        let start = Instant::now();
        while !inspect.has_exited().expect("waits") {
            assert!(start.elapsed() < Duration::from_secs(10), "still running");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(child.wait().expect("waits").code(), Some(7));
    }
}
