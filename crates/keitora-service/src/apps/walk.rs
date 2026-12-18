// SPDX-License-Identifier: MIT OR Apache-2.0

//! Reading the shortcuts of one Start Menu folder tree, within bounds and
//! without following any reparse point.
//!
//! The tree is walked with handles: the root is opened by its NT path, and
//! every folder and file in it relative to the handle of the folder that
//! lists it, all through `keitora_sys::file_system::Directory`, which
//! refuses every file-system reparse point (`OBJ_DONT_REPARSE`). So a
//! junction, a symbolic link or a mount point is never followed, not even
//! one swapped in for a folder while the walk runs, and the walk never
//! leaves the local volume the root is on. A root that is a reparse point,
//! or that is reached through one, gives nothing: a user can't point their
//! own `Start Menu` at another user's. Entries that are reparse points are
//! skipped without being opened.
//!
//! What it reads is bounded by [`ScanLimits`]: the entries looked at in the
//! whole tree, the depth, the size of each shortcut and the bytes read in
//! all. A file that can't be opened at once (held by another process, or
//! under an opportunistic lock another process holds) or can't be parsed is
//! skipped; nothing waits for another process.
//!
//! Nothing here logs a folder, a file name or a target.

use std::ffi::{OsStr, OsString};
use std::io::Read as _;
use std::path::Path;

use keitora_sys::file_system::{Directory, drive_type};

use super::shortcut::{Link, parse_link};
use super::{ScanLimits, Shortcut};

/// The extension of a shortcut file, compared ignoring letter case.
const SHORTCUT_EXTENSION: &str = ".lnk";

/// The shortcuts in the folder tree `root`, within `limits`. Never panics;
/// whatever can't be read is skipped.
///
/// `root` must be a drive path (`C:\…`, also after `\\?\`) on a local
/// drive; anything else, a missing folder or a file gives nothing. Each
/// shortcut is named after its file name without `.lnk`, and its target is
/// the local path it records ([`parse_shortcut`](super::parse_shortcut)). The
/// order is the order of the walk.
#[must_use]
pub fn read_shortcuts(root: &Path, limits: &ScanLimits) -> Vec<Shortcut> {
    read_links(root, limits)
        .into_iter()
        .map(|(name, link)| Shortcut {
            name,
            target: link.target,
        })
        .collect()
}

/// The shortcuts in the folder tree `root`, as [`read_shortcuts`] reads
/// them, each with its name and what it records ([`parse_link`]): its
/// arguments too.
pub(super) fn read_links(root: &Path, limits: &ScanLimits) -> Vec<(String, Link)> {
    let Some(nt_path) = local_nt_path(root) else {
        return Vec::new();
    };
    let Ok(directory) = Directory::open(&nt_path) else {
        return Vec::new();
    };
    let mut walk = Walk {
        limits,
        entries_left: limits.max_entries,
        bytes_left: limits.max_total_bytes,
        found: Vec::new(),
    };
    walk.directory(directory, 0);
    walk.found
}

/// The NT path (`\??\C:\…`) of `root`, a drive path on a local drive
/// (`GetDriveTypeW`), without trailing separators; `None` for anything
/// else.
pub(super) fn local_nt_path(root: &Path) -> Option<OsString> {
    let text = root.to_str()?;
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    if chars.next() != Some(':') || chars.next() != Some('\\') {
        return None;
    }
    if !drive_type(OsStr::new(&format!(r"{letter}:\"))).is_local() {
        return None;
    }
    let trimmed = text.trim_end_matches('\\');
    // A drive's root keeps its separator.
    let path = if trimmed.len() <= 2 { text } else { trimmed };
    let mut nt_path = OsString::from(r"\??\");
    nt_path.push(path);
    Some(nt_path)
}

/// One walk of a folder tree, with what is left of its budget.
#[derive(Debug)]
struct Walk<'a> {
    /// Its bounds.
    limits: &'a ScanLimits,
    /// How many more entries may be looked at.
    entries_left: usize,
    /// How many more bytes of shortcuts may be read.
    bytes_left: u64,
    /// The shortcuts found so far, with their names.
    found: Vec<(String, Link)>,
}

impl Walk<'_> {
    /// Reads the shortcuts of `directory`, at `depth` below the root, then
    /// of its subfolders, one at a time, so that at most one handle per
    /// level is open.
    fn directory(&mut self, mut directory: Directory, depth: usize) {
        let mut folders: Vec<OsString> = Vec::new();
        'listing: while let Ok(Some(entries)) = directory.read_entries() {
            for entry in entries {
                if entry.is_dot() {
                    continue;
                }
                let Some(left) = self.entries_left.checked_sub(1) else {
                    break 'listing;
                };
                self.entries_left = left;
                if entry.is_reparse_point() {
                    continue;
                }
                if entry.is_directory() {
                    if depth < self.limits.max_depth {
                        folders.push(entry.name);
                    }
                } else if entry.len <= self.limits.max_file_len
                    && let Some(name) = shortcut_name(&entry.name)
                {
                    self.read(&directory, &entry.name, name);
                }
            }
        }
        for folder in folders {
            if self.entries_left == 0 {
                break;
            }
            if let Ok(subfolder) = directory.open_directory(&folder) {
                self.directory(subfolder, depth.saturating_add(1));
            }
        }
    }

    /// Reads the shortcut `file_name` of `directory`, named `name`, and
    /// keeps it if it has a target. A file larger than the limit, or than
    /// what is left of the budget, is not kept.
    fn read(&mut self, directory: &Directory, file_name: &OsStr, name: String) {
        let Ok(file) = directory.open_file(file_name) else {
            return;
        };
        let cap = self.limits.max_file_len.min(self.bytes_left);
        let mut bytes = Vec::new();
        let read = file.take(cap.saturating_add(1)).read_to_end(&mut bytes);
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        self.bytes_left = self.bytes_left.saturating_sub(len);
        if read.is_err() || len > cap {
            return;
        }
        if let Some(link) = parse_link(&bytes) {
            self.found.push((name, link));
        }
    }
}

/// The name a shortcut file shows in the Start Menu: its file name without
/// the `.lnk` extension (any letter case); `None` for any other file, or a
/// name that isn't valid Unicode.
fn shortcut_name(file_name: &OsStr) -> Option<String> {
    let text = file_name.to_str()?;
    let stem_len = text.len().checked_sub(SHORTCUT_EXTENSION.len())?;
    let (stem, extension) = text.split_at_checked(stem_len)?;
    extension
        .eq_ignore_ascii_case(SHORTCUT_EXTENSION)
        .then(|| stem.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lnk_files_are_shortcuts() {
        assert_eq!(shortcut_name(OsStr::new("Zq.lnk")).as_deref(), Some("Zq"));
        assert_eq!(shortcut_name(OsStr::new("Zq.LNK")).as_deref(), Some("Zq"));
        assert_eq!(shortcut_name(OsStr::new(".lnk")).as_deref(), Some(""));
        assert_eq!(
            shortcut_name(OsStr::new("caf\u{e9}.lnk")).as_deref(),
            Some("caf\u{e9}")
        );
        for other in ["Zq.url", "Zq.lnk.bak", "lnk", "", "\u{e9}k"] {
            assert_eq!(shortcut_name(OsStr::new(other)), None, "{other}");
        }
    }

    #[test]
    fn only_local_drive_paths_are_walked() {
        let windows = keitora_sys::system_information::system_windows_directory()
            .expect("the Windows directory");
        let windows = Path::new(&windows);
        let nt = local_nt_path(windows).expect("a local drive path");
        let nt = nt.to_str().expect("text");
        assert!(nt.starts_with(r"\??\") && !nt.ends_with('\\'), "{nt}");
        let root = windows.ancestors().last().expect("the drive's root");
        let nt_root = local_nt_path(root).expect("the drive's root");
        assert!(
            nt_root.to_str().expect("text").ends_with(r":\"),
            "{nt_root:?}"
        );
        let mut prefixed = OsString::from(r"\\?\");
        prefixed.push(windows.as_os_str());
        assert_eq!(
            local_nt_path(Path::new(&prefixed)).as_deref(),
            Some(OsStr::new(nt))
        );
        for other in [
            "",
            "Windows",
            r"\Windows",
            "C:Windows",
            r"\\server\share\Programs",
            r"\\?\UNC\server\share",
            r"1:\x",
        ] {
            assert_eq!(local_nt_path(Path::new(other)), None, "{other}");
        }
    }
}
