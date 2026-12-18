// SPDX-License-Identifier: MIT OR Apache-2.0

//! Building the picker's list from shortcuts and running programs, on text
//! alone, and cutting it into pages.

use std::collections::BTreeMap;

use keitora_core::app::ProtectedProcesses;
use keitora_core::model::{AppIdentifiers, Blocklist, MAX_APP_ID_LEN, MAX_NAME_LEN, Target};
use keitora_ipc::{InstalledApp, PageRequest};

use super::Shortcut;

/// The extension of a program the picker offers, compared ignoring letter
/// case.
const EXE_EXTENSION: &str = ".exe";

/// The picker's list from `shortcuts` and the image paths of `running`
/// processes, leaving out what `protected` says is never blocked. Works on
/// text alone: it touches no file.
///
/// - **What is offered:** programs at a local drive path (`C:\…`) whose
///   file name ends in `.exe`, any letter case. Uninstallers are left out:
///   a shortcut whose name contains `uninstall`, and a program whose file
///   name contains `uninstall` or starts with `unins` (Inno Setup's
///   `unins000.exe`), ignoring letter case. So is every program `protected`
///   protects, which a target could never block.
/// - **One entry per program**, by its full path ignoring letter case. A
///   program both installed and running is listed once, as running, under
///   its shortcut's name; among several shortcuts to it, the first by name
///   ignoring letter case, then by name, then by path. A running program
///   without a shortcut is named after its file name without `.exe`: its
///   version resource is never read.
/// - **Every entry makes a valid app target** (`keitora_core`'s
///   [`Blocklist::validate`]): `windows_exe` is the file name of `path`, a
///   name longer than `MAX_NAME_LEN` bytes is cut on a character boundary, a
///   name that can't be used (empty, or with a control character) is
///   replaced by the file name's, and a program whose path is longer than
///   `MAX_APP_ID_LEN` bytes, or that can't make a valid target at all, is
///   left out.
/// - **Order:** running programs first, then by name ignoring letter case,
///   then by path ignoring letter case; whatever the order of the sources.
#[must_use]
pub fn merge(
    shortcuts: &[Shortcut],
    running: &[String],
    protected: &ProtectedProcesses,
) -> Vec<InstalledApp> {
    let mut programs: BTreeMap<String, Program> = BTreeMap::new();
    for shortcut in shortcuts {
        if is_uninstaller_name(&shortcut.name) || !is_offered(&shortcut.target, protected) {
            continue;
        }
        let name = display_name(&shortcut.name).unwrap_or_else(|| file_stem(&shortcut.target));
        programs
            .entry(shortcut.target.to_lowercase())
            .or_default()
            .shortcuts
            .push((name, shortcut.target.clone()));
    }
    for path in running {
        if !is_offered(path, protected) {
            continue;
        }
        let program = programs.entry(path.to_lowercase()).or_default();
        program.running = true;
        program.paths.push(path.clone());
    }
    let mut apps: Vec<InstalledApp> = programs.into_values().filter_map(Program::entry).collect();
    apps.sort_by_cached_key(|app| {
        let path = app.path.clone().unwrap_or_default();
        (
            !app.running,
            app.name.to_lowercase(),
            path.to_lowercase(),
            app.name.clone(),
            path,
        )
    });
    apps
}

/// What the sources say about one program.
#[derive(Debug, Default)]
struct Program {
    /// Its shortcuts: the name to show and the path each records.
    shortcuts: Vec<(String, String)>,
    /// The image paths its running processes report.
    paths: Vec<String>,
    /// Whether a process runs it.
    running: bool,
}

impl Program {
    /// The program's entry, or `None` if it can't make a valid app target.
    fn entry(self) -> Option<InstalledApp> {
        let (name, path) = match self
            .shortcuts
            .into_iter()
            .min_by_key(|(name, path)| (name.to_lowercase(), name.clone(), path.clone()))
        {
            Some(chosen) => chosen,
            None => {
                let path = self.paths.into_iter().min()?;
                (file_stem(&path), path)
            }
        };
        let app = InstalledApp {
            name,
            windows_exe: Some(file_name(&path).to_owned()),
            path: Some(path),
            running: self.running,
        };
        makes_a_valid_target(&app).then_some(app)
    }
}

/// Whether `path` is a program the picker may offer: a local drive path to
/// an `.exe` that isn't an uninstaller, nor protected, nor too long to be a
/// target's path.
fn is_offered(path: &str, protected: &ProtectedProcesses) -> bool {
    let bytes = path.as_bytes();
    let drive_path = bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && bytes.get(2) == Some(&b'\\');
    let file = file_name(path);
    let exe = file.len() > EXE_EXTENSION.len()
        && file
            .get(file.len().saturating_sub(EXE_EXTENSION.len())..)
            .is_some_and(|extension| extension.eq_ignore_ascii_case(EXE_EXTENSION));
    drive_path
        && exe
        && path.len() <= MAX_APP_ID_LEN
        && !is_uninstaller_file(file)
        && !protected.is_protected(path)
}

/// Whether a shortcut named `name` removes a program.
fn is_uninstaller_name(name: &str) -> bool {
    name.to_lowercase().contains("uninstall")
}

/// Whether the program file `file_name` removes a program: its name
/// contains `uninstall` or starts with `unins`, ignoring letter case.
fn is_uninstaller_file(file_name: &str) -> bool {
    let lower = file_name.to_lowercase();
    lower.contains("uninstall") || lower.starts_with("unins")
}

/// The text after the last `\` of `path`.
pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// The name of a program without a usable shortcut name: its file name
/// without `.exe`, or the whole file name if nothing is left.
fn file_stem(path: &str) -> String {
    let file = file_name(path);
    let stem = file
        .len()
        .checked_sub(EXE_EXTENSION.len())
        .and_then(|len| file.get(..len))
        .filter(|stem| !stem.is_empty())
        .unwrap_or(file);
    display_name(stem).unwrap_or_else(|| stem.to_owned())
}

/// `name` as an app target's name: cut to `MAX_NAME_LEN` bytes on a
/// character boundary; `None` if it is empty or isn't valid as a name.
fn display_name(name: &str) -> Option<String> {
    let mut end = name.len().min(MAX_NAME_LEN);
    while !name.is_char_boundary(end) {
        end = end.checked_sub(1)?;
    }
    let cut = name.get(..end)?;
    let target = Target::App {
        name: cut.to_owned(),
        ids: AppIdentifiers {
            windows_exe: Some("x.exe".to_owned()),
            ..AppIdentifiers::default()
        },
    };
    is_valid(target).then(|| cut.to_owned())
}

/// Whether `app` makes a target that passes [`Blocklist::validate`].
fn makes_a_valid_target(app: &InstalledApp) -> bool {
    is_valid(Target::App {
        name: app.name.clone(),
        ids: AppIdentifiers {
            windows_exe: app.windows_exe.clone(),
            windows_path: app.path.clone(),
            ..AppIdentifiers::default()
        },
    })
}

/// Whether `target`, alone in a blocklist, passes [`Blocklist::validate`].
fn is_valid(target: Target) -> bool {
    Blocklist {
        id: "picked".to_owned(),
        name: "Picked".to_owned(),
        color: "#000000".to_owned(),
        targets: vec![target],
        exceptions: Vec::new(),
        block_during_breaks: false,
    }
    .validate()
    .is_ok()
}

/// One page of `apps`, and where the next page starts (`None` after the
/// last), with `next_offset` as every other list of the service. An offset
/// past the end gives an empty last page.
#[must_use]
pub fn page_of(apps: &[InstalledApp], page: PageRequest) -> (Vec<InstalledApp>, Option<u32>) {
    let offset = usize::try_from(page.offset()).unwrap_or(usize::MAX);
    let limit = usize::try_from(page.limit()).unwrap_or(usize::MAX);
    let rest = apps.get(offset..).unwrap_or_default();
    let items: Vec<InstalledApp> = rest.iter().take(limit).cloned().collect();
    let next_offset = if rest.len() > items.len() {
        u32::try_from(items.len())
            .ok()
            .and_then(|count| page.offset().checked_add(count))
    } else {
        None
    };
    (items, next_offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing_protected() -> ProtectedProcesses {
        ProtectedProcesses::new("", &[])
    }

    #[test]
    fn a_name_with_a_control_character_falls_back_to_the_file_name() {
        let apps = merge(
            &[Shortcut {
                name: "Zq\u{202E}exe.txt".to_owned(),
                target: r"C:\Zq\zq-tool.exe".to_owned(),
            }],
            &[],
            &nothing_protected(),
        );
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "zq-tool");
    }

    #[test]
    fn a_long_name_is_cut_on_a_character_boundary() {
        let name = format!("a{}", "\u{e9}".repeat(200));
        let cut = display_name(&name).expect("a valid name");
        assert!(cut.len() <= MAX_NAME_LEN);
        assert!(name.starts_with(&cut));
        assert_eq!(display_name(""), None);
        assert_eq!(display_name("\n"), None);
    }

    #[test]
    fn a_file_named_only_exe_keeps_its_whole_name() {
        assert_eq!(file_stem(r"C:\Zq\.exe"), ".exe");
        assert_eq!(file_stem(r"C:\Zq\zq.EXE"), "zq");
        assert!(!is_offered(r"C:\Zq\.exe", &nothing_protected()));
    }

    #[test]
    fn a_file_name_that_isnt_a_valid_target_is_left_out() {
        // `|` is not allowed in a Windows file name.
        let apps = merge(&[], &[r"C:\Zq\a|b.exe".to_owned()], &nothing_protected());
        assert_eq!(apps, Vec::new());
    }

    #[test]
    fn the_next_offset_is_none_when_it_wouldnt_fit() {
        let apps = vec![
            InstalledApp {
                name: "a".to_owned(),
                windows_exe: None,
                path: None,
                running: false,
            };
            3
        ];
        let page = PageRequest::new(u32::MAX - 1, 1).expect("a valid page");
        assert_eq!(page_of(&apps, page), (Vec::new(), None));
    }
}
