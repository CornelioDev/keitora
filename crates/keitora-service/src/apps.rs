// SPDX-License-Identifier: MIT OR Apache-2.0

//! The programs the app picker offers (`ListInstalledApps`, T-2.8):
//! shortcuts of the Start Menu and the programs the requesting user runs.
//! ADR-0020 records the design.
//!
//! # Sources
//!
//! - **Shortcuts** of the common Start Menu
//!   (`%ProgramData%\Microsoft\Windows\Start Menu\Programs`) and of the
//!   requesting client's own (`<profile>\AppData\Roaming\Microsoft\Windows\
//!   Start Menu\Programs`, the profile from `HKLM`'s `ProfileList` for the
//!   client's SID), as [`start_menu_folders`] finds them. The client is
//!   whoever opened the pipe, as Windows identified them, never what a
//!   message says; an unidentified client gets the common Start Menu only.
//! - **Running programs:** the image paths (`QueryFullProcessImageNameW`,
//!   flags 0) of the processes whose token user is the client's SID, in
//!   every Windows session; never `SYSTEM`'s, a service account's or another
//!   user's. An unidentified client gets none.
//!
//! # Shortcuts are untrusted
//!
//! The service runs as `SYSTEM`, and a user controls the files of their own
//! Start Menu, so each folder tree is walked within [`ScanLimits`] and
//! without following any reparse point ([`read_shortcuts`]), and each
//! shortcut is parsed from its bytes alone ([`parse_shortcut`]), never
//! resolved through the shell. No icon and no version resource is read:
//! both would mean parsing user-controlled files with shell APIs as
//! `SYSTEM`. Icons are the desktop app's concern.
//!
//! # The list
//!
//! [`merge`] keeps one entry per program, running ones first, and only
//! programs that make a valid app target, leaving out uninstallers and the
//! programs Keitora never blocks; [`page_of`] cuts it into pages. The list is
//! built afresh for every page, outside the engine's lock.
//!
//! Nothing here logs a program's name or path.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use keitora_core::app::ProtectedProcesses;
use keitora_ipc::InstalledApp;
use keitora_sys::process::{ProcessAccess, ProcessHandle, process_ids};
use keitora_sys::registry::local_machine_string;
use keitora_sys::security::Token;
use keitora_sys::system_information::system_windows_directory;

use crate::monitor::{SERVICE_ACCOUNT_SIDS, keitora_exes};
use crate::pipe::{ClientIdentity, is_sid};

mod merge;
mod shortcut;
mod walk;

pub use self::merge::{merge, page_of};
pub use self::shortcut::parse_shortcut;
pub use self::walk::read_shortcuts;

/// Bounds on reading one Start Menu folder tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    /// The most bytes a shortcut file may have; a larger one is skipped
    /// without being read.
    pub max_file_len: u64,
    /// The most directory entries (files and folders together) looked at
    /// in one folder tree; the rest are left unread.
    pub max_entries: usize,
    /// The deepest folder level read: 0 is the root folder alone, 1 its
    /// subfolders too, and so on.
    pub max_depth: usize,
    /// The most bytes of shortcuts read in one folder tree; once they are
    /// read, no more shortcuts are.
    pub max_total_bytes: u64,
}

impl ScanLimits {
    /// What the service uses. A real shortcut is a few KiB, up to about
    /// 20 KiB with a property store; a Start Menu has hundreds of entries,
    /// rarely thousands; `Programs\Vendor\Product\App.lnk` is at depth 2.
    /// Together they bound one walk to about 10,000 entries and 16 MiB read.
    pub const DEFAULT: Self = Self {
        max_file_len: 64 * 1024,
        max_entries: 10_000,
        max_depth: 8,
        max_total_bytes: 16 * 1024 * 1024,
    };
}

/// A program a Start Menu shortcut starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    /// The shortcut's file name without its `.lnk` extension: what the
    /// Start Menu shows.
    pub name: String,
    /// The full path of the program, as the shortcut records it.
    pub target: String,
}

/// Where `Programs` is inside the common Start Menu, below `%ProgramData%`.
const COMMON_PROGRAMS: [&str; 4] = ["Microsoft", "Windows", "Start Menu", "Programs"];

/// Where `Programs` is inside a user's Start Menu, below their profile.
const USER_PROGRAMS: [&str; 6] = [
    "AppData",
    "Roaming",
    "Microsoft",
    "Windows",
    "Start Menu",
    "Programs",
];

/// The key under `HKEY_LOCAL_MACHINE` that holds each account's profile,
/// by SID. Only administrators can write it.
const PROFILE_LIST: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";

/// Process ids that never name a program: the idle process and `System`.
const SYSTEM_PROCESS_IDS: [u32; 2] = [0, 4];

/// The Start Menu `Programs` folders whose shortcuts `client` may be
/// offered: the common one, plus the client's own when it is identified
/// and has a profile.
///
/// The common folder is below `%ProgramData%`, as the service's data
/// folder is ([`crate::data_dir`]). The client's own is below the profile
/// folder `HKLM`'s `ProfileList` records for its SID (`ProfileImagePath`),
/// at its default place: a folder a user redirected elsewhere, which could
/// be a network share, is never read. A SID without a profile on this
/// machine, or a profile that isn't a drive path, adds nothing.
#[must_use]
pub fn start_menu_folders(client: Option<&ClientIdentity>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData").map(PathBuf::from)
        && is_drive_path(&program_data)
    {
        folders.push(joined(program_data, &COMMON_PROGRAMS));
    }
    if let Some(profile) = client.and_then(|client| profile_folder(&client.sid)) {
        folders.push(joined(profile, &USER_PROGRAMS));
    }
    folders
}

/// The profile folder of the account `sid`, from `HKLM`'s `ProfileList`;
/// `None` if it has none, or if it isn't a drive path.
fn profile_folder(sid: &str) -> Option<PathBuf> {
    if !is_sid(sid) {
        return None;
    }
    let key = format!(r"{PROFILE_LIST}\{sid}");
    let profile = match local_machine_string(&key, "ProfileImagePath") {
        Ok(profile) => PathBuf::from(profile),
        // ERROR_FILE_NOT_FOUND: an account without a profile here.
        Err(error) if error.raw_os_error() == Some(2) => return None,
        Err(error) => {
            tracing::debug!("couldn't read a client's profile folder: {error}");
            return None;
        }
    };
    is_drive_path(&profile).then_some(profile)
}

/// Whether `path` starts with a drive letter, a colon and a backslash.
fn is_drive_path(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && bytes.get(2) == Some(&b'\\')
}

/// `base` with `parts` appended.
fn joined(base: PathBuf, parts: &[&str]) -> PathBuf {
    parts.iter().fold(base, |path, part| path.join(part))
}

/// The image paths of the processes whose token user is `sid`; none for a
/// service account's SID (`SYSTEM`, `LOCAL SERVICE`, `NETWORK SERVICE`). A
/// process whose token or path can't be read is left out, as is a path
/// that isn't valid Unicode.
fn running_programs(sid: &str) -> Vec<String> {
    if SERVICE_ACCOUNT_SIDS.contains(&sid) {
        return Vec::new();
    }
    let ids = match process_ids() {
        Ok(ids) => ids,
        Err(error) => {
            tracing::warn!("couldn't list the running processes for the app picker: {error}");
            return Vec::new();
        }
    };
    ids.into_iter()
        .filter(|id| !SYSTEM_PROCESS_IDS.contains(id))
        .filter_map(|id| image_of(id, sid))
        .collect()
}

/// The image path of the process `id` if its token user is `sid`.
fn image_of(id: u32, sid: &str) -> Option<String> {
    let process = ProcessHandle::open(id, ProcessAccess::Inspect).ok()?;
    let owner = Token::of_process(&process)
        .and_then(|token| token.user_sid())
        .ok()?;
    if owner != sid {
        return None;
    }
    process
        .image_path()
        .ok()
        .and_then(|path| OsString::into_string(path).ok())
}

/// The picker's whole list for `client`, `None` for a client the pipe
/// couldn't identify: the shortcuts of its [`start_menu_folders`] and the
/// programs it runs, merged with [`merge`]. It walks the disk and lists the
/// processes, so it runs outside the engine's lock.
#[must_use]
pub fn installed_apps(
    client: Option<&ClientIdentity>,
    protected: &ProtectedProcesses,
) -> Vec<InstalledApp> {
    let shortcuts: Vec<Shortcut> = start_menu_folders(client)
        .iter()
        .flat_map(|folder| read_shortcuts(folder, &ScanLimits::DEFAULT))
        .collect();
    let running = client.map_or_else(Vec::new, |client| running_programs(&client.sid));
    merge(&shortcuts, &running, protected)
}

/// The programs Keitora never blocks, as the process monitor finds them:
/// `explorer.exe` and the `System32` list in the Windows directory
/// (`GetSystemWindowsDirectoryW`), and Keitora's own executables, next to
/// the service's module.
///
/// # Errors
///
/// The Win32 error if the Windows directory can't be read, or an error if
/// its path isn't valid Unicode.
pub fn protected_programs() -> io::Result<ProtectedProcesses> {
    let windows_dir = system_windows_directory()?
        .into_string()
        .map_err(|_| io::Error::other("the Windows directory isn't valid Unicode"))?;
    let exes = keitora_exes();
    let exes: Vec<&str> = exes.iter().map(String::as_str).collect();
    Ok(ProtectedProcesses::new(&windows_dir, &exes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_accounts_run_nothing_the_picker_offers() {
        for sid in SERVICE_ACCOUNT_SIDS {
            assert_eq!(running_programs(sid), Vec::<String>::new(), "{sid}");
        }
    }

    #[test]
    fn this_process_runs_as_its_own_user() {
        let own = ClientIdentity::of_current_process().expect("the identity");
        let exe = std::env::current_exe().expect("the test binary's path");
        let running = running_programs(&own.sid);
        assert!(
            running
                .iter()
                .any(|path| Some(path.to_lowercase()) == exe.to_str().map(str::to_lowercase)),
            "this test binary is among its user's programs"
        );
    }

    #[test]
    fn a_text_that_isnt_a_sid_has_no_profile() {
        for text in [r"S-1-5-21\..\..\x", "S-1-", "", "anything"] {
            assert_eq!(profile_folder(text), None, "{text}");
        }
    }

    #[test]
    fn only_drive_paths_are_folders() {
        assert!(is_drive_path(Path::new(r"C:\ProgramData")));
        for other in [r"\\server\share", "ProgramData", r"C:ProgramData", ""] {
            assert!(!is_drive_path(Path::new(other)), "{other}");
        }
    }

    #[test]
    fn keitora_and_windows_programs_are_protected() {
        let protected = protected_programs().expect("the protected programs");
        let exe = std::env::current_exe().expect("the test binary's path");
        assert!(protected.is_protected(exe.to_str().expect("text")));
        let windows = system_windows_directory().expect("the Windows directory");
        let explorer = Path::new(&windows).join("explorer.exe");
        assert!(protected.is_protected(explorer.to_str().expect("text")));
    }
}
