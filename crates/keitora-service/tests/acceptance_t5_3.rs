// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.3: the ACL of `%ProgramData%\Keitora` (write
//! for `SYSTEM` and Administrators only, no access for Users) and a
//! race-free check of the store's files before the store opens. Test depth:
//! critical (persistence, strict mode and the service's attack surface).
//! Issues #9, #14, #177 and #190.
//!
//! # Decisions taken for this task (orchestrator)
//!
//! - **Scope.** Service mode: the default `%ProgramData%\Keitora`, the
//!   service running as `SYSTEM`. Console mode (`--data-dir`, or
//!   `%LOCALAPPDATA%\Keitora-dev`) changes no ACL and refuses no file: it
//!   keeps ADR-0019's trust model (only its own user is trusted from files
//!   it doesn't trust), with the handle-based check as its input.
//! - **The folder's DACL** is protected (it inherits nothing from
//!   `C:\ProgramData`): `SYSTEM` and Administrators full control,
//!   inherited by files and subfolders; no access at all for Users,
//!   Authenticated Users, Everyone or anyone else. Its owner is `SYSTEM` or
//!   Administrators: whoever creates it, never forced, so `SYSTEM` for the
//!   service and Administrators for an elevated test. The same holds for
//!   `logs`. Files the folder hands down pass the store's file check (#177).
//! - **An existing folder** that is a plain directory owned by `SYSTEM` or
//!   Administrators is reset to that DACL, `logs` too, and the files already
//!   in them (store and log files) lose every inherited access for other
//!   accounts. A folder owned by any other account, or a `Keitora` or `logs`
//!   that is a reparse point, or a file in the folder's place, is refused:
//!   nothing there changes, there are no file logs (stderr only, as T-2.1
//!   requires for an unusable log folder), and the service runs without its
//!   engine, with a line that says why and what an administrator should do
//!   (#190: no automatic take-over of a folder a user owns).
//! - **Securing happens first**, before logging is set up and before the
//!   store opens (`service_main`).
//! - **Store files** (`keitora.db`, `-journal`, `-wal`, `-shm`): in service
//!   mode each must be absent, or a regular file (not a directory, not a
//!   reparse point) with one link, owned by `SYSTEM` or Administrators and
//!   writable by no other account; the data folder must be owned by `SYSTEM`
//!   or Administrators. Otherwise the store isn't opened (a foreign journal
//!   is never played back or kept), the engine doesn't start, and the
//!   service keeps running, answers every request with `internal`, and logs
//!   the reason once, with no account name and no path of user data. The
//!   check is race-free: a handle on the folder and on each existing file,
//!   opened without following reparse points and without
//!   `FILE_SHARE_DELETE`, is held across the check and the store's open; the
//!   owner and DACL are read from those handles. This replaces T-2.7's
//!   path-based check.
//!
//! # The API these tests expect
//!
//! In `keitora_service::data_dir`:
//!
//! - `DATA_DIR_DACL: &str`: the data folder's DACL in SDDL, as described
//!   above (`D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)` or equivalent; `GA` is
//!   accepted for `FA`). No owner in it: the creator's default owner is
//!   used.
//! - `secure_data_dir(data_dir: &Path) -> Result<(), DataDirRefused>`:
//!   creates the folder with that DACL if it is missing, or resets an
//!   existing one and what it holds, or refuses it. Service mode calls it
//!   before logging and the store; console mode never does.
//! - `DataDirRefused`: `Debug`, `Display`, `std::error::Error`. The tests
//!   match its variants with `{ .. }`, so they may be unit, tuple or struct
//!   variants: `ReparsePoint` (`Keitora` or `logs` is a reparse point),
//!   `NotADirectory` (a file has the folder's name) and `Owner` (the folder
//!   is owned by another account). Other variants, such as an I/O failure,
//!   are the developer's choice. Its text includes the data folder's path
//!   and names no account (no SID). Precedence: what a path is (a reparse
//!   point, not a directory) is decided before who owns it.
//!
//! In `keitora_service::store`:
//!
//! - `Distrust`, now public (`Debug`, `PartialEq`, `Display` naming no
//!   account), with the existing `Owner` and `WritableByOthers`, the
//!   existing `ReparsePoint`, and two new variants: `LinkCount` (a store
//!   file has more than one hard link) and `NotAFile` (a store file's name
//!   is a directory). `Owner` also covers a data folder another account
//!   owns.
//! - `check_security(security: &keitora_sys::security::FileSecurity) ->
//!   Result<(), Distrust>`: the pure decision on an owner and a DACL
//!   (today's `file_trust::check`).
//! - `StoreFiles`: `StoreFiles::hold(data_dir: &Path) -> Result<StoreFiles,
//!   Distrust>` opens and keeps a handle on the data folder and on each of
//!   the four store files that exists, without following reparse points and
//!   without `FILE_SHARE_DELETE`, sharing read and write so that SQLite can
//!   open the store meanwhile; it never fails because of who owns a file or
//!   its DACL. `StoreFiles::check(&self) -> Result<(), Distrust>` judges the
//!   held folder and files (from the handles) by the rules above. The
//!   handles close when it is dropped.
//!
//! In `keitora_service::runtime::run`: with `Owner::InteractiveUser`
//! (service mode), store files that fail the check give no engine: every
//! request is answered `internal`, the store is retried as today, the reason
//! is logged at `WARN` or `ERROR` once, and nothing in the folder is read by
//! SQLite or written. With `Owner::User` (console mode) nothing is refused.
//!
//! New `keitora-sys` wrappers (opening a file or folder by handle with
//! `FILE_FLAG_OPEN_REPARSE_POINT`, `GetSecurityInfo` on a file handle,
//! `GetFileInformationByHandle` for the link count, `SetSecurityInfo` or
//! `SetNamedSecurityInfoW`) are the developer's to design: the tests use
//! only the existing `file_security`, `current_process_sid`,
//! `Token::default_owner_sid` and `SecurityDescriptor::from_sddl`.
//!
//! # Administrator rights
//!
//! A folder or file owned by Administrators, which the service trusts, can
//! only be created by an elevated process; the tests that need one check
//! that this process's default owner is Administrators (or `SYSTEM`). If it
//! isn't, they print `skipped <test>` and pass, unless the `CI` environment
//! variable is set: GitHub's Windows runner is elevated (as T-5.2's tests
//! rely on), so there a non-elevated run fails instead. The tests marked
//! *both* run either way: without elevation the files they plant are this
//! user's, which service mode refuses as well. Elevated tests change ACLs
//! with `icacls.exe` and delete their folders when they end.
//!
//! # Criteria covered
//!
//! - **C1 The folder's DACL** (title; decision 2; #14):
//!   `the_data_folder_dacl_is_protected_and_gives_full_control_to_system_and_administrators_only`
//!   (pure),
//!   `a_missing_data_folder_is_created_with_the_protected_dacl_and_its_files_have_no_access_for_users`
//!   (elevated).
//! - **C2 It passes the store's file check** (#177):
//!   `files_the_data_folder_hands_down_pass_the_store_file_check` (pure),
//!   and with real files in
//!   `a_missing_data_folder_is_created_with_the_protected_dacl_and_its_files_have_no_access_for_users`
//!   and
//!   `an_existing_admin_owned_data_folder_is_reset_and_its_files_lose_access_for_users`
//!   (elevated).
//! - **C3 An existing folder is reset**, its store and log files included
//!   (decision 3; roadmap sub-bullet 2, no read access for Users):
//!   `an_existing_admin_owned_data_folder_is_reset_and_its_files_lose_access_for_users`
//!   (elevated).
//! - **C4 A folder it doesn't trust is refused and left unchanged**
//!   (decision 3; #9, #190):
//!   `a_data_folder_owned_by_another_account_is_refused_and_left_unchanged`
//!   (both),
//!   `a_data_folder_that_is_a_junction_is_refused_and_its_target_left_unchanged`
//!   (both), `a_file_in_place_of_the_data_folder_is_refused` (both),
//!   `a_logs_folder_that_is_a_junction_is_refused_and_nothing_is_changed`
//!   (elevated).
//! - **C5 Store files are trusted only as admin-owned regular files with
//!   one link**, in a folder Administrators own (roadmap sub-bullets 1 and
//!   3): `store_files_are_trusted_only_as_admin_owned_regular_files_with_one_link`
//!   (elevated).
//! - **C6 The check is race-free**: what is held can't be deleted, renamed
//!   or swapped, and SQLite still opens the store meanwhile (sub-bullet 3):
//!   `held_store_files_and_their_folder_cant_be_deleted_or_renamed_but_the_store_opens`
//!   (both); reparse points aren't followed (C5's junction and symbolic
//!   link cases).
//! - **C7 Service mode refuses a foreign journal** without playing back its
//!   hot journal, keeps running and answering `internal`, and logs the
//!   reason once, naming no account and no user path (sub-bullet 1; T-2.2
//!   M2 and N3; ADR-0013):
//!   `e2e::service_mode_refuses_a_planted_hot_journal_without_playing_it_back_and_keeps_serving_errors`
//!   (both; elevated, only the journal is foreign).
//! - **C8 The service's own files keep working** (ADR-0019, ADR-0013): a
//!   restored strict session keeps its starter, and a hot journal of the
//!   service's own, left by a crash, is still played back:
//!   `e2e::service_mode_restores_a_strict_session_with_its_starter_from_its_own_files`,
//!   `e2e::service_mode_still_plays_back_its_own_hot_journal_after_a_crash`
//!   (elevated).
//! - **C9 Console mode changes no ACL and refuses nothing** (decision 1):
//!   `e2e::console_mode_changes_no_acl_and_opens_files_service_mode_refuses`
//!   (both).
//!
//! # Not covered by automated tests (review and manual check)
//!
//! - That `service_main` secures the folder before it sets up logging and
//!   opens the store, logs to stderr only when the folder is refused, and
//!   runs the runtime without an engine then: only a service the SCM starts
//!   runs `service_main` (see T-5.2's tests).
//! - That the owner and DACL are read from the held handles
//!   (`GetSecurityInfo`) and not by path: C6 shows the handles are held, C5
//!   that reparse points aren't followed.
//! - A data folder created by the installed service, owned by `SYSTEM`:
//!   tests can't create one; the manual checklist covers it.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_service::data_dir::{DATA_DIR_DACL, DataDirRefused, logs_dir, secure_data_dir};
use keitora_service::store::{DB_FILE_NAME, Distrust, Store, StoreFiles, check_security};
use keitora_service::{error_chain, logging};
use keitora_sys::security::{
    FileSecurity, SecurityDescriptor, Token, current_process_sid, file_security,
};

/// This file's name, for its folders.
const SUITE: &str = "acceptance_t5_3";

/// `SYSTEM`.
const SYSTEM: &str = "S-1-5-18";
/// `BUILTIN\Administrators`.
const ADMINISTRATORS: &str = "S-1-5-32-544";
/// `BUILTIN\Users`.
const USERS: &str = "S-1-5-32-545";
/// A user who isn't this one.
const ANOTHER_USER: &str = "S-1-5-21-1-2-3-1001";

/// `FILE_ALL_ACCESS`, what `FA` means.
const FULL_CONTROL: u32 = 0x001F_01FF;
/// `GENERIC_ALL`, what `GA` means before it is mapped.
const GENERIC_ALL: u32 = 0x1000_0000;
/// `FILE_WRITE_DATA`.
const WRITE_DATA: u32 = 0x0000_0002;

/// `ACCESS_ALLOWED_ACE_TYPE`.
const ACCESS_ALLOWED: u8 = 0x00;
/// `OBJECT_INHERIT_ACE`: files inherit it.
const OBJECT_INHERIT: u8 = 0x01;
/// `CONTAINER_INHERIT_ACE`: subfolders inherit it.
const CONTAINER_INHERIT: u8 = 0x02;
/// `INHERIT_ONLY_ACE`: it doesn't apply to the object itself.
const INHERIT_ONLY: u8 = 0x08;
/// `INHERITED_ACE`: it came from the parent.
const INHERITED: u8 = 0x10;

/// The id of the blocklist the tests store.
const WORK: &str = "work";

// ---------------------------------------------------------------------------
// Folders, elevation and tools
// ---------------------------------------------------------------------------

/// One test's folder, under Cargo's temporary folder for integration
/// tests, deleted when dropped: an elevated test leaves folders only
/// Administrators may delete.
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(test: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(SUITE)
            .join(format!("{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)
            .unwrap_or_else(|error| panic!("creates {}: {error}", root.display()));
        Self { root }
    }

    /// `name` inside it, not created.
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// The folder `name` inside it, created.
    fn folder(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path)
            .unwrap_or_else(|error| panic!("creates {}: {error}", path.display()));
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Whether what this process creates is owned by Administrators (or
/// `SYSTEM`), as from an elevated prompt.
fn is_elevated() -> bool {
    let owner = Token::of_current_process()
        .and_then(|token| token.default_owner_sid())
        .expect("reads this process's default owner");
    owner == ADMINISTRATORS || owner == SYSTEM
}

/// [`is_elevated`]; if not, prints that `test` is skipped, or fails it
/// when the `CI` variable is set, as CI runs these tests elevated.
fn elevated_or_skip(test: &str) -> bool {
    if is_elevated() {
        return true;
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "{test} needs an elevated process (files owned by Administrators); CI must run these \
         tests elevated"
    );
    eprintln!(
        "skipped {test}: it needs an elevated prompt, whose files Administrators own (CI runs it \
         elevated)"
    );
    false
}

/// A program of `System32`.
fn system_tool(name: &str) -> PathBuf {
    Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join("System32")
        .join(name)
}

/// Runs `icacls <path> <args>`, failing the test if it fails.
fn icacls(path: &Path, args: &[&str]) {
    let output = Command::new(system_tool("icacls.exe"))
        .arg(path)
        .args(args)
        .output()
        .expect("runs icacls");
    assert!(
        output.status.success(),
        "test setup: icacls {} {args:?} failed: {}",
        path.display(),
        String::from_utf8_lossy(&output.stdout)
    );
}

/// Gives Users `rights` (in `icacls` syntax) on `path`.
fn grant_users(path: &Path, rights: &str) {
    icacls(path, &["/grant", &format!("*{USERS}:{rights}")]);
}

/// This process's user's SID.
fn own_sid() -> String {
    current_process_sid().expect("reads this process's SID")
}

/// Makes this process's user the owner of `path`, as a standard user who
/// created it would be. An elevated process may name its own user.
fn set_owner_to_this_user(path: &Path) {
    icacls(path, &["/setowner", &format!("*{}", own_sid())]);
}

/// Creates the junction `link` to the folder `target`; a junction needs no
/// privilege, so any standard user can make one.
fn junction(link: &Path, target: &Path) {
    let made = Command::new(system_tool("cmd.exe"))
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

/// The rollback journal's file name.
fn journal_name() -> String {
    format!("{DB_FILE_NAME}-journal")
}

/// A blocklist of one app no one runs.
fn work_list() -> Blocklist {
    let exe = "zq-t5-3-never-run.exe";
    Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::App {
            name: exe.to_owned(),
            ids: AppIdentifiers {
                windows_exe: Some(exe.to_owned()),
                ..AppIdentifiers::default()
            },
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    }
}

/// Creates the store in `data`, holding [`work_list`].
fn store_work_list(data: &Path) {
    let mut store = Store::open(data).expect("test setup: the store opens");
    store
        .put_blocklist(&work_list())
        .expect("test setup: stores a blocklist");
}

// ---------------------------------------------------------------------------
// Reading DACLs
// ---------------------------------------------------------------------------

/// One ACE of a DACL, decoded.
#[derive(Debug)]
struct Ace {
    kind: u8,
    flags: u8,
    mask: u32,
    sid: String,
}

/// The owner and DACL of `path`, read by path.
fn security(path: &Path) -> FileSecurity {
    file_security(path)
        .unwrap_or_else(|error| panic!("reads the security of {}: {error}", path.display()))
}

/// The ACEs of the ACL `dacl`. Only basic ACEs (a mask, then a SID) are
/// expected; any other type shows up in `kind`.
fn aces_of(dacl: &[u8]) -> Vec<Ace> {
    let count = u16::from_le_bytes(
        dacl.get(4..6)
            .expect("an ACL header")
            .try_into()
            .expect("two bytes"),
    );
    let mut rest = dacl.get(8..).expect("an ACL header");
    let mut found = Vec::new();
    for _ in 0..count {
        let size = usize::from(u16::from_le_bytes(
            rest.get(2..4)
                .expect("an ACE header")
                .try_into()
                .expect("two bytes"),
        ));
        let (ace, after) = rest.split_at_checked(size).expect("a whole ACE");
        found.push(Ace {
            kind: ace[0],
            flags: ace[1],
            mask: u32::from_le_bytes(
                ace.get(4..8)
                    .expect("an access mask")
                    .try_into()
                    .expect("four bytes"),
            ),
            sid: sid_text(ace.get(8..).expect("a SID")),
        });
        rest = after;
    }
    found
}

/// The binary SID that starts `bytes`, in text form.
fn sid_text(bytes: &[u8]) -> String {
    let count = usize::from(bytes[1]);
    let mut authority: u64 = 0;
    for &byte in bytes.get(2..8).expect("an identifier authority") {
        authority = authority.checked_shl(8).expect("48 bits") | u64::from(byte);
    }
    let mut text = format!("S-1-{authority}");
    for part in bytes
        .get(8..)
        .expect("sub-authorities")
        .chunks_exact(4)
        .take(count)
    {
        let value = u32::from_le_bytes(part.try_into().expect("four bytes"));
        let _ = write!(text, "-{value}");
    }
    text
}

/// The ACEs of `path`'s DACL; it must have one, not a null DACL.
fn aces_at(path: &Path, what: &str) -> Vec<Ace> {
    let found = security(path);
    aces_of(
        found
            .dacl
            .as_deref()
            .unwrap_or_else(|| panic!("{what} has a DACL, not a null one")),
    )
}

/// Whether `mask` is full control.
fn is_full(mask: u32) -> bool {
    mask == FULL_CONTROL || mask == GENERIC_ALL
}

/// Fails the test unless `path` is owned by `SYSTEM` or Administrators,
/// its DACL names no other account at all (no Users, Authenticated Users,
/// Everyone or user), and `SYSTEM` has full control of it.
fn assert_admin_only(path: &Path, what: &str) {
    let owner = security(path).owner;
    assert!(
        owner == SYSTEM || owner == ADMINISTRATORS,
        "{what} is owned by SYSTEM or Administrators, not {owner}"
    );
    let aces = aces_at(path, what);
    for ace in &aces {
        assert!(
            ace.sid == SYSTEM || ace.sid == ADMINISTRATORS,
            "{what} gives {} no access: only SYSTEM and Administrators are named: {aces:?}",
            ace.sid
        );
    }
    assert!(
        aces.iter().any(|ace| ace.kind == ACCESS_ALLOWED
            && ace.sid == SYSTEM
            && ace.flags & INHERIT_ONLY == 0
            && is_full(ace.mask)),
        "SYSTEM has full control of {what}: {aces:?}"
    );
}

/// Fails the test unless `path` has the data folder's DACL: owned by
/// `SYSTEM` or Administrators, protected (nothing inherited from its
/// parent), and full control for `SYSTEM` and Administrators only, on the
/// folder itself and inherited by its files and subfolders.
fn assert_data_folder_dacl(path: &Path, what: &str) {
    assert_admin_only(path, what);
    let aces = aces_at(path, what);
    assert!(
        aces.iter().all(|ace| ace.flags & INHERITED == 0),
        "{what}'s DACL is protected: it inherits nothing from its parent: {aces:?}"
    );
    assert!(
        aces.iter().all(|ace| ace.kind == ACCESS_ALLOWED),
        "{what}'s DACL only allows: {aces:?}"
    );
    for sid in [SYSTEM, ADMINISTRATORS] {
        assert!(
            aces.iter()
                .any(|ace| ace.sid == sid && ace.flags & INHERIT_ONLY == 0 && is_full(ace.mask)),
            "{sid} has full control of {what}: {aces:?}"
        );
        assert!(
            aces.iter().any(|ace| ace.sid == sid
                && ace.flags & OBJECT_INHERIT != 0
                && ace.flags & CONTAINER_INHERIT != 0
                && is_full(ace.mask)),
            "{sid}'s full control of {what} is inherited by its files and subfolders: {aces:?}"
        );
    }
}

/// The verdict on the store files in `dir`, held as the service holds them.
fn verdict(dir: &Path) -> Result<(), Distrust> {
    StoreFiles::hold(dir).and_then(|files| files.check())
}

/// The folder `name` in `scratch`, secured as the data folder.
fn secured(scratch: &Scratch, name: &str) -> PathBuf {
    let dir = scratch.folder(name);
    secure_data_dir(&dir)
        .unwrap_or_else(|refused| panic!("secures {}: {}", dir.display(), error_chain(&refused)));
    dir
}

/// [`secured`], with a store the service (this elevated process) created.
fn secured_store(scratch: &Scratch, name: &str) -> PathBuf {
    let dir = secured(scratch, name);
    store_work_list(&dir);
    dir
}

/// Fails the test unless `refused`'s text names the data folder `data`,
/// so that an administrator knows which folder to deal with, and no
/// account.
fn assert_refusal_text(refused: &DataDirRefused, data: &Path) {
    let text = error_chain(refused);
    assert!(
        text.contains(&data.display().to_string()),
        "the refusal names the data folder, for the administrator who must deal with it: {text}"
    );
    assert!(
        !text.contains("S-1-"),
        "the refusal names no account: {text}"
    );
}

// ---------------------------------------------------------------------------
// Building DACLs (pure tests)
// ---------------------------------------------------------------------------

/// The protection flags of [`DATA_DIR_DACL`] and its ACEs, each split into
/// its six fields.
fn data_dir_dacl() -> (&'static str, Vec<Vec<&'static str>>) {
    let body = DATA_DIR_DACL
        .strip_prefix("D:")
        .unwrap_or_else(|| panic!("DATA_DIR_DACL is a DACL in SDDL (D:…): {DATA_DIR_DACL}"));
    let (flags, aces) = body
        .split_once('(')
        .unwrap_or_else(|| panic!("DATA_DIR_DACL has ACEs: {DATA_DIR_DACL}"));
    let aces = aces
        .strip_suffix(')')
        .unwrap_or_else(|| panic!("DATA_DIR_DACL ends with an ACE: {DATA_DIR_DACL}"))
        .split(")(")
        .map(|ace| ace.split(';').collect())
        .collect();
    (flags, aces)
}

/// The SID an SDDL ACE names, if it is `SYSTEM` or Administrators.
fn known_sid(trustee: &str) -> Option<&'static str> {
    match trustee {
        "SY" | SYSTEM => Some(SYSTEM),
        "BA" | ADMINISTRATORS => Some(ADMINISTRATORS),
        _ => None,
    }
}

/// The binary form of the NT-authority SID `sid` (`S-1-5-…`).
fn sid_bytes(sid: &str) -> Vec<u8> {
    let subs: Vec<u32> = sid
        .strip_prefix("S-1-5-")
        .expect("an NT-authority SID")
        .split('-')
        .map(|part| part.parse().expect("a sub-authority"))
        .collect();
    let mut bytes = vec![
        1,
        u8::try_from(subs.len()).expect("a few"),
        0,
        0,
        0,
        0,
        0,
        5,
    ];
    for sub in subs {
        bytes.extend_from_slice(&sub.to_le_bytes());
    }
    bytes
}

/// An allowing ACE with `flags`, `mask` and `sid`.
fn ace_bytes(flags: u8, mask: u32, sid: &str) -> Vec<u8> {
    let sid = sid_bytes(sid);
    let size = u16::try_from(sid.len().checked_add(8).expect("small")).expect("small");
    let mut bytes = vec![ACCESS_ALLOWED, flags];
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&mask.to_le_bytes());
    bytes.extend_from_slice(&sid);
    bytes
}

/// An ACL of `aces`.
fn acl_bytes(aces: &[Vec<u8>]) -> Vec<u8> {
    let body = aces.concat();
    let size = u16::try_from(body.len().checked_add(8).expect("small")).expect("small");
    let count = u16::try_from(aces.len()).expect("a few");
    let mut bytes = vec![2, 0];
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&body);
    bytes
}

// ---------------------------------------------------------------------------
// C1, C2 — the folder's DACL, and what it hands down
// ---------------------------------------------------------------------------

#[test]
fn the_data_folder_dacl_is_protected_and_gives_full_control_to_system_and_administrators_only() {
    let (flags, aces) = data_dir_dacl();
    assert!(
        flags.contains('P'),
        "the DACL is protected, so the folder inherits nothing from C:\\ProgramData, such as \
         Users' right to create files (D:P…): {DATA_DIR_DACL}"
    );
    let mut named = Vec::new();
    for ace in &aces {
        assert_eq!(ace.len(), 6, "an SDDL ACE has six fields: {ace:?}");
        assert_eq!(ace[0], "A", "only allowing ACEs: {ace:?}");
        assert!(
            ace[1].contains("OI") && ace[1].contains("CI"),
            "inherited by files and subfolders: {ace:?}"
        );
        assert!(
            !ace[1].contains("IO") && !ace[1].contains("ID"),
            "applies to the folder itself, and isn't inherited: {ace:?}"
        );
        assert!(
            ace[2] == "FA" || ace[2] == "GA" || ace[2].eq_ignore_ascii_case("0x1f01ff"),
            "full control: {ace:?}"
        );
        named.push(known_sid(ace[5]).unwrap_or_else(|| {
            panic!(
                "no access for anyone but SYSTEM and Administrators (no Users, Authenticated \
                 Users or Everyone), found {}: {DATA_DIR_DACL}",
                ace[5]
            )
        }));
    }
    named.sort_unstable();
    named.dedup();
    assert_eq!(
        named,
        [SYSTEM, ADMINISTRATORS],
        "full control for both SYSTEM and Administrators: {DATA_DIR_DACL}"
    );
    SecurityDescriptor::from_sddl(DATA_DIR_DACL).expect("Windows parses DATA_DIR_DACL");
}

#[test]
fn files_the_data_folder_hands_down_pass_the_store_file_check() {
    // What a file created in the folder inherits: each ACE that files
    // inherit, flagged as inherited, its rights mapped to full control.
    let (_, aces) = data_dir_dacl();
    let inherited: Vec<Vec<u8>> = aces
        .iter()
        .filter(|ace| ace[1].contains("OI"))
        .map(|ace| {
            let sid = known_sid(ace[5]).expect("SYSTEM or Administrators (see the test above)");
            ace_bytes(INHERITED, FULL_CONTROL, sid)
        })
        .collect();
    assert!(!inherited.is_empty(), "files inherit something");
    let dacl = acl_bytes(&inherited);
    for owner in [SYSTEM, ADMINISTRATORS] {
        assert_eq!(
            check_security(&FileSecurity {
                owner: owner.to_owned(),
                dacl: Some(dacl.clone()),
            }),
            Ok(()),
            "keitora.db and its journal, created by {owner} in the data folder, are trusted \
             (#177): otherwise every restored session would lose its starter"
        );
    }

    // The same check refuses what it should, so the pass above means
    // something.
    let mut writable = inherited.clone();
    writable.push(ace_bytes(0, WRITE_DATA, USERS));
    assert_eq!(
        check_security(&FileSecurity {
            owner: SYSTEM.to_owned(),
            dacl: Some(acl_bytes(&writable)),
        }),
        Err(Distrust::WritableByOthers)
    );
    assert_eq!(
        check_security(&FileSecurity {
            owner: ANOTHER_USER.to_owned(),
            dacl: Some(dacl),
        }),
        Err(Distrust::Owner)
    );
}

#[test]
fn a_missing_data_folder_is_created_with_the_protected_dacl_and_its_files_have_no_access_for_users()
{
    if !elevated_or_skip(
        "a_missing_data_folder_is_created_with_the_protected_dacl_and_its_files_have_no_access_for_users",
    ) {
        return;
    }
    let scratch = Scratch::new("created");
    let data = scratch.folder("ProgramData").join("Keitora");

    secure_data_dir(&data).expect("secures a missing data folder by creating it");
    assert_data_folder_dacl(&data, "the created data folder");
    secure_data_dir(&data).expect("secures it again, as at every start");
    assert_data_folder_dacl(&data, "the data folder, secured a second time");

    let logs = logs_dir(&data);
    drop(logging::daily_files(&logs).expect("the log folder is usable"));
    assert_admin_only(&logs, "the logs folder");
    let log_files: Vec<PathBuf> = fs::read_dir(&logs)
        .expect("lists the logs")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    assert!(!log_files.is_empty(), "test setup: today's log file exists");
    for file in &log_files {
        assert_admin_only(file, "a log file");
    }

    store_work_list(&data);
    for name in [DB_FILE_NAME.to_owned(), journal_name()] {
        let path = data.join(&name);
        assert_admin_only(&path, &name);
        assert_eq!(
            check_security(&security(&path)),
            Ok(()),
            "{name} passes the store's file check (#177)"
        );
    }
    assert_eq!(
        verdict(&data),
        Ok(()),
        "the service's own store files are trusted"
    );
}

// ---------------------------------------------------------------------------
// C3 — an existing folder is reset
// ---------------------------------------------------------------------------

#[test]
fn an_existing_admin_owned_data_folder_is_reset_and_its_files_lose_access_for_users() {
    if !elevated_or_skip(
        "an_existing_admin_owned_data_folder_is_reset_and_its_files_lose_access_for_users",
    ) {
        return;
    }
    let scratch = Scratch::new("reset");
    let data = scratch.folder("Keitora");
    // What C:\ProgramData hands down to a folder created in it.
    grant_users(&data, "(OI)(CI)(RX)");
    grant_users(&data, "(CI)(WD,AD,WEA,WA)");
    store_work_list(&data);
    let logs = logs_dir(&data);
    drop(logging::daily_files(&logs).expect("the log folder is usable"));
    let log_file = fs::read_dir(&logs)
        .expect("lists the logs")
        .next()
        .expect("test setup: today's log file exists")
        .expect("an entry")
        .path();
    let db = data.join(DB_FILE_NAME);
    let journal = data.join(journal_name());
    assert!(
        aces_at(&db, "keitora.db")
            .iter()
            .any(|ace| ace.sid == USERS),
        "test setup: the database inherits Users' read access, as before T-5.3"
    );

    secure_data_dir(&data).expect("resets an existing data folder Administrators own");

    assert_data_folder_dacl(&data, "the reset data folder");
    for (path, what) in [
        (&logs, "the logs folder"),
        (&log_file, "an existing log file"),
        (&db, "an existing keitora.db"),
        (&journal, "an existing keitora.db-journal"),
    ] {
        assert_admin_only(path, what);
    }
    for path in [&db, &journal] {
        assert_eq!(
            check_security(&security(path)),
            Ok(()),
            "{} is trusted after the reset",
            path.display()
        );
    }
    assert_eq!(verdict(&data), Ok(()), "the reset store files are trusted");
    let store = Store::open(&data).expect("the store still opens");
    assert_eq!(
        store.blocklist(WORK).expect("reads the blocklist"),
        Some(work_list()),
        "resetting the folder keeps the data"
    );
}

// ---------------------------------------------------------------------------
// C4 — a folder it doesn't trust is refused and left unchanged
// ---------------------------------------------------------------------------

#[test]
fn a_data_folder_owned_by_another_account_is_refused_and_left_unchanged() {
    let scratch = Scratch::new("foreign-owner");
    let data = scratch.folder("Keitora");
    let planted = data.join(DB_FILE_NAME);
    fs::write(&planted, b"planted").expect("test setup: plants a file");
    if is_elevated() {
        set_owner_to_this_user(&data);
    }
    let before = security(&data);
    assert_eq!(
        before.owner,
        own_sid(),
        "test setup: this user owns the folder, as after a console run (#190) or a folder a \
         user created before installation (#9)"
    );

    let refused = secure_data_dir(&data).expect_err("a folder another account owns is refused");

    assert!(
        matches!(refused, DataDirRefused::Owner { .. }),
        "{refused:?}"
    );
    assert_refusal_text(&refused, &data);
    assert_eq!(
        security(&data),
        before,
        "the folder's owner and DACL are left as they were: no take-over (#190)"
    );
    assert!(!logs_dir(&data).exists(), "no logs folder is created in it");
    assert_eq!(
        fs::read(&planted).expect("reads the planted file"),
        b"planted",
        "what it holds is left as it was"
    );
}

#[test]
fn a_data_folder_that_is_a_junction_is_refused_and_its_target_left_unchanged() {
    let scratch = Scratch::new("junction");
    let target = scratch.folder("target");
    let data = scratch.path("Keitora");
    junction(&data, &target);
    let before = security(&target);

    let refused = secure_data_dir(&data).expect_err("a junction is refused");

    assert!(
        matches!(refused, DataDirRefused::ReparsePoint { .. }),
        "a reparse point is refused as one, whoever owns it: {refused:?}"
    );
    assert_refusal_text(&refused, &data);
    assert_eq!(
        fs::read_dir(&target).expect("lists the target").count(),
        0,
        "nothing is created where the junction leads"
    );
    assert_eq!(
        security(&target),
        before,
        "the DACL of the folder it leads to is left as it was"
    );
}

#[test]
fn a_file_in_place_of_the_data_folder_is_refused() {
    let scratch = Scratch::new("file");
    let data = scratch.path("Keitora");
    fs::write(&data, b"not a folder").expect("test setup: plants a file");

    let refused = secure_data_dir(&data).expect_err("a file is refused");

    assert!(
        matches!(refused, DataDirRefused::NotADirectory { .. }),
        "{refused:?}"
    );
    assert_refusal_text(&refused, &data);
    assert_eq!(
        fs::read(&data).expect("reads the file"),
        b"not a folder",
        "the file is left as it was"
    );
}

#[test]
fn a_logs_folder_that_is_a_junction_is_refused_and_nothing_is_changed() {
    if !elevated_or_skip("a_logs_folder_that_is_a_junction_is_refused_and_nothing_is_changed") {
        return;
    }
    let scratch = Scratch::new("logs-junction");
    let data = scratch.folder("Keitora");
    // Something a reset would remove, to see that nothing is reset.
    grant_users(&data, "(OI)(CI)(RX)");
    let elsewhere = scratch.folder("elsewhere");
    junction(&logs_dir(&data), &elsewhere);
    let before = security(&data);
    let before_elsewhere = security(&elsewhere);

    let refused = secure_data_dir(&data).expect_err("a logs folder that is a junction is refused");

    assert!(
        matches!(refused, DataDirRefused::ReparsePoint { .. }),
        "{refused:?}"
    );
    assert_refusal_text(&refused, &data);
    assert_eq!(
        security(&data),
        before,
        "the data folder is left as it was, Users' access included"
    );
    assert_eq!(
        fs::read_dir(&elsewhere).expect("lists the target").count(),
        0,
        "nothing is created where the junction leads"
    );
    assert_eq!(security(&elsewhere), before_elsewhere);
}

// ---------------------------------------------------------------------------
// C5 — the store's files
// ---------------------------------------------------------------------------

#[test]
fn store_files_are_trusted_only_as_admin_owned_regular_files_with_one_link() {
    if !elevated_or_skip("store_files_are_trusted_only_as_admin_owned_regular_files_with_one_link")
    {
        return;
    }
    let scratch = Scratch::new("store-files");

    let dir = secured(&scratch, "empty");
    assert_eq!(
        verdict(&dir),
        Ok(()),
        "a secured data folder with no store yet, as at the first start"
    );

    let dir = secured_store(&scratch, "own-files");
    assert_eq!(
        verdict(&dir),
        Ok(()),
        "the service's own keitora.db and journal"
    );

    let dir = secured_store(&scratch, "hard-link");
    fs::hard_link(
        dir.join(DB_FILE_NAME),
        scratch.path("second-name-of-keitora.db"),
    )
    .expect("test setup: a hard link");
    assert_eq!(
        verdict(&dir),
        Err(Distrust::LinkCount),
        "a keitora.db with a second hard link, through which it can be changed elsewhere"
    );

    let dir = secured(&scratch, "junction-db");
    junction(
        &dir.join(DB_FILE_NAME),
        &secured(&scratch, "junction-target"),
    );
    assert_eq!(
        verdict(&dir),
        Err(Distrust::ReparsePoint),
        "a keitora.db that is a junction, judged as itself, never by what it leads to"
    );

    let dir = secured_store(&scratch, "symlink-wal");
    let trusted_target = secured(&scratch, "symlink-target").join("trusted.bin");
    fs::write(&trusted_target, b"").expect("test setup: a file the check would trust");
    std::os::windows::fs::symlink_file(&trusted_target, dir.join(format!("{DB_FILE_NAME}-wal")))
        .expect("test setup: an elevated process may create symbolic links");
    assert_eq!(
        verdict(&dir),
        Err(Distrust::ReparsePoint),
        "a keitora.db-wal that is a symbolic link, even to a file the check would trust"
    );

    let dir = secured_store(&scratch, "directory-shm");
    fs::create_dir(dir.join(format!("{DB_FILE_NAME}-shm"))).expect("test setup: a folder");
    assert_eq!(
        verdict(&dir),
        Err(Distrust::NotAFile),
        "a keitora.db-shm that is a folder"
    );

    let dir = secured_store(&scratch, "writable-journal");
    grant_users(&dir.join(journal_name()), "(W)");
    assert_eq!(
        verdict(&dir),
        Err(Distrust::WritableByOthers),
        "a journal Users may write: a planted hot journal would be played back by SYSTEM"
    );

    let dir = secured_store(&scratch, "user-journal");
    set_owner_to_this_user(&dir.join(journal_name()));
    assert_eq!(
        verdict(&dir),
        Err(Distrust::Owner),
        "a journal a user owns, who can change its DACL"
    );

    let dir = secured_store(&scratch, "user-folder");
    set_owner_to_this_user(&dir);
    assert_eq!(
        verdict(&dir),
        Err(Distrust::Owner),
        "a data folder a user owns, who can change its DACL (#9, #190)"
    );

    for reason in [
        Distrust::LinkCount,
        Distrust::ReparsePoint,
        Distrust::NotAFile,
        Distrust::WritableByOthers,
        Distrust::Owner,
    ] {
        let text = reason.to_string();
        assert!(
            !text.is_empty() && !text.contains("S-1-"),
            "{reason:?} says why, naming no account: {text}"
        );
    }
}

// ---------------------------------------------------------------------------
// C6 — the hold
// ---------------------------------------------------------------------------

#[test]
fn held_store_files_and_their_folder_cant_be_deleted_or_renamed_but_the_store_opens() {
    let scratch = Scratch::new("held");

    let empty = scratch.folder("empty");
    let files = StoreFiles::hold(&empty).expect("holds an empty data folder");
    assert!(
        fs::rename(&empty, scratch.path("swapped")).is_err(),
        "the held data folder can't be renamed, so no junction can take its place between the \
         check and the store's open"
    );
    drop(files);
    fs::rename(&empty, scratch.path("swapped"))
        .expect("once released, the folder can be renamed: the hold was what kept it");

    let data = scratch.folder("Keitora");
    store_work_list(&data);
    let db = data.join(DB_FILE_NAME);
    let journal = data.join(journal_name());
    let files = StoreFiles::hold(&data).expect("holds a store's files, whoever owns them");
    assert!(
        fs::remove_file(&db).is_err(),
        "a held keitora.db can't be deleted"
    );
    assert!(
        fs::rename(&db, scratch.path("moved.db")).is_err(),
        "a held keitora.db can't be renamed, so no other file can take its name"
    );
    assert!(
        fs::rename(&journal, scratch.path("moved-journal")).is_err(),
        "a held journal can't be swapped for another file between the check and the open"
    );
    let store = Store::open(&data).expect("the store opens while its files are held");
    assert_eq!(
        store.blocklist(WORK).expect("reads the blocklist"),
        Some(work_list())
    );
    drop(store);
    drop(files);
    fs::rename(&journal, scratch.path("moved-journal"))
        .expect("once released, the journal can be moved: the hold was what kept it");
}

// ---------------------------------------------------------------------------
// C7, C8, C9 — the running service
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
mod e2e {
    use std::fmt::{self, Write as _};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_ipc::{Event, LockReason, Phase, ProtocolError, Request, Response};
    use keitora_service::clock::SystemClock;
    use keitora_service::data_dir::{logs_dir, secure_data_dir};
    use keitora_service::engine::{EventSink, ServiceEngine};
    use keitora_service::extension::ExtensionSettings;
    use keitora_service::monitor::Owner;
    use keitora_service::pipe::{ClientIdentity, RequestHandler as _};
    use keitora_service::policies::PolicyRoot;
    use keitora_service::runtime::{self, StopReason};
    use keitora_service::store::{DB_FILE_NAME, Store};
    use rusqlite::Connection;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event as LogRecord, Level, Metadata, Subscriber};

    use super::{
        INHERITED, SUITE, Scratch, WORK, aces_at, elevated_or_skip, grant_users, is_elevated,
        journal_name, own_sid, security, store_work_list, system_tool,
    };
    use crate::harness::{self, Client, ConsoleService, Sandbox, WAIT};

    /// The key, under `HKEY_CURRENT_USER`, the in-process runtime gets as
    /// the root of the browser policies: never a browser's real policies.
    const POLICY_SUBKEY: &str = r"Software\Keitora-tests\acceptance_t5_3";

    /// The starter of the stored strict session: a user who doesn't exist,
    /// so the process monitor never ends anything for it.
    const STARTER: &str = "S-1-5-21-1-2-3-1001";

    /// What a rollback journal starts with.
    const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

    /// What the runtime's thread logged: each record's level and text.
    type Records = Arc<Mutex<Vec<(Level, String)>>>;

    /// A subscriber that keeps every record.
    struct Recorder(Records);

    impl Subscriber for Recorder {
        fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _span: &Id, _values: &Record<'_>) {}

        fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

        fn event(&self, record: &LogRecord<'_>) {
            let mut text = String::new();
            record.record(&mut Text(&mut text));
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((*record.metadata().level(), text));
        }

        fn enter(&self, _span: &Id) {}

        fn exit(&self, _span: &Id) {}
    }

    /// Writes a record's fields as text.
    struct Text<'a>(&'a mut String);

    impl Visit for Text<'_> {
        fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
            let _ = write!(self.0, "{}={value:?} ", field.name());
        }
    }

    /// `runtime::run` in this process, on a thread whose records are kept,
    /// as `service_main` (with `Owner::InteractiveUser`) or console mode
    /// (with `Owner::User`) runs it. Stopped when dropped.
    struct InProcess {
        stop: Sender<StopReason>,
        thread: Option<JoinHandle<StopReason>>,
        records: Records,
    }

    impl InProcess {
        /// Runs the runtime on `data` for `owner`, once nothing else serves
        /// the pipe.
        fn start(data: &Path, owner: Owner) -> Self {
            harness::block_on(harness::wait_until_the_pipe_is_free());
            let records = Records::default();
            let recorder = Recorder(Arc::clone(&records));
            let policies = PolicyRoot::current_user(POLICY_SUBKEY).expect("a valid test subkey");
            let data = data.to_path_buf();
            let (stop, stop_requests) = mpsc::channel();
            let thread = thread::Builder::new()
                .name("t5_3 runtime".to_owned())
                .spawn(move || {
                    tracing::subscriber::with_default(recorder, || {
                        runtime::run(
                            &stop_requests,
                            Some(data.as_path()),
                            Some(owner),
                            &ExtensionSettings::default(),
                            &policies,
                        )
                    })
                })
                .expect("starts the runtime's thread");
            Self {
                stop,
                thread: Some(thread),
                records,
            }
        }

        /// How many records at `WARN` or `ERROR` it logged so far.
        fn warnings(&self) -> usize {
            self.records
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .filter(|(level, _)| *level == Level::WARN || *level == Level::ERROR)
                .count()
        }

        /// The text of every record so far.
        fn texts(&self) -> Vec<String> {
            self.records
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .map(|(level, text)| format!("{level} {text}"))
                .collect()
        }

        /// Fails the test if the runtime's thread has ended: nothing asked
        /// it to stop.
        fn assert_running(&self, what: &str) {
            assert!(
                self.thread
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished()),
                "{what}: the service stopped running; it must keep running and answer errors"
            );
        }

        /// Asks it to stop, as the SCM does, and returns why it stopped.
        fn stop(mut self) -> StopReason {
            let _ = self.stop.send(StopReason::ServiceControl);
            self.thread
                .take()
                .expect("not stopped yet")
                .join()
                .unwrap_or_else(|_| panic!("runtime::run panicked"))
        }
    }

    impl Drop for InProcess {
        fn drop(&mut self) {
            let _ = self.stop.send(StopReason::ServiceControl);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            delete_policy_root();
        }
    }

    /// Deletes the test's policy root, if anything created it.
    fn delete_policy_root() {
        let _ = Command::new(system_tool("reg.exe"))
            .args([
                "delete",
                &format!(r"HKEY_CURRENT_USER\{POLICY_SUBKEY}"),
                "/f",
            ])
            .output();
    }

    /// Publishes events nowhere.
    #[derive(Debug)]
    struct NoEvents;

    impl EventSink for NoEvents {
        fn publish(&self, _event: Event) {}
    }

    /// The `internal` error, all the service answers without its engine.
    fn internal() -> Response {
        Response::Error {
            error: ProtocolError::Internal,
        }
    }

    /// Asks the service `GetState` on a new connection.
    fn get_state() -> Response {
        harness::block_on(async {
            let mut client = Client::connect().await;
            client.call(Request::GetState).await
        })
    }

    /// Leaves in `data` what a crash during a write leaves: a database with
    /// pages of an unfinished transaction, and the hot journal that SQLite
    /// plays back at the next read to undo them. The transaction creates a
    /// table, so a database whose journal isn't played back fails the
    /// store's schema check.
    fn plant_hot_journal(data: &Path) {
        let db = data.join(DB_FILE_NAME);
        let journal = data.join(journal_name());
        let committed = fs::read(&db).expect("test setup: reads the database");
        let connection = Connection::open(&db).expect("test setup: opens the database");
        // A small cache makes SQLite write pages into the database before
        // the commit, after it has synced the journal and its header.
        connection
            .execute_batch(
                "PRAGMA synchronous = FULL;
                 PRAGMA cache_size = 10;
                 BEGIN IMMEDIATE;
                 CREATE TABLE zq_interrupted (x BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)
                 INSERT INTO zq_interrupted SELECT randomblob(3000) FROM n;",
            )
            .expect("test setup: writes an unfinished transaction");
        let interrupted = fs::read(&db).expect("test setup: reads the database");
        let hot = fs::read(&journal).expect("test setup: reads the journal");
        connection
            .execute_batch("ROLLBACK;")
            .expect("test setup: rolls back");
        drop(connection);
        assert!(
            interrupted != committed,
            "test setup: the unfinished transaction wrote pages into the database"
        );
        assert_eq!(
            hot.get(..8),
            Some(&JOURNAL_MAGIC[..]),
            "test setup: a rollback journal"
        );
        let pages = u32::from_be_bytes(
            hot.get(8..12)
                .expect("a journal header")
                .try_into()
                .expect("four bytes"),
        );
        assert!(
            pages > 0,
            "test setup: the journal's header counts its pages, so SQLite plays it back"
        );
        fs::write(&db, &interrupted).expect("test setup: leaves the unfinished database");
        fs::write(&journal, &hot).expect("test setup: leaves the hot journal");
    }

    /// Stores, in `data`, a strict session that [`STARTER`] started, with
    /// the service's real clock, as the service would before a restart.
    fn store_a_strict_session(data: &Path) {
        store_work_list(data);
        let engine = ServiceEngine::new(
            Store::open(data).expect("test setup: the store opens"),
            Arc::new(SystemClock::new()),
            Arc::new(NoEvents),
        )
        .expect("test setup: the engine starts");
        let started = engine.handle_from(
            Some(&ClientIdentity {
                sid: STARTER.to_owned(),
                session_id: 1,
            }),
            Request::StartSession {
                blocklist_id: WORK.to_owned(),
                preset: PomodoroPreset::default(),
                lock: LockKind::UntilTimerEnds,
            },
        );
        assert_eq!(
            started,
            Response::Ok,
            "test setup: the strict session starts"
        );
        engine.checkpoint();
        drop(engine);
        assert_eq!(
            stored_starter(data).as_deref(),
            Some(STARTER),
            "test setup: the snapshot names its starter"
        );
    }

    /// The starter the snapshot stored in `data` names.
    fn stored_starter(data: &Path) -> Option<String> {
        Store::open(data)
            .expect("the store opens")
            .load_bound_snapshot()
            .expect("the snapshot reads")
            .expect("a snapshot is stored")
            .owner
            .map(|owner| owner.sid)
    }

    // -----------------------------------------------------------------------
    // C7 — service mode refuses a foreign journal
    // -----------------------------------------------------------------------

    #[test]
    fn service_mode_refuses_a_planted_hot_journal_without_playing_it_back_and_keeps_serving_errors()
    {
        let _one = harness::one_at_a_time();
        let scratch = Scratch::new("planted-journal");
        let data = scratch.folder("Keitora");
        let elevated = is_elevated();
        if elevated {
            // The folder and the database are the service's own; only the
            // journal is foreign.
            secure_data_dir(&data).expect("secures the data folder");
        }
        store_work_list(&data);
        plant_hot_journal(&data);
        let db = data.join(DB_FILE_NAME);
        let journal = data.join(journal_name());
        if elevated {
            // As a journal planted before the database existed, kept open
            // by its planter: Users can write it.
            grant_users(&journal, "(W)");
        }
        let db_before = fs::read(&db).expect("reads the database");
        let journal_before = fs::read(&journal).expect("reads the journal");

        let run = InProcess::start(&data, Owner::InteractiveUser);
        let started = Instant::now();
        assert_eq!(
            get_state(),
            internal(),
            "no engine on store files it doesn't trust"
        );
        let logged = run.warnings();
        assert!(
            logged >= 1,
            "the reason is logged at WARN or ERROR: {:?}",
            run.texts()
        );
        // The store is retried after 1 s, then 2 s: three attempts.
        while started.elapsed() < Duration::from_secs(5) {
            run.assert_running("while its store files are refused");
            assert_eq!(get_state(), internal(), "still no engine on a retry");
            thread::sleep(Duration::from_millis(500));
        }
        assert_eq!(
            run.warnings(),
            logged,
            "the reason is logged once, not at every retry: {:?}",
            run.texts()
        );
        let texts = run.texts();
        assert_eq!(run.stop(), StopReason::ServiceControl);

        assert!(
            fs::read(&db).expect("reads the database") == db_before,
            "the database wasn't written: the planted hot journal wasn't played back"
        );
        assert!(
            fs::read(&journal).expect("reads the journal") == journal_before,
            "the planted journal was neither played back nor kept as the store's journal"
        );
        let sid = own_sid();
        let place = data.display().to_string();
        for text in &texts {
            assert!(
                !text.contains(&sid) && !text.contains("S-1-5-21-"),
                "no account is named: {text}"
            );
            assert!(
                !text.contains(&place),
                "no path of the user's data is logged: {text}"
            );
        }
    }

    // -----------------------------------------------------------------------
    // C8 — the service's own files keep working
    // -----------------------------------------------------------------------

    #[test]
    fn service_mode_restores_a_strict_session_with_its_starter_from_its_own_files() {
        if !elevated_or_skip(
            "service_mode_restores_a_strict_session_with_its_starter_from_its_own_files",
        ) {
            return;
        }
        let _one = harness::one_at_a_time();
        let scratch = Scratch::new("restore-starter");
        let data = scratch.folder("Keitora");
        secure_data_dir(&data).expect("secures the data folder");
        store_a_strict_session(&data);

        let run = InProcess::start(&data, Owner::InteractiveUser);
        let state = harness::block_on(harness::wait_for_engine(WAIT));
        assert_eq!(state.phase, Phase::Focus, "the strict session is restored");
        let stop = harness::block_on(async {
            let mut client = Client::connect().await;
            client.call(Request::StopSession { text: None }).await
        });
        assert_eq!(
            stop,
            Response::Error {
                error: ProtocolError::StrictSessionLocked {
                    reason: LockReason::UntilTimerEnds
                }
            },
            "it keeps its lock"
        );
        // A restored session whose starter isn't trusted is saved without
        // it by its first tick; let a few ticks pass.
        thread::sleep(Duration::from_secs(3));
        assert_eq!(run.stop(), StopReason::ServiceControl);

        assert_eq!(
            stored_starter(&data).as_deref(),
            Some(STARTER),
            "files only SYSTEM and Administrators can write keep the restored session's starter \
             (ADR-0019), so the installed service enforces it after a restart"
        );
    }

    #[test]
    fn service_mode_still_plays_back_its_own_hot_journal_after_a_crash() {
        if !elevated_or_skip("service_mode_still_plays_back_its_own_hot_journal_after_a_crash") {
            return;
        }
        let _one = harness::one_at_a_time();
        let scratch = Scratch::new("own-hot-journal");
        let data = scratch.folder("Keitora");
        secure_data_dir(&data).expect("secures the data folder");
        store_work_list(&data);
        plant_hot_journal(&data);

        let run = InProcess::start(&data, Owner::InteractiveUser);
        // The engine starts only if the journal was played back: the
        // unfinished transaction's table would fail the schema check.
        let _state = harness::block_on(harness::wait_for_engine(WAIT));
        assert_eq!(run.stop(), StopReason::ServiceControl);

        let store = Store::open(&data).expect("the store opens");
        assert!(
            store
                .blocklist(WORK)
                .expect("reads the blocklist")
                .is_some(),
            "what was committed before the crash is kept"
        );
    }

    // -----------------------------------------------------------------------
    // C9 — console mode changes no ACL and refuses nothing
    // -----------------------------------------------------------------------

    #[test]
    fn console_mode_changes_no_acl_and_opens_files_service_mode_refuses() {
        let _one = harness::one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "console");
        let data: PathBuf = sandbox.data();
        store_work_list(&data);
        plant_hot_journal(&data);
        if is_elevated() {
            grant_users(&data.join(journal_name()), "(W)");
        }
        let before = security(&data);

        let service = harness::block_on(ConsoleService::start(&sandbox));
        // Console mode refuses no store file: its engine starts, having
        // played back the journal.
        let _state = harness::block_on(harness::wait_for_engine(WAIT));
        let _stderr = service.stop();

        assert_eq!(
            security(&data),
            before,
            "console mode leaves its data folder's owner and DACL as they were"
        );
        let logs = logs_dir(&data);
        assert!(
            aces_at(&logs, "the console's logs folder")
                .iter()
                .any(|ace| ace.flags & INHERITED != 0),
            "console mode doesn't secure its logs folder either: it still inherits"
        );
    }
}
