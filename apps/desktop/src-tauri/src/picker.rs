// SPDX-License-Identifier: MIT OR Apache-2.0

//! The app's one local command, `pick_executable`: "Browse for .exe…" in the
//! **Add application** dialog (T-3.8).
//!
//! It opens Windows' own open-file dialog, filtered to `.exe` files, over
//! the window that asked, and returns the full path of the file the user
//! chose, or `null` if they cancelled. Nothing is sent to the service: the
//! interface checks the path and, if the user adds it, sends it inside a
//! blocklist with `upsert_blocklist`, which the service validates as it
//! validates every list.
//!
//! The command takes no argument, so the interface can't choose the folder
//! the dialog opens in, its filter or its title, and it can't read or open
//! any file through it: it only learns the path the user picked. The
//! interface gets no dialog or file system permission of its own
//! (`capabilities/`).
//!
//! The dialog runs on a thread of its own (`rfd`'s asynchronous dialog), so
//! neither Tauri's main thread nor the async runtime waits for the user.

use tauri::{Runtime, Window};

use crate::error::CommandError;

/// The filter of the dialog: its label, which Windows shows as it is, and
/// the one extension it lists. The label is the pattern itself, the same in
/// every language, as Rust has no translations.
const FILTER_LABEL: &str = "*.exe";

/// The extension the dialog lists, without its dot.
const EXTENSION: &str = "exe";

/// Opens the open-file dialog for an `.exe` file and resolves with its full
/// path, or `null` if the user cancelled or the dialog couldn't be shown.
///
/// The dialog is modal to `window`, the window that asked. Windows may still
/// return another kind of file, such as one whose name the user typed; the
/// interface checks what it gets.
///
/// # Errors
///
/// Rejects with `unusable_path` if the chosen path isn't valid Unicode, so
/// it couldn't be sent to the service.
#[tauri::command]
pub(crate) async fn pick_executable<R: Runtime>(
    window: Window<R>,
) -> Result<Option<String>, CommandError> {
    let chosen = rfd::AsyncFileDialog::new()
        .add_filter(FILTER_LABEL, &[EXTENSION])
        .set_parent(&window)
        .pick_file()
        .await;
    match chosen {
        Some(file) => path_text(file.path()).map(Some),
        None => Ok(None),
    }
}

/// The text of a chosen path, unchanged, or `unusable_path` if it isn't
/// valid Unicode (a Windows path may hold unpaired surrogates).
fn path_text(path: &std::path::Path) -> Result<String, CommandError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or(CommandError::UnusablePath)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn a_unicode_path_is_returned_unchanged() {
        let path = Path::new(r"D:\Games\Hollow Knight\hollow_knight.EXE");
        assert_eq!(
            path_text(path),
            Ok(r"D:\Games\Hollow Knight\hollow_knight.EXE".to_owned())
        );
        let accented = Path::new(r"C:\Jeux\Élan\jeu.exe");
        assert_eq!(path_text(accented), Ok(r"C:\Jeux\Élan\jeu.exe".to_owned()));
    }

    #[test]
    fn a_path_that_is_not_unicode_is_refused() {
        // `C:\a` followed by an unpaired high surrogate, then `.exe`.
        let wide: Vec<u16> = r"C:\a"
            .encode_utf16()
            .chain([0xD800])
            .chain(".exe".encode_utf16())
            .collect();
        let path = PathBuf::from(OsString::from_wide(&wide));
        assert_eq!(path_text(&path), Err(CommandError::UnusablePath));
    }
}
