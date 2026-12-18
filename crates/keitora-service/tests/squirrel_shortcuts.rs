// SPDX-License-Identifier: MIT OR Apache-2.0

//! The app a Squirrel shortcut starts (#210): `read_program_shortcuts`
//! offers `<folder of Update.exe>\app-<version>\<name>.exe` for a shortcut
//! to `Update.exe --processStart <name>.exe`, and never `Update.exe`.
//!
//! Each test builds a Squirrel install in a sandbox under Cargo's
//! `CARGO_TARGET_TMPDIR`: `Local\Zq\Update.exe`, `Local\Zq\app-<version>\`
//! folders, and a Start Menu folder with a shortcut to `Update.exe`, built
//! byte by byte (MS-SHLLINK).
//!
//! - `a_squirrel_shortcut_offers_the_app_of_the_newest_version`: the newest
//!   version by number (`1.0.10` over `1.0.9`), under the shortcut's name;
//!   other shortcuts are read as recorded.
//! - `a_quoted_name_with_more_arguments_is_accepted`.
//! - `a_version_without_the_program_is_skipped`, also when the program is a
//!   folder.
//! - `without_the_program_the_shortcut_is_left_out`: never `Update.exe`.
//! - `program_names_that_arent_plain_are_left_out`: `..\Zq.exe`, a full
//!   path, no `.exe`, a stream.
//! - `an_update_exe_shortcut_without_process_start_is_left_out`.
//! - `a_junction_as_an_app_folder_is_not_followed`.
//! - `a_squirrel_folder_reached_through_a_junction_is_not_read`.
//! - `only_an_update_exe_below_the_allowed_folder_is_looked_into`: on a
//!   component boundary; none without an allowed folder.
//! - `the_folder_of_update_exe_is_listed_within_a_bound`.
//! - `a_bounded_number_of_squirrel_shortcuts_is_looked_into`.

#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use keitora_service::apps::{
    SQUIRREL_FOLDER_ENTRIES, SQUIRREL_SHORTCUTS, ScanLimits, Shortcut, read_program_shortcuts,
};

// ---------------------------------------------------------------------------
// Shortcut files
// ---------------------------------------------------------------------------

/// `LinkFlags`: a `LinkInfo` follows the header.
const HAS_LINK_INFO: u32 = 0x02;
/// `LinkFlags`: `StringData` has `COMMAND_LINE_ARGUMENTS`.
const HAS_ARGUMENTS: u32 = 0x20;
/// `LinkFlags`: `StringData` is UTF-16.
const IS_UNICODE: u32 = 0x80;

/// `LinkCLSID`, as stored.
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// The size of a `LinkInfo` header with the Unicode offsets.
const INFO_HEADER: usize = 0x24;

/// `n` as a `u32`.
fn u32_of(n: usize) -> u32 {
    u32::try_from(n).expect("fits in a u32")
}

/// `text` in UTF-16LE, without a terminator.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The offset in a `LinkInfo` of what follows `body`.
fn at(body: &[u8]) -> u32 {
    u32_of(INFO_HEADER.checked_add(body.len()).expect("short"))
}

/// A shortcut to the local path `target` with `arguments`, if any: a
/// header, a `LinkInfo` with the path in ANSI (`?` for anything else) and
/// in UTF-16, the arguments in UTF-16 and the terminal block.
fn shortcut_bytes(target: &str, arguments: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    let volume_at = at(&body);
    // VolumeID: size, DRIVE_FIXED, a serial number, the label's offset and
    // an empty label.
    for field in [0x11_u32, 3, 0x1A2B_3C4D, 0x10] {
        body.extend_from_slice(&field.to_le_bytes());
    }
    body.push(0);
    let ansi_at = at(&body);
    body.extend(
        target
            .chars()
            .map(|c| u8::try_from(c).ok().filter(u8::is_ascii).unwrap_or(b'?')),
    );
    body.push(0);
    let suffix_at = at(&body);
    body.push(0);
    let unicode_at = at(&body);
    body.extend_from_slice(&utf16(target));
    body.extend_from_slice(&[0, 0]);
    let unicode_suffix_at = at(&body);
    body.extend_from_slice(&[0, 0]);
    let info_len = at(&body);
    let mut info = Vec::new();
    for field in [
        info_len,
        u32_of(INFO_HEADER),
        1,
        volume_at,
        ansi_at,
        0,
        suffix_at,
        unicode_at,
        unicode_suffix_at,
    ] {
        info.extend_from_slice(&field.to_le_bytes());
    }
    info.extend_from_slice(&body);

    let mut flags = HAS_LINK_INFO | IS_UNICODE;
    if arguments.is_some() {
        flags |= HAS_ARGUMENTS;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0x4C_u32.to_le_bytes());
    out.extend_from_slice(&LINK_CLSID);
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&[0; 0x4C - 0x18]);
    out.extend_from_slice(&info);
    if let Some(arguments) = arguments {
        let count = u16::try_from(arguments.encode_utf16().count()).expect("short");
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&utf16(arguments));
    }
    out.extend_from_slice(&[0; 4]);
    out
}

// ---------------------------------------------------------------------------
// Sandboxes
// ---------------------------------------------------------------------------

/// A fresh folder for `test_name`, under Cargo's temporary folder for
/// integration tests.
fn sandbox(test_name: &str) -> PathBuf {
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("squirrel_shortcuts")
        .join(test_name);
    let _ = fs::remove_dir_all(&test_root);
    let root = test_root.join(std::process::id().to_string());
    fs::create_dir_all(&root).expect("couldn't create the sandbox");
    root
}

/// `path` as text, without `\\?\`.
fn text(path: &Path) -> String {
    let text = path.to_str().expect("a path in UTF-8");
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

/// Creates an empty program file at `path`, and its folder.
fn program(path: &Path) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("creates the folder");
    fs::write(path, b"MZ").expect("creates a program file");
}

/// Makes `link` a junction to `target`; junctions need no privilege.
fn junction(link: &Path, target: &Path) {
    fs::create_dir_all(target).expect("creates the junction's target");
    let made = Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .env_remove("PSModulePath")
        .output()
        .expect("runs cmd");
    assert!(made.status.success(), "test setup: mklink /J: {made:?}");
}

/// A Squirrel install in a sandbox: its updater and its Start Menu.
struct Squirrel {
    /// The sandbox: the folder Squirrel apps may be looked for below.
    root: PathBuf,
    /// The app's folder, with `Update.exe`.
    app: PathBuf,
    /// The Start Menu folder.
    menu: PathBuf,
}

impl Squirrel {
    /// A sandbox for `test_name` with `Local\Zq\Update.exe`, an empty Start
    /// Menu, and `Zq.exe` in each of `versions`' `app-<version>` folders.
    fn new(test_name: &str, versions: &[&str]) -> Self {
        let root = sandbox(test_name);
        let app = root.join("Local").join("Zq");
        program(&app.join("Update.exe"));
        let menu = root.join("Menu");
        fs::create_dir_all(&menu).expect("creates the Start Menu");
        let squirrel = Self { root, app, menu };
        for version in versions {
            program(&squirrel.version(version).join("Zq.exe"));
        }
        squirrel
    }

    /// The folder of `version`.
    fn version(&self, version: &str) -> PathBuf {
        self.app.join(format!("app-{version}"))
    }

    /// `Update.exe`, as text.
    fn update_exe(&self) -> String {
        text(&self.app.join("Update.exe"))
    }

    /// Writes the shortcut `name.lnk` to `target` with `arguments`.
    fn shortcut(&self, name: &str, target: &str, arguments: Option<&str>) {
        let bytes = shortcut_bytes(target, arguments);
        fs::write(self.menu.join(format!("{name}.lnk")), bytes).expect("writes a shortcut");
    }

    /// What the Start Menu offers, Squirrel apps looked for below `allowed`,
    /// sorted.
    fn read_below(&self, allowed: Option<&Path>) -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> =
            read_program_shortcuts(&self.menu, &ScanLimits::DEFAULT, allowed)
                .into_iter()
                .map(|Shortcut { name, target }| (name, target))
                .collect();
        found.sort();
        found
    }

    /// What the Start Menu offers, Squirrel apps looked for in the sandbox.
    fn read(&self) -> Vec<(String, String)> {
        self.read_below(Some(&self.root))
    }

    /// The pair the shortcut `name` gives when it starts `Zq.exe` of
    /// `version`.
    fn offered(&self, name: &str, version: &str) -> (String, String) {
        (name.to_owned(), text(&self.version(version).join("Zq.exe")))
    }
}

// ---------------------------------------------------------------------------
// #210 — Squirrel shortcuts
// ---------------------------------------------------------------------------

#[test]
fn a_squirrel_shortcut_offers_the_app_of_the_newest_version() {
    let s = Squirrel::new(
        "a_squirrel_shortcut_offers_the_app_of_the_newest_version",
        &["1.0.2", "1.0.9", "1.0.10", "1.1.0-beta"],
    );
    fs::create_dir_all(s.app.join("packages")).expect("creates packages");
    s.shortcut("Zq Chat", &s.update_exe(), Some("--processStart Zq.exe"));
    let other = text(&s.root.join("Tools").join("zq-tool.exe"));
    s.shortcut("Zq Tool", &other, Some("--processStart Zq.exe"));

    assert_eq!(
        s.read(),
        vec![
            s.offered("Zq Chat", "1.0.10"),
            ("Zq Tool".to_owned(), other.clone())
        ]
    );
}

#[test]
fn a_quoted_name_with_more_arguments_is_accepted() {
    let s = Squirrel::new("a_quoted_name_with_more_arguments_is_accepted", &["1.0.0"]);
    s.shortcut(
        "Zq",
        &s.update_exe(),
        Some("--processStart \"Zq.exe\" --process-start-args \"--hidden\""),
    );
    assert_eq!(s.read(), vec![s.offered("Zq", "1.0.0")]);
}

#[test]
fn a_version_without_the_program_is_skipped() {
    let s = Squirrel::new("a_version_without_the_program_is_skipped", &["1.0.9"]);
    fs::create_dir_all(s.version("2.0.0")).expect("an empty newer version");
    fs::create_dir_all(s.version("3.0.0").join("Zq.exe")).expect("a folder named Zq.exe");
    program(&s.version("4.0.0").join("Other.exe"));
    s.shortcut("Zq", &s.update_exe(), Some("--processStart Zq.exe"));
    assert_eq!(s.read(), vec![s.offered("Zq", "1.0.9")]);
}

#[test]
fn without_the_program_the_shortcut_is_left_out() {
    let s = Squirrel::new("without_the_program_the_shortcut_is_left_out", &[]);
    program(&s.version("1.0.0").join("Other.exe"));
    program(&s.app.join("Zq.exe"));
    s.shortcut("Zq", &s.update_exe(), Some("--processStart Zq.exe"));
    assert_eq!(s.read(), Vec::new(), "never Update.exe, nor another folder");
}

#[test]
fn program_names_that_arent_plain_are_left_out() {
    let s = Squirrel::new("program_names_that_arent_plain_are_left_out", &["1.0.0"]);
    // What each name would reach if it were followed.
    program(&s.app.join("Zq.exe"));
    let outside = s.root.join("Outside").join("Zq.exe");
    program(&outside);
    program(&s.version("1.0.0").join("Zq"));
    let names = [
        r"..\Zq.exe".to_owned(),
        r"..\..\Outside\Zq.exe".to_owned(),
        text(&outside),
        format!("\"{}\"", text(&outside)),
        "Zq".to_owned(),
        "Zq.exe:stream.exe".to_owned(),
        "Zq/../Zq.exe".to_owned(),
        "..".to_owned(),
    ];
    for (index, name) in names.iter().enumerate() {
        s.shortcut(
            &format!("Zq {index}"),
            &s.update_exe(),
            Some(&format!("--processStart {name}")),
        );
    }
    assert_eq!(s.read(), Vec::new());
}

#[test]
fn an_update_exe_shortcut_without_process_start_is_left_out() {
    let s = Squirrel::new(
        "an_update_exe_shortcut_without_process_start_is_left_out",
        &["1.0.0"],
    );
    let update = s.update_exe();
    s.shortcut("No arguments", &update, None);
    s.shortcut("Empty", &update, Some(""));
    s.shortcut("Update", &update, Some("--update https://example.invalid"));
    s.shortcut("And wait", &update, Some("--processStartAndWait Zq.exe"));
    let upper = format!(r"{}\UPDATE.EXE", text(&s.app));
    s.shortcut("Upper", &upper, None);
    assert_eq!(s.read(), Vec::new());
}

#[test]
fn a_junction_as_an_app_folder_is_not_followed() {
    let s = Squirrel::new("a_junction_as_an_app_folder_is_not_followed", &["1.0.0"]);
    let elsewhere = s.root.join("Elsewhere");
    program(&elsewhere.join("Zq.exe"));
    junction(&s.version("9.0.0"), &elsewhere);
    assert!(
        s.version("9.0.0").join("Zq.exe").is_file(),
        "test setup: the junction leads to a Zq.exe"
    );
    s.shortcut("Zq", &s.update_exe(), Some("--processStart Zq.exe"));
    assert_eq!(s.read(), vec![s.offered("Zq", "1.0.0")]);

    fs::remove_dir_all(s.version("1.0.0")).expect("removes the real version");
    assert_eq!(s.read(), Vec::new(), "only the junction is left");
}

#[test]
fn a_squirrel_folder_reached_through_a_junction_is_not_read() {
    let s = Squirrel::new(
        "a_squirrel_folder_reached_through_a_junction_is_not_read",
        &["1.0.0"],
    );
    let linked = s.root.join("Linked");
    junction(&linked, &s.app);
    let through = text(&linked.join("Update.exe"));
    s.shortcut("Through", &through, Some("--processStart Zq.exe"));
    assert_eq!(s.read(), Vec::new());

    s.shortcut("Direct", &s.update_exe(), Some("--processStart Zq.exe"));
    assert_eq!(s.read(), vec![s.offered("Direct", "1.0.0")], "the control");
}

#[test]
fn only_an_update_exe_below_the_allowed_folder_is_looked_into() {
    let s = Squirrel::new(
        "only_an_update_exe_below_the_allowed_folder_is_looked_into",
        &["1.0.0"],
    );
    s.shortcut("Zq", &s.update_exe(), Some("--processStart Zq.exe"));
    let offered = vec![s.offered("Zq", "1.0.0")];

    assert_eq!(s.read_below(None), Vec::new(), "no allowed folder");
    // `Loc` is a prefix of `Local`'s text, not a folder above it.
    let prefix = s.root.join("Loc");
    assert_eq!(s.read_below(Some(&prefix)), Vec::new(), "{prefix:?}");
    assert_eq!(s.read_below(Some(&s.root.join("Other"))), Vec::new());

    assert_eq!(s.read_below(Some(&s.app)), offered);
    let upper = PathBuf::from(text(&s.root).to_uppercase());
    assert_eq!(s.read_below(Some(&upper)), offered, "ignoring letter case");
    let trailing = PathBuf::from(format!(r"{}\", text(&s.root)));
    assert_eq!(
        s.read_below(Some(&trailing)),
        offered,
        "a trailing separator"
    );
    let verbatim = PathBuf::from(format!(r"\\?\{}", text(&s.root)));
    assert_eq!(s.read_below(Some(&verbatim)), offered, "after \\\\?\\");
}

#[test]
fn the_folder_of_update_exe_is_listed_within_a_bound() {
    // Entries named `a0000`… are listed before `app-1.0.0`.
    let s = Squirrel::new(
        "the_folder_of_update_exe_is_listed_within_a_bound",
        &["1.0.0"],
    );
    s.shortcut("Zq", &s.update_exe(), Some("--processStart Zq.exe"));
    for index in 0..SQUIRREL_FOLDER_ENTRIES - 10 {
        fs::write(s.app.join(format!("a{index:04}")), b"").expect("writes a file");
    }
    assert_eq!(s.read(), vec![s.offered("Zq", "1.0.0")], "within the bound");

    for index in SQUIRREL_FOLDER_ENTRIES - 10..SQUIRREL_FOLDER_ENTRIES + 10 {
        fs::write(s.app.join(format!("a{index:04}")), b"").expect("writes a file");
    }
    assert_eq!(s.read(), Vec::new(), "past the bound");
}

#[test]
fn a_bounded_number_of_squirrel_shortcuts_is_looked_into() {
    let s = Squirrel::new(
        "a_bounded_number_of_squirrel_shortcuts_is_looked_into",
        &["1.0.0"],
    );
    for index in 0..SQUIRREL_SHORTCUTS + 5 {
        s.shortcut(
            &format!("Zq {index:03}"),
            &s.update_exe(),
            Some("--processStart Zq.exe"),
        );
    }
    let other = text(&s.root.join("Tools").join("zq-tool.exe"));
    s.shortcut("Zz Tool", &other, None);

    let found = s.read();
    let squirrel = found.iter().filter(|(_, target)| *target != other).count();
    assert_eq!(squirrel, SQUIRREL_SHORTCUTS);
    assert!(found.contains(&("Zz Tool".to_owned(), other)), "{found:?}");
}
