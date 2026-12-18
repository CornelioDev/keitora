// SPDX-License-Identifier: MIT OR Apache-2.0

//! The program a Squirrel shortcut starts (#210).
//!
//! Apps installed with Squirrel (Discord, GitHub Desktop, older Slack and
//! Teams) live in `<App>\app-<version>\<App>.exe`, next to their updater,
//! `<App>\Update.exe`, and their Start Menu shortcut starts the updater:
//! `Update.exe --processStart <App>.exe`. Blocking `Update.exe` would leave
//! the app itself running, so the picker offers the app instead, from the
//! newest `app-<version>` folder that has it.
//!
//! Both the shortcut and the folder are the user's: the service, as
//! `SYSTEM`, checks the name before it touches the disk, lists one folder
//! within [`FOLDER_ENTRIES`] entries, opens at most [`VERSIONS_TRIED`]
//! folders and one file in each, all through
//! `keitora_sys::file_system::Directory`, which never follows a reparse
//! point. Nothing here logs a folder or a program name.

use std::ffi::OsStr;
use std::path::Path;

use keitora_sys::file_system::Directory;

use super::merge::file_name;
use super::walk::local_nt_path;

/// The file name of Squirrel's updater, compared ignoring letter case.
const UPDATE_EXE: &str = "Update.exe";

/// The argument that makes `Update.exe` start an app, compared exactly, as
/// Squirrel reads it.
const PROCESS_START: &str = "--processStart";

/// The start of the name of a folder that holds one version of an app,
/// compared ignoring letter case.
const APP_FOLDER_PREFIX: &str = "app-";

/// The extension of a program, compared ignoring letter case.
const EXE_EXTENSION: &str = ".exe";

/// The most entries (`.` and `..` aside) listed in the folder of
/// `Update.exe`; the rest are not looked at. A Squirrel folder has about
/// ten: `Update.exe`, one or two `app-*` folders, `packages` and a few
/// files.
pub(super) const FOLDER_ENTRIES: usize = 256;

/// The most `app-<version>` folders opened, newest first, looking for the
/// program. Squirrel keeps the current version and the one before it.
const VERSIONS_TRIED: usize = 4;

/// The most dotted parts a version may have, as `1.2.3.4`.
const VERSION_PARTS: usize = 4;

/// Whether `target`'s file name is `Update.exe`, ignoring letter case.
pub(super) fn is_update_exe(target: &str) -> bool {
    file_name(target).eq_ignore_ascii_case(UPDATE_EXE)
}

/// The program the shortcut to `update_exe` with `arguments` starts, as
/// `<folder of Update.exe>\app-<version>\<name>.exe`; `None` if it isn't a
/// Squirrel shortcut, or anything doesn't fit.
///
/// - `arguments` are `--processStart <name>.exe`, the name optionally in
///   double quotes, after optional spaces or tabs; whatever follows the name
///   after a space or a tab, such as `--process-start-args "…"`, only passes
///   arguments to the app, which stays the same program, and is ignored.
///   The name is one plain file name ending in `.exe`: no separator, no
///   colon, no wildcard, no control character, not `.` or `..`.
/// - `update_exe`'s folder is a drive path on a local drive, below
///   `allowed` (on a component boundary, ignoring letter case), with no
///   empty, `.` or `..` component, so that it can't leave `allowed`.
/// - The folder is the newest `app-<version>` entry of that folder that is
///   a folder, not a reparse point, and has `<name>.exe` as a file that
///   isn't a reparse point. Versions are compared numerically, part by part
///   (`1.0.10` is newer than `1.0.9`); a folder whose version has anything
///   but 1 to 4 dotted numbers, such as a pre-release, isn't considered.
pub(super) fn squirrel_app(update_exe: &str, arguments: &str, allowed: &str) -> Option<String> {
    let (folder, file) = update_exe.rsplit_once('\\')?;
    if !file.eq_ignore_ascii_case(UPDATE_EXE) || !is_plain_folder(folder) {
        return None;
    }
    if !super::is_below(update_exe, allowed) {
        return None;
    }
    let program = started_program(arguments)?;
    let app_folder = newest_app_folder(folder, program)?;
    Some(format!(r"{folder}\{app_folder}\{program}"))
}

/// The program `arguments` start: the `<name>.exe` of
/// `--processStart <name>.exe`, as [`squirrel_app`] says.
fn started_program(arguments: &str) -> Option<&str> {
    let blank = [' ', '\t'];
    let rest = arguments
        .trim_start_matches(blank)
        .strip_prefix(PROCESS_START)?;
    let value = rest.trim_start_matches(blank);
    if value.len() == rest.len() {
        // `--processStartAndWait`, `--processStart=…` or nothing at all.
        return None;
    }
    let name = match value.strip_prefix('"') {
        Some(quoted) => {
            let (name, after) = quoted.split_once('"')?;
            if !after.is_empty() && !after.starts_with(blank) {
                return None;
            }
            name
        }
        // Up to the first blank, or the end.
        None => value.split(blank).next().unwrap_or_default(),
    };
    is_program_name(name).then_some(name)
}

/// Whether `name` is one plain file name ending in `.exe`, with something
/// before the extension.
fn is_program_name(name: &str) -> bool {
    let stem_len = name.len().saturating_sub(EXE_EXTENSION.len());
    is_entry_name(name)
        && stem_len > 0
        && name
            .get(stem_len..)
            .is_some_and(|extension| extension.eq_ignore_ascii_case(EXE_EXTENSION))
}

/// Whether `name` is one entry of a folder: not empty, not `.` or `..`,
/// without a separator, a colon (a drive or a stream), a wildcard, a quote,
/// `<`, `>`, `|` or a control character.
fn is_entry_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
}

/// Whether `folder` is a drive path, `X:` followed by one or more
/// `\<entry>`, each an entry name ([`is_entry_name`]).
fn is_plain_folder(folder: &str) -> bool {
    let mut parts = folder.split('\\');
    let drive = parts.next().unwrap_or_default().as_bytes();
    let is_drive = drive.len() == 2
        && drive.first().is_some_and(u8::is_ascii_alphabetic)
        && drive.get(1) == Some(&b':');
    let mut parts = parts.peekable();
    is_drive && parts.peek().is_some() && parts.all(is_entry_name)
}

/// The name of the newest `app-<version>` folder of `folder` that has the
/// program `program`, looking at no more than [`FOLDER_ENTRIES`] entries
/// and opening no more than [`VERSIONS_TRIED`] folders.
fn newest_app_folder(folder: &str, program: &str) -> Option<String> {
    let nt_path = local_nt_path(Path::new(folder))?;
    let mut directory = Directory::open(&nt_path).ok()?;
    let mut versions: Vec<(Vec<u64>, String)> = Vec::new();
    let mut entries_left = FOLDER_ENTRIES;
    'listing: while let Ok(Some(entries)) = directory.read_entries() {
        for entry in entries {
            if entry.is_dot() {
                continue;
            }
            let Some(left) = entries_left.checked_sub(1) else {
                break 'listing;
            };
            entries_left = left;
            if !entry.is_directory() || entry.is_reparse_point() {
                continue;
            }
            if let Some(name) = entry.name.to_str()
                && let Some(version) = app_folder_version(name)
            {
                versions.push((version, name.to_owned()));
            }
        }
    }
    // Newest first; among equal versions, by name, so the walk's order
    // doesn't matter.
    versions.sort_unstable_by(|a, b| b.cmp(a));
    versions
        .into_iter()
        .take(VERSIONS_TRIED)
        .map(|(_, name)| name)
        .find(|name| {
            directory
                .open_directory(OsStr::new(name))
                .and_then(|app| app.open_file(OsStr::new(program)))
                .is_ok()
        })
}

/// The version of an `app-<version>` folder named `name`, part by part;
/// `None` for any other name.
fn app_folder_version(name: &str) -> Option<Vec<u64>> {
    let prefix = name.get(..APP_FOLDER_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(APP_FOLDER_PREFIX) {
        return None;
    }
    let parts: Vec<&str> = name.get(APP_FOLDER_PREFIX.len()..)?.split('.').collect();
    if parts.len() > VERSION_PARTS {
        return None;
    }
    parts
        .into_iter()
        .map(|part| {
            // `u64::from_str` would also take a leading `+`.
            if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_follows_process_start() {
        for (arguments, program) in [
            ("--processStart Zq.exe", "Zq.exe"),
            ("--processStart \"Zq App.exe\"", "Zq App.exe"),
            ("  --processStart\t zq.EXE  ", "zq.EXE"),
            (
                "--processStart \"Zq.exe\" --process-start-args \"--hidden\"",
                "Zq.exe",
            ),
            ("--processStart Zq.exe --process-start-args x", "Zq.exe"),
        ] {
            assert_eq!(started_program(arguments), Some(program), "{arguments}");
        }
    }

    #[test]
    fn anything_else_starts_no_program() {
        for arguments in [
            "",
            "--processStart",
            "--processStart ",
            "--processStartAndWait Zq.exe",
            "--processStart=Zq.exe",
            "--processstart Zq.exe",
            "--update https://example.invalid",
            "Zq.exe --processStart Zq.exe",
            "--processStart \"Zq.exe",
            "--processStart \"Zq.exe\"x",
            "--processStart \"\"",
            r"--processStart ..\Zq.exe",
            r"--processStart C:\Zq.exe",
            "--processStart C:Zq.exe",
            "--processStart Zq.exe:stream.exe",
            "--processStart Zq/x.exe",
            "--processStart Zq",
            "--processStart .exe",
            "--processStart ..",
            "--processStart Zq*.exe",
            "--processStart Zq\u{7}.exe",
        ] {
            assert_eq!(started_program(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn only_plain_drive_folders_are_looked_in() {
        for folder in [r"C:\Users\Zq\AppData\Local\Zq", r"d:\Zq"] {
            assert!(is_plain_folder(folder), "{folder}");
        }
        for folder in [
            "C:",
            r"C:\",
            r"C:\Zq\",
            r"C:\Zq\\Zq",
            r"C:\Zq\..\Other",
            r"C:\Zq\.\Zq",
            r"\\server\share\Zq",
            r"\\?\C:\Zq",
            r"C:\Zq/..\x",
            r"C:\Zq:stream",
            r"1:\Zq",
            "Zq",
            "",
        ] {
            assert!(!is_plain_folder(folder), "{folder}");
        }
    }

    #[test]
    fn versions_are_compared_part_by_part() {
        assert_eq!(app_folder_version("app-1.0.10"), Some(vec![1, 0, 10]));
        assert_eq!(app_folder_version("APP-2"), Some(vec![2]));
        assert_eq!(app_folder_version("app-1.2.3.4"), Some(vec![1, 2, 3, 4]));
        assert!(app_folder_version("app-1.0.10") > app_folder_version("app-1.0.9"));
        assert!(app_folder_version("app-1.10") > app_folder_version("app-1.9.9"));
        for name in [
            "app-",
            "app-1.",
            "app-.1",
            "app-1..2",
            "app-1.2.3.4.5",
            "app-1.0.0-beta1",
            "app-+1",
            "app-1.99999999999999999999",
            "app-\u{661}",
            "packages",
            "ap",
            "\u{e9}pp-1",
        ] {
            assert_eq!(app_folder_version(name), None, "{name}");
        }
    }

    #[test]
    fn update_exe_is_found_by_file_name() {
        assert!(is_update_exe(r"C:\Zq\Update.exe"));
        assert!(is_update_exe(r"C:\Zq\UPDATE.EXE"));
        assert!(!is_update_exe(r"C:\Zq\Updater.exe"));
        assert!(!is_update_exe(r"C:\Update.exe\Zq.exe"));
    }
}
