// SPDX-License-Identifier: MIT OR Apache-2.0

//! The folder where the service keeps its files: `Keitora` in Windows'
//! ProgramData folder (`%ProgramData%\Keitora`) in service mode; in console mode, the one given with `--data-dir`, or else
//! `%LOCALAPPDATA%\Keitora-dev`.
//!
//! # Who may use the data folder (T-5.3, ADR-0032)
//!
//! `C:\ProgramData` lets every standard user create files and folders in
//! the folders below it, so a `Keitora` folder that inherited from it would
//! let any user plant a database, a journal or a junction there at any time
//! (`docs/threat-model.md`). So service mode calls [`secure_data_dir`] at
//! every start, before it sets up logging and before it opens the store:
//!
//! - a missing folder is created with [`DATA_DIR_DACL`]: protected, so it
//!   inherits nothing from `C:\ProgramData`, with full control for `SYSTEM`
//!   and Administrators, inherited by its files and subfolders, and no access
//!   at all for anyone else, not even to read; its owner is whoever creates
//!   it, `SYSTEM` for the service;
//! - an existing folder that is a plain directory owned by `SYSTEM` or
//!   Administrators, with a `logs` folder that is one too or is missing, is
//!   reset to that DACL, and so are the files and folders it holds and those
//!   `logs` holds, which keep only what they inherit from it;
//! - anything else is refused and left exactly as it is
//!   ([`DataDirRefused`]): a `Keitora` or `logs` that is a reparse point,
//!   such as a junction, which could lead anywhere; a file in the folder's
//!   place; or a folder another account owns, which could change its DACL
//!   back at any time. The service doesn't take over a folder a user owns
//!   (#190), such as one a console run created: an administrator decides.
//!   The service then says why in Windows' event log (#285), logs to stderr
//!   only and runs without its engine. The installer moves such a folder aside
//!   first ([`crate::setup`], T-6.1).
//!
//! The files the folder hands down pass the store's file check
//! ([`crate::store::check_security`], #177): no account but `SYSTEM` and
//! Administrators gets any access, so no other account needs to be trusted.
//!
//! Console mode never calls [`secure_data_dir`]: its folder is its user's,
//! and nothing it does changes an ACL. It doesn't use
//! `%ProgramData%\Keitora` unless `--data-dir` names it (#190): a console
//! run, usually not elevated, would create the folder and its store owned
//! by the user, and an installed service would then refuse them.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::io::AsHandle as _;
use std::path::{Path, PathBuf};

use keitora_sys::file_system::{ItselfAccess, create_directory, file_information, open_itself};
use keitora_sys::known_folder::program_data;
use keitora_sys::security::{SecurityDescriptor, handle_file_security, set_dacl};
use keitora_sys::system_information::system_windows_directory;

use crate::store::is_admin_account;

/// The name of the service's folder inside `%ProgramData%`.
const FOLDER_NAME: &str = "Keitora";

/// The environment variable that names the user's `%LOCALAPPDATA%`.
const LOCAL_APP_DATA: &str = "LOCALAPPDATA";

/// The name of console mode's folder inside `%LOCALAPPDATA%`.
const CONSOLE_FOLDER_NAME: &str = "Keitora-dev";

/// The name of the folder of log files inside the data folder.
const LOGS_FOLDER_NAME: &str = "logs";

/// The data folder's DACL, in SDDL: protected (`P`), so it inherits nothing
/// from `C:\ProgramData`, such as Users' right to create files; full
/// control (`FA`) for `SYSTEM` (`SY`) and Administrators (`BA`), on the
/// folder and inherited by its files (`OI`) and subfolders (`CI`); no access
/// for anyone else. It names no owner: the folder's creator owns it.
pub const DATA_DIR_DACL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// What a file in the data folder, or in its `logs` folder, inherits from
/// [`DATA_DIR_DACL`]: the same accounts and rights, flagged as inherited
/// (`ID`), so that a later change of the folder's DACL replaces them.
const INHERITED_FILE_DACL: &str = "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)";

/// What a folder in the data folder inherits from [`DATA_DIR_DACL`]: the
/// same, still inherited by what it holds.
const INHERITED_FOLDER_DACL: &str = "D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;BA)";

/// What an administrator should do about a folder the service refuses.
const ADVICE: &str = "an administrator should move it away or delete it, then restart the service";

/// Why the service refuses its data folder. Each variant holds the path it
/// is about: the data folder, or its `logs` folder, so the text names the
/// folder an administrator must deal with. It names no account.
#[derive(Debug, thiserror::Error)]
pub enum DataDirRefused {
    /// The data folder, or its `logs` folder, is a reparse point, such as a
    /// junction or a symbolic link, which could lead anywhere.
    #[error(
        "the service won't use {}: it is a reparse point, such as a junction, which could lead \
         anywhere; {ADVICE}",
        path.display()
    )]
    ReparsePoint {
        /// The reparse point.
        path: PathBuf,
    },
    /// A file has the data folder's name, or its `logs` folder's.
    #[error(
        "the service won't use {}: it isn't a folder; {ADVICE}",
        path.display()
    )]
    NotADirectory {
        /// The file.
        path: PathBuf,
    },
    /// The data folder, or its `logs` folder, is owned by another account
    /// than `SYSTEM` or Administrators, which could change who may write it
    /// at any time. The service doesn't take it over (#190).
    #[error(
        "the service won't use {}: it isn't owned by SYSTEM or Administrators, so its owner \
         could change who may write it; {ADVICE}, or make Administrators its owner",
        path.display()
    )]
    Owner {
        /// The folder.
        path: PathBuf,
    },
    /// Something needed to check or secure the folder failed. The service
    /// fails closed: it doesn't use a folder it couldn't secure.
    #[error("couldn't secure {}: {what}", path.display())]
    Io {
        /// What it was working on.
        path: PathBuf,
        /// What failed.
        what: &'static str,
        /// Why.
        #[source]
        source: io::Error,
    },
}

impl DataDirRefused {
    /// What the installer must move out of the way before the service accepts
    /// its data folder ([`crate::setup`]): the data folder, or only its
    /// `logs` folder. `None` if something failed instead, such as opening a
    /// folder that shuts everyone out: Windows wouldn't rename that either.
    pub(crate) fn untrusted_path(&self) -> Option<&Path> {
        match self {
            Self::ReparsePoint { path } | Self::NotADirectory { path } | Self::Owner { path } => {
                Some(path)
            }
            Self::Io { .. } => None,
        }
    }
}

/// Why a default data folder can't be found.
#[derive(Debug, thiserror::Error)]
pub enum DataDirError {
    /// Windows didn't say where its ProgramData folder is.
    #[error("couldn't find Windows' ProgramData folder")]
    ProgramData(#[source] io::Error),
    /// The environment variable `SystemDrive`, which Windows builds the path of
    /// its ProgramData folder with, isn't the drive Windows is on.
    #[error("the SystemDrive environment variable isn't the drive Windows is on")]
    SystemDrive,
    /// The environment variable of this name isn't set.
    #[error("the {0} environment variable isn't set")]
    NotSet(&'static str),
    /// The environment variable of this name isn't an absolute path, so the folder would
    /// depend on the working directory.
    #[error("the {0} environment variable isn't an absolute path")]
    NotAbsolute(&'static str),
}

/// `%ProgramData%\Keitora`, the service's data folder. Windows says where
/// ProgramData is ([`program_data`]), not the environment variable: the MSI's
/// custom actions also ask, and a user may have a say in their environment
/// (#310). Windows itself keeps the folder as `%SystemDrive%\ProgramData`, and
/// expands it with the process's environment, so that variable must be right.
///
/// # Errors
///
/// [`DataDirError::ProgramData`] if Windows doesn't say, and
/// [`DataDirError::SystemDrive`] if `SystemDrive` isn't the drive Windows is
/// on.
pub fn default_data_dir() -> Result<PathBuf, DataDirError> {
    let windows = system_windows_directory().map_err(DataDirError::ProgramData)?;
    if !is_drive_of(std::env::var_os("SystemDrive").as_deref(), &windows) {
        return Err(DataDirError::SystemDrive);
    }
    let parent = program_data().map_err(DataDirError::ProgramData)?;
    Ok(parent.join(FOLDER_NAME))
}

/// Whether `drive`, such as `C:`, is the drive of the folder `windows`, such as
/// `C:\Windows`.
fn is_drive_of(drive: Option<&OsStr>, windows: &OsStr) -> bool {
    let root = Path::new(windows).components().next();
    root.zip(drive)
        .is_some_and(|(root, drive)| root.as_os_str().eq_ignore_ascii_case(drive))
}

/// `%LOCALAPPDATA%\Keitora-dev`, console mode's data folder when no
/// `--data-dir` is given, read from the `LOCALAPPDATA` environment variable.
///
/// It is never `%ProgramData%\Keitora`, which belongs to the installed
/// service (#190). Console mode runs as the interactive user, who can set
/// `LOCALAPPDATA` to anything; that only moves the user's own development
/// files, which `--data-dir` can do anyway.
///
/// # Errors
///
/// Returns a [`DataDirError`] if the variable isn't set or isn't an absolute
/// path. There is no fallback to another folder.
pub fn console_data_dir() -> Result<PathBuf, DataDirError> {
    console_folder_in(std::env::var_os(LOCAL_APP_DATA))
}

/// Console mode's folder, given the `value` of `LOCALAPPDATA`, which must be
/// an absolute path.
fn console_folder_in(value: Option<OsString>) -> Result<PathBuf, DataDirError> {
    let parent = PathBuf::from(value.ok_or(DataDirError::NotSet(LOCAL_APP_DATA))?);
    if !parent.is_absolute() {
        return Err(DataDirError::NotAbsolute(LOCAL_APP_DATA));
    }
    Ok(parent.join(CONSOLE_FOLDER_NAME))
}

/// The folder of log files inside `data_dir`: `<data_dir>\logs`.
#[must_use]
pub fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(LOGS_FOLDER_NAME)
}

/// `ERROR_ALREADY_EXISTS`.
const ALREADY_EXISTS: i32 = 183;

/// Makes `data_dir` the service's data folder, usable by `SYSTEM` and
/// Administrators only (see the [module documentation](self)): creates it
/// with [`DATA_DIR_DACL`] if it is missing, or else checks it and its `logs`
/// folder and resets their DACLs and those of what they hold. Its parent must
/// exist. Service mode calls it at every start, before logging and the
/// store; console mode never does.
///
/// Every check comes before any change, so a refused folder is left as it
/// was. While it works, the folders are held open without sharing deleting
/// ([`open_itself`]), so neither can be renamed or replaced by a junction
/// between being checked and being changed; nothing is followed through a
/// reparse point. A file or folder in them that the service can't open, or
/// a file with more than one name (hard link), whose other names may be
/// anywhere, is left as it is: the service never uses any but the store's
/// files, which the store's own check judges as they are
/// ([`crate::store::StoreFiles`]), and log files.
///
/// # Errors
///
/// [`DataDirRefused::ReparsePoint`] or [`DataDirRefused::NotADirectory`] if
/// the data folder or its `logs` folder isn't a plain directory, decided
/// before who owns it; [`DataDirRefused::Owner`] if either is owned by
/// another account than `SYSTEM` or Administrators; [`DataDirRefused::Io`]
/// if creating, opening, reading or changing either fails.
pub fn secure_data_dir(data_dir: &Path) -> Result<(), DataDirRefused> {
    let folder = match open_itself(data_dir, ItselfAccess::ReadSecurity) {
        Ok(folder) => folder,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            match create_secured(data_dir) {
                // Created with the DACL: no one else can have put anything
                // in it since.
                Ok(()) => return Ok(()),
                // Someone created it meanwhile: judged like any other.
                Err(error) if error.raw_os_error() == Some(ALREADY_EXISTS) => {
                    open_itself(data_dir, ItselfAccess::ReadSecurity)
                        .map_err(|source| io_error(data_dir, "couldn't open it", source))?
                }
                Err(source) => return Err(io_error(data_dir, "couldn't create it", source)),
            }
        }
        Err(source) => return Err(io_error(data_dir, "couldn't open it", source)),
    };
    judge_folder(data_dir, &folder)?;
    let logs = logs_dir(data_dir);
    let _held_logs = hold_logs(&logs)?;

    // Everything is checked: from here on, only changes.
    set_folder_dacl(data_dir, DATA_DIR_DACL)?;
    reset_children(data_dir);
    // From now on only `SYSTEM` and Administrators can add anything to the
    // data folder; a `logs` created between the check and the reset is
    // judged now.
    let held_logs = hold_logs(&logs)?;
    if held_logs.is_some() {
        set_folder_dacl(&logs, INHERITED_FOLDER_DACL)?;
        reset_children(&logs);
    }
    Ok(())
}

/// Creates the folder `path` with [`DATA_DIR_DACL`].
///
/// # Errors
///
/// What `CreateDirectoryW` returned, such as `ERROR_ALREADY_EXISTS`.
pub(crate) fn create_secured(path: &Path) -> io::Result<()> {
    create_directory(path, &SecurityDescriptor::from_sddl(DATA_DIR_DACL)?)
}

/// Opens and judges the `logs` folder at `logs`, if it exists, and returns
/// its handle, which keeps it from being renamed or replaced while held.
///
/// # Errors
///
/// As [`judge_folder`], or [`DataDirRefused::Io`] if it can't be opened.
fn hold_logs(logs: &Path) -> Result<Option<File>, DataDirRefused> {
    match open_itself(logs, ItselfAccess::ReadSecurity) {
        Ok(folder) => {
            judge_folder(logs, &folder)?;
            Ok(Some(folder))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(io_error(logs, "couldn't open it", source)),
    }
}

/// Refuses the folder at `path`, held by `folder`, unless it is a directory,
/// not a reparse point, owned by `SYSTEM` or Administrators: what it is
/// before who owns it, read from the handle.
///
/// # Errors
///
/// The [`DataDirRefused`] that says why, naming `path`.
fn judge_folder(path: &Path, folder: &File) -> Result<(), DataDirRefused> {
    let information = file_information(folder)
        .map_err(|source| io_error(path, "couldn't read its attributes", source))?;
    if information.is_reparse_point() {
        return Err(DataDirRefused::ReparsePoint {
            path: path.to_path_buf(),
        });
    }
    if !information.is_directory() {
        return Err(DataDirRefused::NotADirectory {
            path: path.to_path_buf(),
        });
    }
    let owner = handle_file_security(folder.as_handle())
        .map_err(|source| io_error(path, "couldn't read its owner", source))?
        .owner;
    if !is_admin_account(&owner) {
        return Err(DataDirRefused::Owner {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

/// Sets the DACL of the folder at `path`, already judged and held, to
/// `sddl`.
///
/// # Errors
///
/// [`DataDirRefused::Io`] if it can't be opened for that or set.
fn set_folder_dacl(path: &Path, sddl: &str) -> Result<(), DataDirRefused> {
    let descriptor = SecurityDescriptor::from_sddl(sddl)
        .map_err(|source| io_error(path, "couldn't build its DACL", source))?;
    let folder = open_itself(path, ItselfAccess::ChangeDacl)
        .map_err(|source| io_error(path, "couldn't open it to change its DACL", source))?;
    set_dacl(folder.as_handle(), &descriptor)
        .map_err(|source| io_error(path, "couldn't set its DACL", source))
}

/// Gives each file and folder directly in `folder` only what it inherits
/// from [`DATA_DIR_DACL`], without following reparse points or going into
/// subfolders. What can't be listed, opened or changed, and files with more
/// than one name, are left as they are (see [`secure_data_dir`]).
fn reset_children(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let (Ok(file_dacl), Ok(folder_dacl)) = (
        SecurityDescriptor::from_sddl(INHERITED_FILE_DACL),
        SecurityDescriptor::from_sddl(INHERITED_FOLDER_DACL),
    ) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(child) = open_itself(&entry.path(), ItselfAccess::ChangeDacl) else {
            continue;
        };
        let Ok(information) = file_information(&child) else {
            continue;
        };
        let descriptor = if information.is_directory() {
            &folder_dacl
        } else if information.links == 1 {
            &file_dacl
        } else {
            // Its other names may be anywhere, such as a system file: its
            // DACL isn't the data folder's to change.
            continue;
        };
        let _ = set_dacl(child.as_handle(), descriptor);
    }
}

/// A [`DataDirRefused::Io`] about `path`.
fn io_error(path: &Path, what: &'static str, source: io::Error) -> DataDirRefused {
    DataDirRefused::Io {
        path: path.to_path_buf(),
        what,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_console_folder_is_keitora_dev_inside_local_app_data() {
        assert_eq!(
            console_folder_in(Some(r"C:\Users\someone\AppData\Local".into())).expect("absolute"),
            PathBuf::from(r"C:\Users\someone\AppData\Local\Keitora-dev")
        );
    }

    #[test]
    fn the_system_drive_must_be_the_drive_windows_is_on() {
        let windows = OsStr::new(r"C:\Windows");
        for (drive, right) in [
            (Some("C:"), true),
            (Some("c:"), true),
            (Some("D:"), false),
            (Some(r"C:\Users\someone"), false),
            (Some(""), false),
            (None, false),
        ] {
            assert_eq!(
                is_drive_of(drive.map(OsStr::new), windows),
                right,
                "{drive:?}"
            );
        }
        default_data_dir().expect("this process's is right");
    }

    #[test]
    fn a_missing_or_relative_variable_is_an_error_naming_it() {
        assert_eq!(
            console_folder_in(None).expect_err("not set").to_string(),
            "the LOCALAPPDATA environment variable isn't set"
        );
        for relative in ["", "AppData", r"\AppData", r"C:AppData"] {
            assert_eq!(
                console_folder_in(Some(relative.into()))
                    .expect_err("relative")
                    .to_string(),
                "the LOCALAPPDATA environment variable isn't an absolute path",
                "{relative:?}"
            );
        }
    }

    #[test]
    fn logs_go_in_a_logs_folder() {
        assert_eq!(
            logs_dir(Path::new(r"C:\ProgramData\Keitora")),
            PathBuf::from(r"C:\ProgramData\Keitora\logs")
        );
    }
    #[test]
    fn what_the_data_folder_hands_down_is_its_own_aces_flagged_inherited() {
        let aces = DATA_DIR_DACL.strip_prefix("D:P").expect("protected");
        assert_eq!(
            INHERITED_FOLDER_DACL,
            format!("D:AI{}", aces.replace(";OICI;", ";OICIID;"))
        );
        assert_eq!(
            INHERITED_FILE_DACL,
            format!("D:AI{}", aces.replace(";OICI;", ";ID;"))
        );
        for sddl in [DATA_DIR_DACL, INHERITED_FOLDER_DACL, INHERITED_FILE_DACL] {
            SecurityDescriptor::from_sddl(sddl).expect("Windows parses it");
        }
    }

    #[test]
    fn a_refusal_names_its_folder_and_what_to_do() {
        let path = PathBuf::from(r"C:\ProgramData\Keitora");
        for refused in [
            DataDirRefused::ReparsePoint { path: path.clone() },
            DataDirRefused::NotADirectory { path: path.clone() },
            DataDirRefused::Owner { path: path.clone() },
        ] {
            let text = refused.to_string();
            assert!(text.contains(r"C:\ProgramData\Keitora"), "{text}");
            assert!(text.contains("an administrator should"), "{text}");
        }
        let failed = io_error(&path, "couldn't set its DACL", io::Error::other("denied"));
        assert_eq!(
            crate::error_chain(&failed),
            r"couldn't secure C:\ProgramData\Keitora: couldn't set its DACL: denied"
        );
    }

    /// A fresh folder named after a test, under the system's temporary
    /// folder, deleted when dropped.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(test_name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-data-dir-unit-tests")
                .join(format!("{test_name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_whose_parent_is_missing_is_an_io_failure() {
        let sandbox = Sandbox::new("no-parent");
        let refused = secure_data_dir(&sandbox.0.join("missing").join("Keitora"))
            .expect_err("its parent doesn't exist");
        assert!(matches!(refused, DataDirRefused::Io { .. }), "{refused:?}");
        assert!(!sandbox.0.join("missing").exists(), "no parent is created");
    }

    #[test]
    fn a_folder_this_user_creates_is_created_and_its_owner_kept() {
        let sandbox = Sandbox::new("created");
        let data_dir = sandbox.0.join("Keitora");
        secure_data_dir(&data_dir).expect("creates it");
        // Read by path, with READ_CONTROL only, which its owner always has.
        let owner = keitora_sys::security::file_security(&data_dir)
            .expect("reads")
            .owner;
        // Its creator's default owner: this user, or Administrators when
        // elevated. Not elevated, this user can't even open it again, and
        // a second call refuses it.
        if !is_admin_account(&owner) {
            assert!(secure_data_dir(&data_dir).is_err());
        }
        // The folder lets only SYSTEM and Administrators in: its owner gives
        // itself access back, so that the sandbox can be deleted.
        let sid = keitora_sys::security::current_process_sid().expect("a SID");
        let granted = std::process::Command::new("icacls")
            .arg(&data_dir)
            .args(["/grant", &format!("*{sid}:F")])
            .output()
            .expect("runs icacls");
        assert!(granted.status.success(), "{granted:?}");
    }
}
