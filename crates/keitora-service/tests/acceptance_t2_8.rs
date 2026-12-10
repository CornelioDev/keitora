// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-2.8: the installed and running apps endpoint for
//! the app picker (Start Menu shortcuts and running processes). This file
//! tests the pieces the endpoint is made of, without the real Start Menu;
//! `acceptance_t2_8_service.rs` tests the endpoint through the engine and
//! the pipe, and `crates/keitora-ipc/tests/acceptance_t2_8.rs` the protocol.
//!
//! # The API these tests expect (module `keitora_service::apps`)
//!
//! ```text
//! /// Bounds on reading one Start Menu folder tree.
//! #[derive(Debug, Clone, Copy, PartialEq, Eq)]
//! pub struct ScanLimits {
//!     /// The most bytes a shortcut file may have; a larger one is skipped
//!     /// without being read.
//!     pub max_file_len: u64,
//!     /// The most directory entries (files and folders together) looked at
//!     /// in one folder tree; the rest are left unread.
//!     pub max_entries: usize,
//!     /// The deepest folder level read: 0 is the root folder alone, 1 its
//!     /// subfolders too, and so on.
//!     pub max_depth: usize,
//! }
//! impl ScanLimits {
//!     /// What the service uses.
//!     pub const DEFAULT: ScanLimits;
//! }
//!
//! /// A program a Start Menu shortcut starts.
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct Shortcut {
//!     /// The shortcut's file name without its `.lnk` extension: what the
//!     /// Start Menu shows.
//!     pub name: String,
//!     /// The full path of the program, as the shortcut records it.
//!     pub target: String,
//! }
//!
//! /// The local path a shortcut file (MS-SHLLINK) records for its target,
//! /// read from the bytes alone, or `None` if the bytes aren't a complete,
//! /// well-formed shortcut that records a local path.
//! pub fn parse_shortcut(bytes: &[u8]) -> Option<String>;
//!
//! /// The shortcuts in the folder tree `root`, within `limits`. Never
//! /// panics; whatever can't be read is skipped.
//! pub fn read_shortcuts(root: &Path, limits: &ScanLimits) -> Vec<Shortcut>;
//!
//! /// The Start Menu `Programs` folders whose shortcuts `client` may be
//! /// offered: the common one, plus the client's own when it is
//! /// identified and has a profile.
//! pub fn start_menu_folders(client: Option<&keitora_service::pipe::ClientIdentity>)
//!     -> Vec<PathBuf>;
//!
//! /// The picker's list from `shortcuts` and the image paths of `running`
//! /// processes, leaving out what `protected` says is never blocked. Works
//! /// on text alone: it touches no file.
//! pub fn merge(
//!     shortcuts: &[Shortcut],
//!     running: &[String],
//!     protected: &keitora_core::app::ProtectedProcesses,
//! ) -> Vec<keitora_ipc::InstalledApp>;
//!
//! /// One page of `apps`, and where the next page starts (`None` after
//! /// the last), with `next_offset` as every other list of the service.
//! pub fn page_of(apps: &[InstalledApp], page: keitora_ipc::PageRequest)
//!     -> (Vec<InstalledApp>, Option<u32>);
//! ```
//!
//! How the service composes them (which folders, which processes, caching)
//! is the developer's, within the behavior `acceptance_t2_8_service.rs`
//! tests.
//!
//! # Decisions taken for this task (orchestrator, standing authorization)
//!
//! - **No icons.** The service runs as `SYSTEM`; rendering icons means
//!   parsing user-controlled PE resources and shortcut icon locations with
//!   shell and COM APIs. Icons become a desktop-app concern in F3, with the
//!   mockup's letter avatar as the fallback. Nothing here tests icons.
//! - **Sources.** Shortcuts of the common Start Menu
//!   (`%ProgramData%\Microsoft\Windows\Start Menu\Programs`) and of the
//!   requesting pipe client's own `Programs` folder; running processes whose
//!   token user is the client's SID (the T-2.6 rule), never another user's,
//!   `SYSTEM`'s or a service account's. An unidentified client gets the
//!   common Start Menu only.
//! - **Shortcuts are attack surface run as `SYSTEM`.** They are parsed
//!   structurally from their bytes, within bounds on file size, entry count
//!   and depth; never resolved through COM or `IShellLink::Resolve` (no
//!   link tracking, no network); folders are walked without following any
//!   reparse point. A malformed, truncated or oversized shortcut is skipped
//!   and never panics.
//! - **What is offered.** Only programs at a local drive path (`C:\…`) whose
//!   file name ends in `.exe` (any letter case). Uninstallers are left out.
//!   One entry per program (its full path, ignoring letter case); a program
//!   both installed and running is listed once, as running, with the
//!   shortcut's name. Running programs first, then by name ignoring letter
//!   case (`str::to_lowercase`), then by path ignoring letter case.
//!   Pagination as every other list (`PageRequest`, `next_offset`).
//! - **Listing is read-only** and allowed at any time, during a strict
//!   session too; enumeration doesn't hold the engine's lock while it walks
//!   the disk, within a reasonable time bound.
//!
//! # Decisions taken by QA for this task (recorded in the report)
//!
//! - **Not holding the engine's lock, made testable:** `ListInstalledApps`
//!   reads nothing that lock guards, so it neither holds it nor waits for
//!   it (`acceptance_t2_8_service.rs` lists while a store write holds the
//!   lock). It needn't observe the clock first.
//! - **What counts as an uninstaller:** a name or executable file name that
//!   contains `uninstall`, or an executable file name that starts with
//!   `unins` (`unins000.exe`, `uninst.exe`, `Uninstall.exe`), ignoring letter
//!   case. "Containing uninstall" alone would miss Inno Setup's `unins000.exe`,
//!   the orchestrator's own example.
//! - **Programs Keitora never blocks are not offered:** whatever
//!   `keitora_core::app::ProtectedProcesses` protects (`explorer.exe`, the
//!   `System32` list, Keitora's own executables). A picked one would make a
//!   target that never blocks anything; the orchestrator's "Keitora's own
//!   executables are not offered" is the same rule.
//! - **A running program without a shortcut** is named after its file name
//!   without `.exe` (`C:\Tools\Zq Runner.exe` is "Zq Runner"): its version
//!   resource isn't read, which would parse a user-controlled PE file as
//!   `SYSTEM`.
//! - **Every entry makes a valid app target:** `Target::App { name, ids: {
//!   windows_exe, windows_path: path } }` passes `Blocklist::validate`, and
//!   `windows_exe` is always set, as the file name of `path` when there is
//!   one. A shortcut name longer than `MAX_NAME_LEN` bytes is still offered
//!   (under a valid name); how an entry whose path is longer than
//!   `MAX_APP_ID_LEN` is handled (dropped, or offered without a path) is the
//!   developer's.
//! - **Shortcut structure.** The target is the `LinkInfo`'s
//!   `LocalBasePath` (plus `CommonPathSuffix`), its Unicode form when the
//!   `LinkInfo` has one, otherwise its ANSI form read in the system's ANSI
//!   code page (Windows writes no Unicode form when that code page holds
//!   every character, as `é` in code page 1252, so ASCII or UTF-8 won't
//!   do). The `LinkTargetIDList` is skipped by its size and
//!   needn't be interpreted. Extra data blocks are skipped by their size,
//!   whatever their signature; the terminal block is required, so a
//!   truncated shortcut is malformed.
//! - **Reparse points:** a root folder that is a reparse point, or reached
//!   through one (a junction on its path), gives no shortcuts, so a user
//!   can't point their own `Start Menu` at another user's folder. Junctions
//!   need no privilege, so the tests use them.
//!
//! # Criteria covered
//!
//! - **SC1** shortcuts are parsed structurally, Unicode paths included:
//!   `a_minimal_shortcut_gives_its_local_target`,
//!   `a_shortcut_laid_out_as_windows_writes_one_gives_its_target`,
//!   `the_unicode_path_wins_over_the_ansi_one`,
//!   `an_ansi_path_is_read_in_the_systems_code_page` (runs where that code
//!   page is 1252, as on the maintainer's machine and the CI runner),
//!   `extra_data_blocks_of_any_signature_are_skipped`.
//! - **SC2** malformed and truncated shortcuts give nothing and never
//!   panic: `every_truncated_shortcut_is_malformed`,
//!   `malformed_shortcuts_give_nothing`,
//!   `mutated_and_random_bytes_never_panic`.
//! - **SC3** folders are walked within bounds: `shortcuts_in_the_folder_tree_are_read_with_their_names`,
//!   `a_shortcut_deeper_than_the_depth_limit_is_not_read`,
//!   `no_more_than_the_entry_limit_is_looked_at`,
//!   `an_oversized_shortcut_is_skipped`,
//!   `the_default_limits_are_bounded_and_fit_real_start_menus`.
//! - **SC4** unreadable shortcuts are skipped, the rest are read:
//!   `broken_shortcuts_are_skipped_and_the_rest_are_read`,
//!   `a_shortcut_another_process_holds_open_is_skipped_without_waiting`,
//!   `a_missing_folder_or_a_file_gives_no_shortcuts`.
//! - **SC5** reparse points are never followed:
//!   `a_junction_inside_the_folder_is_not_followed`,
//!   `a_root_that_is_a_junction_is_not_read`,
//!   `a_root_reached_through_a_junction_is_not_read`.
//! - **SC6** logs hold no shortcut name or path:
//!   `reading_shortcuts_logs_no_names_or_paths` (and
//!   `log_capture_sees_records_of_other_threads`, a harness check).
//! - **SR1** the client's Start Menu folders:
//!   `an_unidentified_client_gets_only_the_common_start_menu`,
//!   `a_client_gets_the_common_start_menu_and_its_own`,
//!   `a_client_without_a_profile_gets_only_the_common_start_menu`.
//! - **MG1** one entry per program; installed and running is running, with
//!   the shortcut's name:
//!   `an_app_installed_and_running_is_listed_once_as_running_with_its_shortcut_name`,
//!   `paths_are_compared_ignoring_letter_case`,
//!   `two_shortcuts_to_one_program_give_one_entry_whatever_their_order`,
//!   `a_program_that_runs_several_times_is_listed_once`,
//!   `the_same_file_name_in_two_folders_is_two_entries`,
//!   `a_running_program_without_a_shortcut_is_named_after_its_file`.
//! - **MG2** deterministic order: `running_programs_come_first_then_by_name_then_by_path`,
//!   `the_order_doesnt_depend_on_the_order_of_the_sources`.
//! - **MG3** what is offered: `only_programs_at_a_local_exe_path_are_offered`,
//!   `uninstallers_are_not_offered`,
//!   `programs_keitora_never_blocks_are_not_offered`,
//!   `every_entry_makes_a_valid_app_target`.
//! - **PG1** pagination: `pages_follow_the_page_request`,
//!   `an_offset_past_the_end_gives_an_empty_last_page`.
//!
//! # Verified by review, not here
//!
//! - Shortcuts are never resolved through COM, `IShellLink` or
//!   `IPersistFile` (no link tracking, no network, no shell extension loaded
//!   into the service); icons and version resources are never read.
//! - Folders and files are opened without following reparse points, also
//!   when one is swapped in while walking (for example with
//!   `keitora_sys::file_system::open_without_reparse` or an equivalent
//!   that refuses reparse points), and never on a network path; a file over
//!   the size limit is not read. A symbolic link to a file needs a
//!   privilege, so it isn't tested here.
//! - An opportunistic lock on a shortcut doesn't make the walk wait for its
//!   holder.
//! - The per-user folder comes from the client's identity as the pipe read
//!   it, never from what the client sends; the service never reads another
//!   user's folder.

#![cfg(test)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::app::ProtectedProcesses;
use keitora_core::model::{AppIdentifiers, Blocklist, MAX_APP_ID_LEN, MAX_NAME_LEN, Target};
use keitora_ipc::{InstalledApp, PageRequest};
use keitora_service::apps::{
    ScanLimits, Shortcut, merge, page_of, parse_shortcut, read_shortcuts, start_menu_folders,
};
use keitora_service::pipe::ClientIdentity;

// ---------------------------------------------------------------------------
// Building shortcut files (MS-SHLLINK), byte by byte
// ---------------------------------------------------------------------------

/// `LinkFlags`: a `LinkTargetIDList` follows the header.
const HAS_ID_LIST: u32 = 0x0000_0001;
/// `LinkFlags`: a `LinkInfo` follows.
const HAS_LINK_INFO: u32 = 0x0000_0002;
/// `LinkFlags`: `StringData` has a `NAME_STRING`.
const HAS_NAME: u32 = 0x0000_0004;
/// `LinkFlags`: `StringData` has a `RELATIVE_PATH`.
const HAS_RELATIVE_PATH: u32 = 0x0000_0008;
/// `LinkFlags`: `StringData` has a `WORKING_DIR`.
const HAS_WORKING_DIR: u32 = 0x0000_0010;
/// `LinkFlags`: `StringData` has `COMMAND_LINE_ARGUMENTS`.
const HAS_ARGUMENTS: u32 = 0x0000_0020;
/// `LinkFlags`: `StringData` has an `ICON_LOCATION`.
const HAS_ICON_LOCATION: u32 = 0x0000_0040;
/// `LinkFlags`: `StringData` is UTF-16.
const IS_UNICODE: u32 = 0x0000_0080;

/// The `StringData` flags, in the order their strings appear.
const STRING_FLAGS: [u32; 5] = [
    HAS_NAME,
    HAS_RELATIVE_PATH,
    HAS_WORKING_DIR,
    HAS_ARGUMENTS,
    HAS_ICON_LOCATION,
];

/// `LinkCLSID`, 00021401-0000-0000-C000-000000000046, as stored.
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];

/// The size of the shell link header.
const HEADER_LEN: usize = 0x4C;

/// Where the `LinkInfo` starts in a shortcut without a `LinkTargetIDList`.
const INFO_AT: usize = HEADER_LEN;

/// `a + b`, for helpers, which may not use plain arithmetic.
fn add(a: usize, b: usize) -> usize {
    a.checked_add(b).expect("no overflow in test data")
}

/// `a - b`, for helpers.
fn sub(a: usize, b: usize) -> usize {
    a.checked_sub(b).expect("no underflow in test data")
}

/// `n` as a `u32`.
fn u32_of(n: usize) -> u32 {
    u32::try_from(n).expect("fits in a u32")
}

/// `n` as a `u16`.
fn u16_of(n: usize) -> u16 {
    u16::try_from(n).expect("fits in a u16")
}

/// `text` in UTF-16LE, without a terminator.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// `text` as the system's ANSI code page would hold it, for ASCII: other
/// characters become `?`, as Windows writes characters the code page lacks.
fn ansi(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(c).ok().filter(u8::is_ascii).unwrap_or(b'?'))
        .collect()
}

/// What a shortcut's `LinkInfo` holds.
#[derive(Debug, Clone, Default)]
struct Info {
    /// `LocalBasePath`, in the ANSI code page, without its NUL; with a
    /// `VolumeID` before it.
    local: Option<Vec<u8>>,
    /// `LocalBasePathUnicode`; when set, the header is 0x24 bytes long.
    unicode: Option<String>,
    /// `NetName` of a `CommonNetworkRelativeLink`, such as `\\server\share`.
    network: Option<Vec<u8>>,
    /// `CommonPathSuffix`, without its NUL.
    suffix: Vec<u8>,
}

/// `n` as the offset of what comes next in a `LinkInfo` whose header is
/// `header` bytes and whose body so far is `body`.
fn offset(header: usize, body: &[u8]) -> u32 {
    u32_of(add(header, body.len()))
}

/// The bytes of a `LinkInfo` structure.
fn link_info(info: &Info) -> Vec<u8> {
    let header: usize = if info.unicode.is_some() { 0x24 } else { 0x1C };
    let mut body: Vec<u8> = Vec::new();
    let mut volume_at = 0;
    let mut local_at = 0;
    let mut network_at = 0;
    let mut flags = 0_u32;
    if let Some(local) = &info.local {
        flags |= 1;
        volume_at = offset(header, &body);
        // VolumeID: size, DRIVE_FIXED, a serial number, the label's offset,
        // and an empty label.
        body.extend_from_slice(&0x11_u32.to_le_bytes());
        body.extend_from_slice(&3_u32.to_le_bytes());
        body.extend_from_slice(&0x1A2B_3C4D_u32.to_le_bytes());
        body.extend_from_slice(&0x10_u32.to_le_bytes());
        body.push(0);
        local_at = offset(header, &body);
        body.extend_from_slice(local);
        body.push(0);
    }
    if let Some(net) = &info.network {
        flags |= 2;
        network_at = offset(header, &body);
        // CommonNetworkRelativeLink: size, no flags, the NetName's offset,
        // no device name, no provider type, then the NetName.
        body.extend_from_slice(&u32_of(add(0x14, add(net.len(), 1))).to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&0x14_u32.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(net);
        body.push(0);
    }
    let suffix_at = offset(header, &body);
    body.extend_from_slice(&info.suffix);
    body.push(0);
    let mut unicode_offsets = None;
    if let Some(unicode) = &info.unicode {
        let local_unicode_at = offset(header, &body);
        body.extend_from_slice(&utf16(unicode));
        body.extend_from_slice(&[0, 0]);
        let suffix_unicode_at = offset(header, &body);
        body.extend_from_slice(&[0, 0]);
        unicode_offsets = Some((local_unicode_at, suffix_unicode_at));
    }
    let mut out = Vec::new();
    for field in [
        offset(header, &body),
        u32_of(header),
        flags,
        volume_at,
        local_at,
        network_at,
        suffix_at,
    ] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    if let Some((local_unicode_at, suffix_unicode_at)) = unicode_offsets {
        out.extend_from_slice(&local_unicode_at.to_le_bytes());
        out.extend_from_slice(&suffix_unicode_at.to_le_bytes());
    }
    out.extend_from_slice(&body);
    out
}

/// A shortcut file, field by field.
#[derive(Debug, Clone, Default)]
struct Link {
    /// The `LinkTargetIDList`'s items, opaque to Keitora.
    id_list: Option<Vec<Vec<u8>>>,
    /// The `LinkInfo`.
    info: Option<Info>,
    /// `StringData`: each flag of [`STRING_FLAGS`] with its text.
    strings: Vec<(u32, String)>,
    /// Extra data blocks: signature and data, before the terminal block.
    extra: Vec<(u32, Vec<u8>)>,
}

impl Link {
    /// The file's bytes.
    fn bytes(&self) -> Vec<u8> {
        let mut flags = IS_UNICODE;
        if self.id_list.is_some() {
            flags |= HAS_ID_LIST;
        }
        if self.info.is_some() {
            flags |= HAS_LINK_INFO;
        }
        for (flag, _) in &self.strings {
            flags |= flag;
        }
        let mut out = Vec::new();
        out.extend_from_slice(&u32_of(HEADER_LEN).to_le_bytes());
        out.extend_from_slice(&LINK_CLSID);
        out.extend_from_slice(&flags.to_le_bytes());
        // FILE_ATTRIBUTE_ARCHIVE; creation, access and write times; the
        // target's size; the icon index; SW_SHOWNORMAL; no hot key; reserved.
        out.extend_from_slice(&0x20_u32.to_le_bytes());
        for time in [
            0x01D9_0000_0000_0000_u64,
            0x01D9_0000_0000_0001,
            0x01D9_0000_0000_0002,
        ] {
            out.extend_from_slice(&time.to_le_bytes());
        }
        out.extend_from_slice(&0x0001_2000_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        assert_eq!(out.len(), HEADER_LEN, "the header's size");
        if let Some(items) = &self.id_list {
            let mut list = Vec::new();
            for item in items {
                list.extend_from_slice(&u16_of(add(item.len(), 2)).to_le_bytes());
                list.extend_from_slice(item);
            }
            list.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(&u16_of(list.len()).to_le_bytes());
            out.extend_from_slice(&list);
        }
        if let Some(info) = &self.info {
            out.extend_from_slice(&link_info(info));
        }
        for flag in STRING_FLAGS {
            if let Some((_, text)) = self.strings.iter().find(|(f, _)| *f == flag) {
                out.extend_from_slice(&u16_of(text.encode_utf16().count()).to_le_bytes());
                out.extend_from_slice(&utf16(text));
            }
        }
        for (signature, data) in &self.extra {
            out.extend_from_slice(&u32_of(add(data.len(), 8)).to_le_bytes());
            out.extend_from_slice(&signature.to_le_bytes());
            out.extend_from_slice(data);
        }
        // The terminal block.
        out.extend_from_slice(&0_u32.to_le_bytes());
        out
    }
}

/// The `LinkInfo` of a local `target`: ANSI, plus Unicode when `target`
/// isn't ASCII, as Windows writes it.
fn local_info(target: &str) -> Info {
    Info {
        local: Some(ansi(target)),
        unicode: (!target.is_ascii()).then(|| target.to_owned()),
        network: None,
        suffix: Vec::new(),
    }
}

/// The smallest shortcut to `target`: a header, a `LinkInfo` and the
/// terminal block.
fn minimal(target: &str) -> Link {
    Link {
        info: Some(local_info(target)),
        ..Link::default()
    }
}

/// A shortcut to `target` laid out as Windows writes one: an ID list,
/// a `LinkInfo`, strings and several extra data blocks. Every value is made
/// up; none comes from a real machine.
fn realistic(target: &str) -> Link {
    let folder = target
        .rsplit_once('\\')
        .map_or(target, |(folder, _)| folder)
        .to_owned();
    let relative = format!(r"..\..\..\..\..\..\{}", target.get(3..).unwrap_or(target));
    let mut my_computer = vec![0x1F, 0x50];
    my_computer.extend_from_slice(&[
        0xE0, 0x4F, 0xD0, 0x20, 0xEA, 0x3A, 0x69, 0x10, 0xA2, 0xD8, 0x08, 0x00, 0x2B, 0x30, 0x30,
        0x9D,
    ]);
    let mut drive = b"/C:\\".to_vec();
    drive.extend_from_slice(&[0; 19]);
    let file_item: Vec<u8> = (0_u8..60).map(|byte| byte.wrapping_mul(7)).collect();
    let property_store: Vec<u8> = (0_u8..120).map(|byte| byte ^ 0x5A).collect();
    let mut tracker = vec![0_u8; 0x58];
    if let Some(first) = tracker.first_mut() {
        *first = 0x58;
    }
    Link {
        id_list: Some(vec![my_computer, drive, file_item]),
        info: Some(local_info(target)),
        strings: vec![
            (HAS_RELATIVE_PATH, relative),
            (HAS_WORKING_DIR, folder),
            (HAS_ARGUMENTS, "--zq-flag".to_owned()),
            (HAS_ICON_LOCATION, target.to_owned()),
        ],
        extra: vec![
            // SpecialFolderDataBlock, KnownFolderDataBlock,
            // PropertyStoreDataBlock and TrackerDataBlock, with made-up data.
            (0xA000_0005, vec![0x26, 0, 0, 0, 0xC5, 0, 0, 0]),
            (0xA000_000B, (0_u8..20).collect()),
            (0xA000_0009, property_store),
            (0xA000_0003, tracker),
        ],
    }
}

/// [`realistic`], grown to exactly `len` bytes by one more extra data block
/// of a signature no version of Windows writes.
fn realistic_of_len(target: &str, len: usize) -> Vec<u8> {
    let mut link = realistic(target);
    let base = link.bytes().len();
    let data = sub(sub(len, base), 8);
    link.extra.push((0x4B5A_0001, vec![0x5A; data]));
    let bytes = link.bytes();
    assert_eq!(bytes.len(), len, "test setup: the padded shortcut's size");
    bytes
}

/// `bytes` with the `u32` at `at` set to `value`.
fn with_u32(mut bytes: Vec<u8>, at: usize, value: u32) -> Vec<u8> {
    bytes
        .get_mut(at..add(at, 4))
        .expect("test setup: a field inside the shortcut")
        .copy_from_slice(&value.to_le_bytes());
    bytes
}

/// `bytes` with the `u16` at `at` set to `value`.
fn with_u16(mut bytes: Vec<u8>, at: usize, value: u16) -> Vec<u8> {
    bytes
        .get_mut(at..add(at, 2))
        .expect("test setup: a field inside the shortcut")
        .copy_from_slice(&value.to_le_bytes());
    bytes
}

/// The bytes of [`minimal`] up to its terminal block, followed by `tail`
/// and `extra_flags` set in the header: for strings and blocks that
/// [`Link`] can't describe.
fn minimal_with_tail(target: &str, extra_flags: u32, tail: &[u8]) -> Vec<u8> {
    let bytes = minimal(target).bytes();
    let (body, _terminal) = bytes
        .split_at_checked(sub(bytes.len(), 4))
        .expect("test setup: a terminal block");
    let flags_at = 0x14;
    let flags = u32::from_le_bytes(
        body.get(flags_at..add(flags_at, 4))
            .expect("the flags")
            .try_into()
            .expect("four bytes"),
    );
    let mut out = with_u32(body.to_vec(), flags_at, flags | extra_flags);
    out.extend_from_slice(tail);
    out
}

/// A small, deterministic random source (xorshift64).
#[derive(Debug)]
struct Random(u64);

impl Random {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x.wrapping_shl(13);
        x ^= x.wrapping_shr(7);
        x ^= x.wrapping_shl(17);
        self.0 = x;
        x
    }

    /// A number below `bound`, which isn't 0.
    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("fits");
        usize::try_from(self.next_u64().checked_rem(bound).expect("a bound above 0")).expect("fits")
    }

    fn byte(&mut self) -> u8 {
        self.next_u64().to_le_bytes()[0]
    }
}

// ---------------------------------------------------------------------------
// Sandboxes and files
// ---------------------------------------------------------------------------

/// A fresh folder for `test_name`, under Cargo's temporary folder for
/// integration tests.
fn sandbox(test_name: &str) -> PathBuf {
    install_log_capture();
    let test_root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t2_8")
        .join(test_name);
    let _ = fs::remove_dir_all(&test_root);
    let root = test_root.join(std::process::id().to_string());
    fs::create_dir_all(&root).expect("couldn't create the sandbox");
    root
}

/// `path` as text, without `\\?\`.
fn path_text(path: &Path) -> String {
    let text = path.to_str().expect("a path in UTF-8");
    text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
}

/// Creates an empty program file at `dir\file_name`, so a shortcut's
/// target exists, and returns its path as text.
fn program(dir: &Path, file_name: &str) -> String {
    fs::create_dir_all(dir).expect("creates the programs folder");
    let path = dir.join(file_name);
    fs::write(&path, b"MZ").expect("creates a program file");
    path_text(&path)
}

/// Writes `bytes` to `dir\file_name`, creating `dir`.
fn put(dir: &Path, file_name: &str, bytes: &[u8]) {
    fs::create_dir_all(dir).expect("creates a folder");
    fs::write(dir.join(file_name), bytes).expect("writes a file");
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

/// What `read_shortcuts` found, as sorted (name, target) pairs.
fn found(root: &Path, limits: &ScanLimits) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = read_shortcuts(root, limits)
        .into_iter()
        .map(|shortcut| (shortcut.name, shortcut.target))
        .collect();
    pairs.sort();
    pairs
}

/// A (name, target) pair.
fn pair(name: &str, target: &str) -> (String, String) {
    (name.to_owned(), target.to_owned())
}

// ---------------------------------------------------------------------------
// Merging
// ---------------------------------------------------------------------------

/// A shortcut named `name` to `target`.
fn shortcut(name: &str, target: &str) -> Shortcut {
    Shortcut {
        name: name.to_owned(),
        target: target.to_owned(),
    }
}

/// Image paths of running processes.
fn running(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|path| (*path).to_owned()).collect()
}

/// A made-up Windows folder and Keitora install, on a drive letter no test
/// machine uses: `merge` works on text alone.
fn protected() -> ProtectedProcesses {
    ProtectedProcesses::new(r"Q:\Win", &[r"Q:\Keitora\keitora-desktop.exe"])
}

/// An entry as the picker lists it.
fn app(name: &str, path: &str, running: bool) -> InstalledApp {
    InstalledApp {
        name: name.to_owned(),
        windows_exe: Some(path.rsplit('\\').next().expect("a file name").to_owned()),
        path: Some(path.to_owned()),
        running,
    }
}

/// The (name, path) of each entry, ignoring letter case of the path.
fn names_and_paths(apps: &[InstalledApp]) -> Vec<(String, String)> {
    apps.iter()
        .map(|app| {
            (
                app.name.clone(),
                app.path.clone().unwrap_or_default().to_lowercase(),
            )
        })
        .collect()
}

/// Fails the test unless every entry makes a valid app target, with a
/// `.exe` file name that is the file name of its path.
fn assert_valid_targets(apps: &[InstalledApp]) {
    for entry in apps {
        let target = Target::App {
            name: entry.name.clone(),
            ids: AppIdentifiers {
                windows_exe: entry.windows_exe.clone(),
                windows_path: entry.path.clone(),
                ..AppIdentifiers::default()
            },
        };
        let blocklist = Blocklist {
            id: "picked".to_owned(),
            name: "Picked".to_owned(),
            color: "#123456".to_owned(),
            targets: vec![target],
            exceptions: Vec::new(),
            block_during_breaks: false,
        };
        if let Err(error) = blocklist.validate() {
            panic!("{entry:?} doesn't make a valid app target: {error:?}");
        }
        let exe = entry
            .windows_exe
            .as_deref()
            .unwrap_or_else(|| panic!("{entry:?} has no file name"));
        assert!(
            exe.to_lowercase().ends_with(".exe"),
            "{entry:?}: not an .exe"
        );
        if let Some(path) = &entry.path {
            assert_eq!(
                path.rsplit('\\').next(),
                Some(exe),
                "{entry:?}: windows_exe is the path's file name"
            );
        }
    }
}

/// A page request.
fn page(offset: u32, limit: u32) -> PageRequest {
    PageRequest::new(offset, limit).expect("test setup: a valid page")
}

// ---------------------------------------------------------------------------
// Logs (the pattern of T-2.5's and T-2.6's tests)
// ---------------------------------------------------------------------------

/// Where captured log lines are written.
#[derive(Debug, Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl LogBuffer {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

thread_local! {
    /// The buffer capturing this thread's records, if any.
    static CAPTURE: RefCell<Option<LogBuffer>> = const { RefCell::new(None) };
}

/// The buffer capturing every thread's records, if any: the walk may log
/// from threads of its own. Only tests holding [`one_capture_at_a_time`]
/// set it.
static CAPTURE_ALL: Mutex<Option<LogBuffer>> = Mutex::new(None);

/// Only one test of this binary captures every thread's logs at a time.
fn one_capture_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes each record to the capture buffer of the thread that logged it,
/// and to the buffer capturing every thread, when those are set.
#[derive(Debug)]
struct Captures;

impl io::Write for Captures {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(mut buffer) = CAPTURE.with_borrow(Clone::clone) {
            io::Write::write(&mut buffer, bytes)?;
        }
        let all = CAPTURE_ALL
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(mut buffer) = all {
            io::Write::write(&mut buffer, bytes)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Installs, once per test binary, one global subscriber that formats every
/// record, at every level, into [`Captures`] (PR #153): with one global
/// subscriber at `TRACE`, installed before any test runs code that logs,
/// every callsite is always enabled. Every test calls it first.
fn install_log_capture() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| Captures)
            .finish();
        tracing::subscriber::set_global_default(subscriber)
            .expect("no other global subscriber is set in this test binary");
    });
}

/// Runs `action` with every record of every thread captured, and returns
/// its result and the text logged. Call it only while holding
/// [`one_capture_at_a_time`].
fn capture_all_logs<T>(action: impl FnOnce() -> T) -> (T, String) {
    install_log_capture();
    let buffer = LogBuffer::default();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = Some(buffer.clone());
    let result = action();
    *CAPTURE_ALL.lock().unwrap_or_else(PoisonError::into_inner) = None;
    (result, buffer.text())
}

/// The log test proves something only if the capture sees what another
/// thread logs.
#[test]
fn log_capture_sees_records_of_other_threads() {
    let _one = one_capture_at_a_time();
    install_log_capture();
    let ((), logs) = capture_all_logs(|| {
        thread::spawn(|| tracing::debug!("zq-capture-check-t28"))
            .join()
            .expect("the logging thread ends");
    });
    assert!(logs.contains("zq-capture-check-t28"), "{logs}");
}

// ---------------------------------------------------------------------------
// SC1 — shortcuts are parsed structurally
// ---------------------------------------------------------------------------

#[test]
fn a_minimal_shortcut_gives_its_local_target() {
    install_log_capture();
    let target = r"C:\Program Files\Zq Fixture\zq-fixture.exe";
    assert_eq!(
        parse_shortcut(&minimal(target).bytes()).as_deref(),
        Some(target)
    );
}

#[test]
fn a_shortcut_laid_out_as_windows_writes_one_gives_its_target() {
    install_log_capture();
    for target in [
        r"C:\Program Files (x86)\Zq Games\ZqLauncher.exe",
        r"D:\Tools\zq.exe",
        r"C:\Windows\System32\notepad.exe",
    ] {
        assert_eq!(
            parse_shortcut(&realistic(target).bytes()).as_deref(),
            Some(target),
            "{target}"
        );
    }
}

#[test]
fn the_unicode_path_wins_over_the_ansi_one() {
    install_log_capture();
    // A per-user install under a profile whose name isn't ASCII, as on the
    // maintainer's own machine. The ANSI path holds `?` instead.
    for target in [
        "C:\\Users\\Jos\u{e9}\\AppData\\Local\\Programs\\Zq Code\\Zq Code.exe",
        "C:\\\u{30c4}\u{30fc}\u{30eb}\\\u{65e5}\u{672c}.exe",
    ] {
        let link = minimal(target);
        assert!(
            link.info
                .as_ref()
                .and_then(|info| info.local.as_ref())
                .is_some_and(|local| local.contains(&b'?')),
            "test setup: the ANSI path is lossy"
        );
        assert_eq!(
            parse_shortcut(&link.bytes()).as_deref(),
            Some(target),
            "minimal: {target}"
        );
        assert_eq!(
            parse_shortcut(&realistic(target).bytes()).as_deref(),
            Some(target),
            "realistic: {target}"
        );
    }
}

/// The system's ANSI code page, from the registry, if it can be read.
fn ansi_code_page() -> Option<u32> {
    let output = Command::new("reg")
        .args([
            "query",
            r"HKLM\SYSTEM\CurrentControlSet\Control\Nls\CodePage",
            "/v",
            "ACP",
        ])
        .output()
        .ok()?;
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .last()?
        .parse()
        .ok()
}

#[test]
fn an_ansi_path_is_read_in_the_systems_code_page() {
    install_log_capture();
    // When the system's ANSI code page can hold every character of the
    // path, Windows writes the ANSI path alone, with no Unicode one: QA
    // measured it on Windows 11 with `WScript.Shell` for a path holding
    // `é` in code page 1252. That is how the shortcuts of per-user installs
    // under a profile such as `C:\Users\José` look.
    let Some(1252) = ansi_code_page() else {
        eprintln!("skipped: the system's ANSI code page isn't 1252");
        return;
    };
    let ansi = b"C:\\Users\\Jos\xE9\\AppData\\Local\\Programs\\Zq\\caf\xE9.exe".to_vec();
    let expected = "C:\\Users\\Jos\u{e9}\\AppData\\Local\\Programs\\Zq\\caf\u{e9}.exe";
    for mut link in [minimal(expected), realistic(expected)] {
        link.info = Some(Info {
            local: Some(ansi.clone()),
            ..Info::default()
        });
        assert_eq!(parse_shortcut(&link.bytes()).as_deref(), Some(expected));
    }
}

#[test]
fn extra_data_blocks_of_any_signature_are_skipped() {
    install_log_capture();
    let target = r"C:\Zq\big.exe";
    for len in [4096, 20_000] {
        assert_eq!(
            parse_shortcut(&realistic_of_len(target, len)).as_deref(),
            Some(target),
            "a shortcut of {len} bytes with an unknown block"
        );
    }
    // The string data's flags tell its length; a name string is skipped too.
    let mut named = realistic(target);
    named.strings.push((HAS_NAME, "A comment".to_owned()));
    assert_eq!(parse_shortcut(&named.bytes()).as_deref(), Some(target));
}

// ---------------------------------------------------------------------------
// SC2 — malformed and truncated shortcuts give nothing, never a panic
// ---------------------------------------------------------------------------

#[test]
fn every_truncated_shortcut_is_malformed() {
    install_log_capture();
    for bytes in [
        minimal(r"C:\Zq\cut.exe").bytes(),
        realistic(r"C:\Zq\cut.exe").bytes(),
        realistic("C:\\Zq\\caf\u{e9}.exe").bytes(),
    ] {
        assert!(
            parse_shortcut(&bytes).is_some(),
            "test setup: whole, it parses"
        );
        for len in 0..bytes.len() {
            let prefix = bytes.get(..len).expect("in range");
            assert_eq!(
                parse_shortcut(prefix),
                None,
                "a shortcut cut to {len} of {} bytes",
                bytes.len()
            );
        }
    }
}

#[test]
fn malformed_shortcuts_give_nothing() {
    install_log_capture();
    let target = r"C:\Zq\bad.exe";
    let good = minimal(target).bytes();
    let unicode = minimal("C:\\Zq\\caf\u{e9}.exe").bytes();
    let real = realistic(target).bytes();
    assert!(parse_shortcut(&good).is_some(), "test setup");
    assert!(parse_shortcut(&unicode).is_some(), "test setup");
    assert!(parse_shortcut(&real).is_some(), "test setup");

    let mut wrong_clsid = good.clone();
    wrong_clsid[4] ^= 0xFF;
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("only a NUL", vec![0]),
        (
            "text",
            b"[InternetShortcut]\r\nURL=https://example.com/\r\n".to_vec(),
        ),
        (
            "a header size other than 0x4C",
            with_u32(good.clone(), 0, 0x4B),
        ),
        ("a header size of 0", with_u32(good.clone(), 0, 0)),
        ("another class id", wrong_clsid),
        ("neither LinkInfo nor ID list", Link::default().bytes()),
        (
            "a LinkInfo larger than the file",
            with_u32(good.clone(), INFO_AT, 0xFFFF_FFF0),
        ),
        ("a LinkInfo of 4 bytes", with_u32(good.clone(), INFO_AT, 4)),
        (
            "a LinkInfo header smaller than its fields",
            with_u32(good.clone(), add(INFO_AT, 4), 0x10),
        ),
        (
            "a LocalBasePath offset past the LinkInfo",
            with_u32(good.clone(), add(INFO_AT, 16), 0xFFFF),
        ),
        (
            "a LocalBasePath offset of u32::MAX",
            with_u32(good.clone(), add(INFO_AT, 16), u32::MAX),
        ),
        (
            "a CommonPathSuffix offset past the LinkInfo",
            with_u32(good.clone(), add(INFO_AT, 24), 0xFFFF),
        ),
        (
            "a LocalBasePathUnicode offset past the LinkInfo",
            with_u32(unicode.clone(), add(INFO_AT, 0x1C), 0xFFFF),
        ),
        (
            "an ID list larger than the file",
            with_u16(real.clone(), HEADER_LEN, 0xFFFF),
        ),
        (
            "a string longer than the file",
            minimal_with_tail(
                target,
                HAS_NAME,
                &[0xFF, 0xFF, b'a', 0, b'b', 0, 0, 0, 0, 0],
            ),
        ),
        (
            "an extra data block smaller than its own header",
            minimal_with_tail(target, 0, &[5, 0, 0, 0, 1, 0, 0, 0, 0, 0]),
        ),
        (
            "an extra data block larger than the file",
            minimal_with_tail(
                target,
                0,
                &[
                    0xFF, 0xFF, 0xFF, 0x7F, 0x09, 0, 0, 0xA0, 1, 2, 3, 0, 0, 0, 0,
                ],
            ),
        ),
        (
            "an extra data block of u32::MAX bytes",
            minimal_with_tail(target, 0, &[0xFF, 0xFF, 0xFF, 0xFF, 0x09, 0, 0, 0xA0, 1, 2]),
        ),
    ];
    for (what, bytes) in cases {
        assert_eq!(parse_shortcut(&bytes), None, "{what}");
    }
}

#[test]
fn mutated_and_random_bytes_never_panic() {
    install_log_capture();
    let bases = [
        minimal(r"C:\Zq\fuzz.exe").bytes(),
        realistic(r"C:\Zq\fuzz.exe").bytes(),
        realistic("C:\\Zq\\f\u{fc}zz.exe").bytes(),
        Link {
            info: Some(Info {
                network: Some(br"\\server\share".to_vec()),
                suffix: b"zq.exe".to_vec(),
                ..Info::default()
            }),
            ..Link::default()
        }
        .bytes(),
    ];
    let extremes = [
        0_u32,
        1,
        3,
        4,
        7,
        8,
        0x1C,
        0x24,
        0x4C,
        0x7FFF_FFFF,
        0xFFFF_FFFF,
    ];
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let started = Instant::now();
    for round in 0..20_000_u32 {
        let base = &bases[usize::try_from(round).expect("fits") % bases.len()];
        let mut bytes = base.clone();
        match random.below(4) {
            0 => {
                for _ in 0..=random.below(8) {
                    let at = random.below(bytes.len());
                    bytes[at] = random.byte();
                }
            }
            1 => {
                let at = random.below(bytes.len().saturating_sub(4));
                let value = extremes[random.below(extremes.len())];
                bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            2 => {
                let at = random.below(bytes.len());
                let value = extremes[random.below(extremes.len())];
                for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
                    bytes.insert(at + index, byte);
                }
            }
            _ => {
                let len = random.below(bytes.len());
                bytes.truncate(len);
                bytes.extend((0..random.below(64)).map(|_| random.byte()));
            }
        }
        let _ = parse_shortcut(&bytes);
    }
    // A valid header followed by noise, and noise alone.
    for _ in 0..5_000 {
        let mut bytes = bases[0][..HEADER_LEN].to_vec();
        bytes[0x14..0x18].copy_from_slice(&random.next_u64().to_le_bytes()[..4]);
        bytes.extend((0..random.below(2048)).map(|_| random.byte()));
        let _ = parse_shortcut(&bytes);
        let noise: Vec<u8> = (0..random.below(512)).map(|_| random.byte()).collect();
        let _ = parse_shortcut(&noise);
    }
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "parsing 30,000 small shortcuts took {:?}",
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------
// SC3 — walking a folder tree within bounds
// ---------------------------------------------------------------------------

#[test]
fn the_default_limits_are_bounded_and_fit_real_start_menus() {
    install_log_capture();
    let limits = ScanLimits::DEFAULT;
    // Real shortcuts are a few KiB; property stores make some larger.
    assert!(
        (16 * 1024..=1024 * 1024).contains(&limits.max_file_len),
        "{limits:?}"
    );
    // A Start Menu has hundreds of entries, rarely thousands.
    assert!(
        (1_000..=100_000).contains(&limits.max_entries),
        "{limits:?}"
    );
    // `Programs\Vendor\Product\App.lnk` is depth 2.
    assert!((3..=16).contains(&limits.max_depth), "{limits:?}");
}

#[test]
fn shortcuts_in_the_folder_tree_are_read_with_their_names() {
    let root = sandbox("shortcuts_in_the_folder_tree_are_read_with_their_names");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let editor = program(&apps, "zq-editor.exe");
    let viewer = program(&apps, "zq-viewer.exe");
    let deep = program(&apps, "zq-deep.exe");
    let upper = program(&apps, "ZQ-UPPER.EXE");
    let unicode = program(&apps.join("caf\u{e9}"), "caf\u{e9}.exe");
    put(&menu, "Zq Editor.lnk", &realistic(&editor).bytes());
    put(
        &menu.join("Zq Tools"),
        "Zq Viewer.lnk",
        &minimal(&viewer).bytes(),
    );
    put(
        &menu.join("Zq Tools").join("Nested"),
        "Zq Deep.lnk",
        &realistic(&deep).bytes(),
    );
    put(&menu, "Zq Upper.LNK", &minimal(&upper).bytes());
    put(&menu, "Caf\u{e9} Zq.lnk", &realistic(&unicode).bytes());
    // Not shortcuts: ignored.
    put(
        &menu,
        "desktop.ini",
        b"[.ShellClassInfo]\r\nLocalizedResourceName=Zq\r\n",
    );
    put(
        &menu,
        "Zq Site.url",
        b"[InternetShortcut]\r\nURL=https://example.com/\r\n",
    );
    put(&menu, "notes.txt", &minimal(&editor).bytes());
    put(&menu, "Zq Editor.lnk.bak", &minimal(&editor).bytes());
    fs::create_dir_all(menu.join("Folder.lnk")).expect("creates a folder named like a shortcut");

    assert_eq!(
        found(&menu, &ScanLimits::DEFAULT),
        vec![
            pair("Caf\u{e9} Zq", &unicode),
            pair("Zq Deep", &deep),
            pair("Zq Editor", &editor),
            pair("Zq Upper", &upper),
            pair("Zq Viewer", &viewer),
        ]
    );
}

#[test]
fn a_shortcut_deeper_than_the_depth_limit_is_not_read() {
    let root = sandbox("a_shortcut_deeper_than_the_depth_limit_is_not_read");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let top = program(&apps, "zq-top.exe");
    let one = program(&apps, "zq-one.exe");
    let two = program(&apps, "zq-two.exe");
    put(&menu, "Zq Top.lnk", &minimal(&top).bytes());
    put(&menu.join("One"), "Zq One.lnk", &minimal(&one).bytes());
    put(
        &menu.join("One").join("Two"),
        "Zq Two.lnk",
        &minimal(&two).bytes(),
    );

    let limits = ScanLimits {
        max_depth: 1,
        ..ScanLimits::DEFAULT
    };
    assert_eq!(
        found(&menu, &limits),
        vec![pair("Zq One", &one), pair("Zq Top", &top)]
    );
    let root_only = ScanLimits {
        max_depth: 0,
        ..ScanLimits::DEFAULT
    };
    assert_eq!(found(&menu, &root_only), vec![pair("Zq Top", &top)]);
}

#[test]
fn no_more_than_the_entry_limit_is_looked_at() {
    let root = sandbox("no_more_than_the_entry_limit_is_looked_at");
    let apps = root.join("apps");
    let menu = root.join("menu");
    for index in 0..30 {
        let target = program(&apps, &format!("zq-many-{index}.exe"));
        put(
            &menu,
            &format!("Zq Many {index}.lnk"),
            &minimal(&target).bytes(),
        );
    }
    assert_eq!(found(&menu, &ScanLimits::DEFAULT).len(), 30, "test setup");

    let limits = ScanLimits {
        max_entries: 10,
        ..ScanLimits::DEFAULT
    };
    let some = found(&menu, &limits);
    assert!(
        (1..=10).contains(&some.len()),
        "with a limit of 10 entries, {} shortcuts were read",
        some.len()
    );
}

#[test]
fn an_oversized_shortcut_is_skipped() {
    let root = sandbox("an_oversized_shortcut_is_skipped");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let fits = program(&apps, "zq-fits.exe");
    let over = program(&apps, "zq-over.exe");
    put(&menu, "Zq Fits.lnk", &realistic_of_len(&fits, 4096));
    put(&menu, "Zq Over.lnk", &realistic_of_len(&over, 4097));
    assert_eq!(
        parse_shortcut(&realistic_of_len(&over, 4097)).as_deref(),
        Some(over.as_str()),
        "test setup: the larger shortcut is well formed"
    );

    let limits = ScanLimits {
        max_file_len: 4096,
        ..ScanLimits::DEFAULT
    };
    assert_eq!(found(&menu, &limits), vec![pair("Zq Fits", &fits)]);

    // One past the default limit is skipped too.
    let default_len = usize::try_from(ScanLimits::DEFAULT.max_file_len).expect("fits");
    put(
        &menu,
        "Zq Huge.lnk",
        &realistic_of_len(&over, default_len + 1),
    );
    let names: Vec<String> = found(&menu, &ScanLimits::DEFAULT)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, vec!["Zq Fits".to_owned(), "Zq Over".to_owned()]);
}

// ---------------------------------------------------------------------------
// SC4 — what can't be read is skipped
// ---------------------------------------------------------------------------

#[test]
fn broken_shortcuts_are_skipped_and_the_rest_are_read() {
    let root = sandbox("broken_shortcuts_are_skipped_and_the_rest_are_read");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let good = program(&apps, "zq-good.exe");
    let whole = realistic(&good).bytes();
    put(&menu, "Zq Good.lnk", &whole);
    put(&menu, "Zq Empty.lnk", b"");
    put(&menu, "Zq Text.lnk", b"not a shortcut at all");
    put(
        &menu,
        "Zq Truncated.lnk",
        whole.get(..whole.len() / 2).expect("in range"),
    );
    let mut garbage = Random(42);
    let noise: Vec<u8> = (0..3000).map(|_| garbage.byte()).collect();
    put(&menu, "Zq Noise.lnk", &noise);
    put(
        &menu.join("Sub"),
        "Zq Bad Offsets.lnk",
        &with_u32(minimal(&good).bytes(), add(INFO_AT, 16), u32::MAX),
    );

    assert_eq!(
        found(&menu, &ScanLimits::DEFAULT),
        vec![pair("Zq Good", &good)]
    );
}

#[test]
fn a_shortcut_another_process_holds_open_is_skipped_without_waiting() {
    let root = sandbox("a_shortcut_another_process_holds_open_is_skipped_without_waiting");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let free = program(&apps, "zq-free.exe");
    let held = program(&apps, "zq-held.exe");
    put(&menu, "Zq Free.lnk", &minimal(&free).bytes());
    put(&menu, "Zq Held.lnk", &minimal(&held).bytes());
    // Open with no sharing at all: any other open fails at once.
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(menu.join("Zq Held.lnk"))
        .expect("holds the shortcut open");

    let started = Instant::now();
    let pairs = found(&menu, &ScanLimits::DEFAULT);
    let took = started.elapsed();
    drop(handle);
    assert_eq!(pairs, vec![pair("Zq Free", &free)]);
    assert!(took < Duration::from_secs(5), "the walk took {took:?}");
}

#[test]
fn a_missing_folder_or_a_file_gives_no_shortcuts() {
    let root = sandbox("a_missing_folder_or_a_file_gives_no_shortcuts");
    assert_eq!(found(&root.join("missing"), &ScanLimits::DEFAULT), vec![]);
    put(&root, "Zq File.lnk", &minimal(r"C:\Zq\zq.exe").bytes());
    assert_eq!(
        found(&root.join("Zq File.lnk"), &ScanLimits::DEFAULT),
        vec![],
        "a root that is a file, even a shortcut, is not a folder"
    );
    assert_eq!(
        found(Path::new(""), &ScanLimits::DEFAULT),
        vec![],
        "an empty path"
    );
}

// ---------------------------------------------------------------------------
// SC5 — reparse points are never followed
// ---------------------------------------------------------------------------

#[test]
fn a_junction_inside_the_folder_is_not_followed() {
    let root = sandbox("a_junction_inside_the_folder_is_not_followed");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let outside = root.join("someone-elses-menu");
    let inside = program(&apps, "zq-inside.exe");
    let elsewhere = program(&apps, "zq-elsewhere.exe");
    put(&menu, "Zq Inside.lnk", &minimal(&inside).bytes());
    put(&outside, "Zq Elsewhere.lnk", &minimal(&elsewhere).bytes());
    junction(&menu.join("Linked"), &outside);
    assert!(
        menu.join("Linked").join("Zq Elsewhere.lnk").is_file(),
        "test setup: the junction leads to the other folder"
    );

    assert_eq!(
        found(&menu, &ScanLimits::DEFAULT),
        vec![pair("Zq Inside", &inside)]
    );
}

#[test]
fn a_root_that_is_a_junction_is_not_read() {
    let root = sandbox("a_root_that_is_a_junction_is_not_read");
    let apps = root.join("apps");
    let real = root.join("real-menu");
    let target = program(&apps, "zq-real.exe");
    put(&real, "Zq Real.lnk", &minimal(&target).bytes());
    let link = root.join("menu");
    junction(&link, &real);

    assert_eq!(
        found(&real, &ScanLimits::DEFAULT),
        vec![pair("Zq Real", &target)],
        "test setup: the real folder is read"
    );
    assert_eq!(found(&link, &ScanLimits::DEFAULT), vec![]);
}

#[test]
fn a_root_reached_through_a_junction_is_not_read() {
    let root = sandbox("a_root_reached_through_a_junction_is_not_read");
    let apps = root.join("apps");
    // As if a user had pointed their own `Start Menu` at another user's.
    let real_start_menu = root.join("other-user").join("Start Menu");
    let target = program(&apps, "zq-other.exe");
    put(
        &real_start_menu.join("Programs"),
        "Zq Other.lnk",
        &minimal(&target).bytes(),
    );
    let own_start_menu = root.join("own-user").join("Start Menu");
    fs::create_dir_all(root.join("own-user")).expect("creates the user's folder");
    junction(&own_start_menu, &real_start_menu);

    assert_eq!(
        found(&real_start_menu.join("Programs"), &ScanLimits::DEFAULT),
        vec![pair("Zq Other", &target)],
        "test setup: the real folder is read"
    );
    assert_eq!(
        found(&own_start_menu.join("Programs"), &ScanLimits::DEFAULT),
        vec![]
    );
}

// ---------------------------------------------------------------------------
// SC6 — no user data in the logs
// ---------------------------------------------------------------------------

#[test]
fn reading_shortcuts_logs_no_names_or_paths() {
    let _one = one_capture_at_a_time();
    let root = sandbox("reading_shortcuts_logs_no_names_or_paths");
    let apps = root.join("apps");
    let menu = root.join("menu");
    let secret = format!("zq-secret-{}", std::process::id());
    let target = program(&apps, &format!("{secret}-target.exe"));
    put(
        &menu,
        &format!("{secret}-good.lnk"),
        &minimal(&target).bytes(),
    );
    put(&menu, &format!("{secret}-broken.lnk"), b"broken");
    put(
        &menu,
        &format!("{secret}-huge.lnk"),
        &realistic_of_len(&target, 9000),
    );
    junction(&menu.join(format!("{secret}-junction")), &apps);
    let limits = ScanLimits {
        max_file_len: 8192,
        ..ScanLimits::DEFAULT
    };

    let (pairs, logs) = capture_all_logs(|| found(&menu, &limits));
    assert_eq!(pairs.len(), 1, "test setup: one good shortcut");
    assert!(!logs.contains(&secret), "the logs name a shortcut:\n{logs}");
    assert!(
        !logs.contains(&path_text(&root)),
        "the logs hold a path:\n{logs}"
    );
}

// ---------------------------------------------------------------------------
// SR1 — the client's Start Menu folders
// ---------------------------------------------------------------------------

/// `path` in a form to compare: lower case, without a trailing separator.
fn comparable(path: &Path) -> String {
    path_text(path).trim_end_matches('\\').to_lowercase()
}

/// The common `Programs` folder, from the environment of this test.
fn common_programs() -> String {
    let data = std::env::var_os("ProgramData").expect("%ProgramData% is set");
    comparable(
        &PathBuf::from(data)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs"),
    )
}

/// The current user's `Programs` folder, from the environment of this test.
fn own_programs() -> String {
    let roaming = std::env::var_os("APPDATA").expect("%APPDATA% is set");
    comparable(
        &PathBuf::from(roaming)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs"),
    )
}

/// The folders for `client`, comparable and sorted.
fn folders_for(client: Option<&ClientIdentity>) -> BTreeSet<String> {
    start_menu_folders(client)
        .iter()
        .map(|path| comparable(path))
        .collect()
}

#[test]
fn an_unidentified_client_gets_only_the_common_start_menu() {
    install_log_capture();
    assert_eq!(folders_for(None), BTreeSet::from([common_programs()]));
}

#[test]
fn a_client_gets_the_common_start_menu_and_its_own() {
    install_log_capture();
    let own = ClientIdentity::of_current_process().expect("reads this process's identity");
    assert_eq!(
        folders_for(Some(&own)),
        BTreeSet::from([common_programs(), own_programs()])
    );
}

#[test]
fn a_client_without_a_profile_gets_only_the_common_start_menu() {
    install_log_capture();
    let own = ClientIdentity::of_current_process().expect("reads this process's identity");
    let nobody = ClientIdentity {
        sid: "S-1-5-21-1000000001-1000000002-1000000003-4242".to_owned(),
        session_id: own.session_id,
    };
    assert_eq!(
        folders_for(Some(&nobody)),
        BTreeSet::from([common_programs()]),
        "a SID with no profile on this machine"
    );
}

// ---------------------------------------------------------------------------
// MG1 — one entry per program
// ---------------------------------------------------------------------------

#[test]
fn an_app_installed_and_running_is_listed_once_as_running_with_its_shortcut_name() {
    install_log_capture();
    let apps = merge(
        &[shortcut("Zq Editor", r"C:\Apps\Zq\zqedit.exe")],
        &running(&[r"C:\Apps\Zq\zqedit.exe"]),
        &protected(),
    );
    assert_eq!(apps, vec![app("Zq Editor", r"C:\Apps\Zq\zqedit.exe", true)]);

    let installed_only = merge(
        &[shortcut("Zq Editor", r"C:\Apps\Zq\zqedit.exe")],
        &[],
        &protected(),
    );
    assert_eq!(
        installed_only,
        vec![app("Zq Editor", r"C:\Apps\Zq\zqedit.exe", false)]
    );
}

#[test]
fn paths_are_compared_ignoring_letter_case() {
    install_log_capture();
    let apps = merge(
        &[shortcut("Zq Editor", r"C:\Apps\Zq\ZqEdit.exe")],
        &running(&[r"c:\apps\zq\ZQEDIT.EXE"]),
        &protected(),
    );
    assert_eq!(apps.len(), 1, "{apps:?}");
    let entry = &apps[0];
    assert_eq!(entry.name, "Zq Editor");
    assert!(entry.running);
    assert!(
        entry
            .path
            .as_deref()
            .is_some_and(|path| path.eq_ignore_ascii_case(r"C:\Apps\Zq\ZqEdit.exe")),
        "{entry:?}"
    );
    assert_valid_targets(&apps);
}

#[test]
fn two_shortcuts_to_one_program_give_one_entry_whatever_their_order() {
    install_log_capture();
    // The same program in the common and the per-user Start Menu, under two
    // names and in two letter cases.
    let first = shortcut("Zq Player", r"C:\Program Files\Zq\player.exe");
    let second = shortcut("Zq Player (user)", r"c:\program files\zq\PLAYER.exe");
    let one_way = merge(&[first.clone(), second.clone()], &[], &protected());
    let other_way = merge(&[second, first], &[], &protected());
    assert_eq!(one_way.len(), 1, "{one_way:?}");
    assert_eq!(one_way, other_way, "the result doesn't depend on the order");
    assert!(
        ["Zq Player", "Zq Player (user)"].contains(&one_way[0].name.as_str()),
        "{one_way:?}"
    );
    assert!(!one_way[0].running);
    assert_valid_targets(&one_way);
}

#[test]
fn a_program_that_runs_several_times_is_listed_once() {
    install_log_capture();
    let apps = merge(
        &[],
        &running(&[
            r"C:\Zq\browser.exe",
            r"C:\Zq\browser.exe",
            r"c:\zq\BROWSER.exe",
            r"C:\Zq\browser.exe",
        ]),
        &protected(),
    );
    assert_eq!(apps.len(), 1, "{apps:?}");
    assert!(apps[0].running);
    assert_eq!(apps[0].name.to_lowercase(), "browser");
    assert_valid_targets(&apps);
}

#[test]
fn the_same_file_name_in_two_folders_is_two_entries() {
    install_log_capture();
    let apps = merge(
        &[
            shortcut("Zq Python", r"C:\Zq\Python312\python.exe"),
            shortcut("Zq Python", r"C:\Zq\Python311\python.exe"),
        ],
        &running(&[r"C:\Zq\Other\python.exe"]),
        &protected(),
    );
    assert_eq!(
        apps,
        vec![
            app("python", r"C:\Zq\Other\python.exe", true),
            app("Zq Python", r"C:\Zq\Python311\python.exe", false),
            app("Zq Python", r"C:\Zq\Python312\python.exe", false),
        ]
    );
}

#[test]
fn a_running_program_without_a_shortcut_is_named_after_its_file() {
    install_log_capture();
    let apps = merge(
        &[],
        &running(&[r"C:\Tools\Zq Runner.exe", r"C:\Tools\zq.v2.EXE"]),
        &protected(),
    );
    assert_eq!(
        apps,
        vec![
            app("Zq Runner", r"C:\Tools\Zq Runner.exe", true),
            app("zq.v2", r"C:\Tools\zq.v2.EXE", true),
        ]
    );
}

// ---------------------------------------------------------------------------
// MG2 — a deterministic order
// ---------------------------------------------------------------------------

/// Shortcuts and running programs whose order is known.
fn mixed_sources() -> (Vec<Shortcut>, Vec<String>) {
    (
        vec![
            shortcut("beta", r"C:\B\beta.exe"),
            shortcut("Alpha", r"C:\A2\alpha.exe"),
            shortcut("alpha", r"C:\A1\alpha.exe"),
            shortcut("Gamma", r"C:\G\gamma.exe"),
            shortcut("delta", r"C:\D\delta.exe"),
        ],
        running(&[r"C:\G\gamma.exe", r"C:\R\zed.exe", r"C:\R\Able.exe"]),
    )
}

/// The order of [`mixed_sources`]: running first, then by name ignoring
/// letter case, then by path ignoring letter case.
fn mixed_order() -> Vec<InstalledApp> {
    vec![
        app("Able", r"C:\R\Able.exe", true),
        app("Gamma", r"C:\G\gamma.exe", true),
        app("zed", r"C:\R\zed.exe", true),
        app("alpha", r"C:\A1\alpha.exe", false),
        app("Alpha", r"C:\A2\alpha.exe", false),
        app("beta", r"C:\B\beta.exe", false),
        app("delta", r"C:\D\delta.exe", false),
    ]
}

#[test]
fn running_programs_come_first_then_by_name_then_by_path() {
    install_log_capture();
    let (shortcuts, running) = mixed_sources();
    assert_eq!(merge(&shortcuts, &running, &protected()), mixed_order());
}

#[test]
fn the_order_doesnt_depend_on_the_order_of_the_sources() {
    install_log_capture();
    let (mut shortcuts, mut running) = mixed_sources();
    for rotation in 0..shortcuts.len() {
        shortcuts.rotate_left(1);
        running.rotate_right(1);
        assert_eq!(
            names_and_paths(&merge(&shortcuts, &running, &protected())),
            names_and_paths(&mixed_order()),
            "rotation {rotation}"
        );
        let mut reversed = shortcuts.clone();
        reversed.reverse();
        assert_eq!(
            merge(&reversed, &running, &protected()),
            mixed_order(),
            "reversed, rotation {rotation}"
        );
    }
}

// ---------------------------------------------------------------------------
// MG3 — what is offered
// ---------------------------------------------------------------------------

#[test]
fn only_programs_at_a_local_exe_path_are_offered() {
    install_log_capture();
    let apps = merge(
        &[
            shortcut("Zq Program", r"C:\Zq\zq.exe"),
            shortcut("Zq Upper", r"D:\Zq\UPPER.EXE"),
            shortcut("Zq Console", r"C:\Windows\System32\compmgmt.msc"),
            shortcut("Zq Readme", r"C:\Zq\readme.txt"),
            shortcut("Zq Manual", r"C:\Zq\manual.pdf"),
            shortcut("Zq Script", r"C:\Zq\run.bat"),
            shortcut("Zq Screen", r"C:\Zq\saver.scr"),
            shortcut("Zq Share", r"\\server\share\zq.exe"),
            shortcut("Zq Relative", "zq-relative.exe"),
            shortcut("Zq Rooted", r"\Zq\rooted.exe"),
            shortcut("Zq Drive Relative", "C:zq-drive.exe"),
            shortcut("Zq Site", "https://example.com/zq.exe"),
            shortcut("Zq Folder", r"C:\Zq\"),
            shortcut("Zq Exe Folder", r"C:\Zq\tool.exe\"),
            shortcut("Zq Nothing", ""),
        ],
        &running(&[r"C:\Zq\running.exe", r"\\server\share\remote.exe"]),
        &protected(),
    );
    assert_eq!(
        apps,
        vec![
            app("running", r"C:\Zq\running.exe", true),
            app("Zq Program", r"C:\Zq\zq.exe", false),
            app("Zq Upper", r"D:\Zq\UPPER.EXE", false),
        ]
    );
}

#[test]
fn uninstallers_are_not_offered() {
    install_log_capture();
    let apps = merge(
        &[
            shortcut("Zq", r"C:\Zq\zq.exe"),
            shortcut("Zq Installer", r"C:\Zq\zqinstall.exe"),
            // By name.
            shortcut("Uninstall Zq", r"C:\Zq\setup.exe"),
            shortcut("Zq UNINSTALLER", r"C:\Zq\helper.exe"),
            // By file name.
            shortcut("Zq Remove", r"C:\Zq1\unins000.exe"),
            shortcut("Zq Remove 2", r"C:\Zq2\Uninstall.exe"),
            shortcut("Zq Remove 3", r"C:\Zq3\uninst.exe"),
            shortcut("Desinstalar Zq", r"C:\Zq4\UNINS001.EXE"),
            shortcut("Zq Remove 5", r"C:\Zq5\zq-uninstall-helper.exe"),
        ],
        &running(&[r"C:\Zq6\unins000.exe", r"C:\Zq\zq.exe"]),
        &protected(),
    );
    assert_eq!(
        apps,
        vec![
            app("Zq", r"C:\Zq\zq.exe", true),
            app("Zq Installer", r"C:\Zq\zqinstall.exe", false),
        ]
    );
}

#[test]
fn programs_keitora_never_blocks_are_not_offered() {
    install_log_capture();
    let apps = merge(
        &[
            shortcut("File Explorer", r"Q:\Win\explorer.exe"),
            shortcut("Keitora", r"Q:\Keitora\keitora-desktop.exe"),
            shortcut("Notepad", r"Q:\Win\notepad.exe"),
            shortcut("Zq Explorer Copy", r"Q:\Other\explorer.exe"),
        ],
        &running(&[
            r"Q:\Win\explorer.exe",
            r"Q:\Win\System32\sihost.exe",
            r"q:\win\system32\RUNTIMEBROKER.EXE",
            r"Q:\Win\System32\svchost.exe",
            r"Q:\Keitora\keitora-desktop.exe",
            r"Q:\Win\System32\calc.exe",
        ]),
        &protected(),
    );
    assert_eq!(
        apps,
        vec![
            app("calc", r"Q:\Win\System32\calc.exe", true),
            app("Notepad", r"Q:\Win\notepad.exe", false),
            app("Zq Explorer Copy", r"Q:\Other\explorer.exe", false),
        ]
    );
}

#[test]
fn every_entry_makes_a_valid_app_target() {
    install_log_capture();
    let long_name = "\u{e9}".repeat(255);
    assert!(
        long_name.len() > MAX_NAME_LEN,
        "test setup: too long a name"
    );
    let long_path = format!(r"C:\{}\zq-long.exe", "d".repeat(MAX_APP_ID_LEN));
    let apps = merge(
        &[
            shortcut(&long_name, r"C:\Zq\long-name.exe"),
            shortcut("Zq Long Path", &long_path),
            shortcut("", r"C:\Zq\no-name.exe"),
            shortcut("Zq Plain", r"C:\Zq\plain.exe"),
        ],
        &running(&[long_path.as_str(), r"C:\Zq\plain.exe", r"C:\Zq\other.exe"]),
        &protected(),
    );
    assert_valid_targets(&apps);
    let paths: Vec<String> = apps.iter().filter_map(|entry| entry.path.clone()).collect();
    for offered in [
        r"C:\Zq\long-name.exe",
        r"C:\Zq\plain.exe",
        r"C:\Zq\other.exe",
    ] {
        assert!(
            paths.iter().any(|path| path == offered),
            "{offered} should be offered: {apps:?}"
        );
    }
    assert!(
        apps.iter().all(|entry| !entry.name.is_empty()),
        "no entry has an empty name: {apps:?}"
    );
}

// ---------------------------------------------------------------------------
// PG1 — pages
// ---------------------------------------------------------------------------

/// Five entries, already in the picker's order.
fn five() -> Vec<InstalledApp> {
    (0..5)
        .map(|index| {
            app(
                &format!("Zq {index}"),
                &format!(r"C:\Zq\zq{index}.exe"),
                false,
            )
        })
        .collect()
}

#[test]
fn pages_follow_the_page_request() {
    install_log_capture();
    let all = five();
    assert_eq!(page_of(&all, page(0, 2)), (all[0..2].to_vec(), Some(2)));
    assert_eq!(page_of(&all, page(2, 2)), (all[2..4].to_vec(), Some(4)));
    assert_eq!(page_of(&all, page(4, 2)), (all[4..5].to_vec(), None));
    assert_eq!(page_of(&all, page(3, 2)), (all[3..5].to_vec(), None));
    assert_eq!(page_of(&all, page(0, 100)), (all.clone(), None));
    assert_eq!(page_of(&all, page(0, 5)), (all.clone(), None));
    assert_eq!(page_of(&all, page(1, 1)), (all[1..2].to_vec(), Some(2)));
    assert_eq!(page_of(&[], page(0, 10)), (Vec::new(), None));
}

#[test]
fn an_offset_past_the_end_gives_an_empty_last_page() {
    install_log_capture();
    let all = five();
    for offset in [5, 6, 1000, u32::MAX] {
        assert_eq!(
            page_of(&all, page(offset, 100)),
            (Vec::new(), None),
            "offset {offset}"
        );
    }
}
