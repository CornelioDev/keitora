// SPDX-License-Identifier: MIT OR Apache-2.0

//! The folder where the service keeps its files: `%ProgramData%\Keitora` in
//! service mode; in console mode, the one given with `--data-dir`, or else
//! `%LOCALAPPDATA%\Keitora-dev`.
//!
//! Who may write there is decided by its access control list, which the
//! service doesn't set yet. Until T-5.3, `Keitora` and its `logs` folder
//! inherit from `C:\ProgramData` the right of every standard user to create
//! files and folders, even when `SYSTEM` creates them, so any user can plant
//! files there at any time (`docs/threat-model.md`). T-5.3 creates `Keitora`
//! with a protected, non-inherited DACL (`SYSTEM` and Administrators full
//! control, Users read only), checks or resets its owner and DACL if it
//! already exists, and refuses `Keitora` or `logs` if either is a reparse
//! point.
//!
//! Console mode doesn't use `%ProgramData%\Keitora` unless `--data-dir`
//! names it (#190): a console run, usually not elevated, would create the
//! folder and its store owned by the user, and an installed service would
//! later distrust those files, so a strict session it restores would block
//! nothing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The environment variable that names `%ProgramData%`.
const PROGRAM_DATA: &str = "ProgramData";

/// The name of the service's folder inside `%ProgramData%`.
const FOLDER_NAME: &str = "Keitora";

/// The environment variable that names the user's `%LOCALAPPDATA%`.
const LOCAL_APP_DATA: &str = "LOCALAPPDATA";

/// The name of console mode's folder inside `%LOCALAPPDATA%`.
const CONSOLE_FOLDER_NAME: &str = "Keitora-dev";

/// The name of the folder of log files inside the data folder.
const LOGS_FOLDER_NAME: &str = "logs";

/// Why a default data folder can't be found. Each variant holds the name of
/// the environment variable it was read from.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DataDirError {
    /// The environment variable isn't set.
    #[error("the {0} environment variable isn't set")]
    NotSet(&'static str),
    /// The environment variable isn't an absolute path, so the folder would
    /// depend on the working directory.
    #[error("the {0} environment variable isn't an absolute path")]
    NotAbsolute(&'static str),
}

/// `%ProgramData%\Keitora`, the service's data folder, read from the
/// `ProgramData` environment variable.
///
/// A service's environment comes from the system's, which only an
/// administrator can change.
///
/// # Errors
///
/// Returns a [`DataDirError`] if the variable isn't set or isn't an absolute
/// path.
pub fn default_data_dir() -> Result<PathBuf, DataDirError> {
    folder_in(PROGRAM_DATA, std::env::var_os(PROGRAM_DATA), FOLDER_NAME)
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
    folder_in(
        LOCAL_APP_DATA,
        std::env::var_os(LOCAL_APP_DATA),
        CONSOLE_FOLDER_NAME,
    )
}

/// `<value>\<folder>`, given the `value` of the environment variable named
/// `variable`, which must be an absolute path.
fn folder_in(
    variable: &'static str,
    value: Option<OsString>,
    folder: &str,
) -> Result<PathBuf, DataDirError> {
    let parent = PathBuf::from(value.ok_or(DataDirError::NotSet(variable))?);
    if !parent.is_absolute() {
        return Err(DataDirError::NotAbsolute(variable));
    }
    Ok(parent.join(folder))
}

/// The folder of log files inside `data_dir`: `<data_dir>\logs`.
#[must_use]
pub fn logs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(LOGS_FOLDER_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_folder_is_keitora_inside_program_data() {
        assert_eq!(
            folder_in(PROGRAM_DATA, Some(r"C:\ProgramData".into()), FOLDER_NAME),
            Ok(PathBuf::from(r"C:\ProgramData\Keitora"))
        );
    }

    #[test]
    fn the_console_folder_is_keitora_dev_inside_local_app_data() {
        assert_eq!(
            folder_in(
                LOCAL_APP_DATA,
                Some(r"C:\Users\someone\AppData\Local".into()),
                CONSOLE_FOLDER_NAME
            ),
            Ok(PathBuf::from(r"C:\Users\someone\AppData\Local\Keitora-dev"))
        );
    }

    #[test]
    fn a_missing_or_relative_variable_is_an_error_naming_it() {
        for variable in [PROGRAM_DATA, LOCAL_APP_DATA] {
            assert_eq!(
                folder_in(variable, None, FOLDER_NAME),
                Err(DataDirError::NotSet(variable))
            );
            for relative in ["", "ProgramData", r"\ProgramData", r"C:ProgramData"] {
                assert_eq!(
                    folder_in(variable, Some(relative.into()), FOLDER_NAME),
                    Err(DataDirError::NotAbsolute(variable)),
                    "{relative:?}"
                );
            }
        }
        assert_eq!(
            DataDirError::NotSet(LOCAL_APP_DATA).to_string(),
            "the LOCALAPPDATA environment variable isn't set"
        );
    }

    #[test]
    fn logs_go_in_a_logs_folder() {
        assert_eq!(
            logs_dir(Path::new(r"C:\ProgramData\Keitora")),
            PathBuf::from(r"C:\ProgramData\Keitora\logs")
        );
    }
}
