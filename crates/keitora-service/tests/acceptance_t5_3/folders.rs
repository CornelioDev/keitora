// SPDX-License-Identifier: MIT OR Apache-2.0

//! Folders for tests of the service's data folder: a test's own folder,
//! junctions, owners, elevation, and what a file's owner and DACL say.
//!
//! T-5.3 wrote it; T-6.1 uses it too. A test file includes it with
//! `#[path = "acceptance_t5_3/folders.rs"] mod folders;` after
//! `#![cfg(test)]`, and silences `dead_code` there if it uses only part of
//! it. It is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_service::store::Store;
use keitora_sys::security::{FileSecurity, Token, current_process_sid, file_security};

/// `SYSTEM`.
pub(crate) const SYSTEM: &str = "S-1-5-18";
/// `BUILTIN\Administrators`.
pub(crate) const ADMINISTRATORS: &str = "S-1-5-32-544";
/// `BUILTIN\Users`.
pub(crate) const USERS: &str = "S-1-5-32-545";

/// `FILE_ALL_ACCESS`, what `FA` means.
pub(crate) const FULL_CONTROL: u32 = 0x001F_01FF;
/// `GENERIC_ALL`, what `GA` means before it is mapped.
pub(crate) const GENERIC_ALL: u32 = 0x1000_0000;

/// `ACCESS_ALLOWED_ACE_TYPE`.
pub(crate) const ACCESS_ALLOWED: u8 = 0x00;
/// `OBJECT_INHERIT_ACE`: files inherit it.
pub(crate) const OBJECT_INHERIT: u8 = 0x01;
/// `CONTAINER_INHERIT_ACE`: subfolders inherit it.
pub(crate) const CONTAINER_INHERIT: u8 = 0x02;
/// `INHERIT_ONLY_ACE`: it doesn't apply to the object itself.
pub(crate) const INHERIT_ONLY: u8 = 0x08;
/// `INHERITED_ACE`: it came from the parent.
pub(crate) const INHERITED: u8 = 0x10;

/// The id of the blocklist the tests store.
pub(crate) const WORK: &str = "work";

// ---------------------------------------------------------------------------
// Folders, elevation and tools
// ---------------------------------------------------------------------------

/// One test's folder, under Cargo's temporary folder for integration
/// tests, deleted when dropped: an elevated test leaves folders only
/// Administrators may delete.
pub(crate) struct Scratch {
    root: PathBuf,
}

impl Scratch {
    /// The folder of `test`, one of the test file `suite`'s.
    pub(crate) fn new(suite: &str, test: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(suite)
            .join(format!("{test}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)
            .unwrap_or_else(|error| panic!("creates {}: {error}", root.display()));
        Self { root }
    }

    /// `name` inside it, not created.
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// The folder `name` inside it, created.
    pub(crate) fn folder(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path)
            .unwrap_or_else(|error| panic!("creates {}: {error}", path.display()));
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.root).is_ok() {
            return;
        }
        // A folder with the data folder's DACL, made by a process that isn't
        // elevated, is one its owner can't list until the DACL is reset.
        let _ = Command::new(system_tool("icacls.exe"))
            .arg(&self.root)
            .args(["/reset", "/T", "/L", "/C", "/Q"])
            .output();
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Whether what this process creates is owned by Administrators (or
/// `SYSTEM`), as from an elevated prompt.
pub(crate) fn is_elevated() -> bool {
    let owner = Token::of_current_process()
        .and_then(|token| token.default_owner_sid())
        .expect("reads this process's default owner");
    owner == ADMINISTRATORS || owner == SYSTEM
}

/// [`is_elevated`]; if not, prints that `test` is skipped, or fails it
/// when the `CI` variable is set, as CI runs these tests elevated.
pub(crate) fn elevated_or_skip(test: &str) -> bool {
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
pub(crate) fn system_tool(name: &str) -> PathBuf {
    Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot is set"))
        .join("System32")
        .join(name)
}

/// Runs `icacls <path> <args>`, failing the test if it fails.
pub(crate) fn icacls(path: &Path, args: &[&str]) {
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
pub(crate) fn grant_users(path: &Path, rights: &str) {
    icacls(path, &["/grant", &format!("*{USERS}:{rights}")]);
}

/// This process's user's SID.
pub(crate) fn own_sid() -> String {
    current_process_sid().expect("reads this process's SID")
}

/// Makes this process's user the owner of `path`, as a standard user who
/// created it would be. An elevated process may name its own user.
pub(crate) fn set_owner_to_this_user(path: &Path) {
    icacls(path, &["/setowner", &format!("*{}", own_sid())]);
}

/// Creates the junction `link` to the folder `target`; a junction needs no
/// privilege, so any standard user can make one.
pub(crate) fn junction(link: &Path, target: &Path) {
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

/// A blocklist of one app no one runs.
pub(crate) fn work_list() -> Blocklist {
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
pub(crate) fn store_work_list(data: &Path) {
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
pub(crate) struct Ace {
    pub(crate) kind: u8,
    pub(crate) flags: u8,
    pub(crate) mask: u32,
    pub(crate) sid: String,
}

/// The owner and DACL of `path`, read by path.
pub(crate) fn security(path: &Path) -> FileSecurity {
    file_security(path)
        .unwrap_or_else(|error| panic!("reads the security of {}: {error}", path.display()))
}

/// The ACEs of the ACL `dacl`. Only basic ACEs (a mask, then a SID) are
/// expected; any other type shows up in `kind`.
pub(crate) fn aces_of(dacl: &[u8]) -> Vec<Ace> {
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
pub(crate) fn sid_text(bytes: &[u8]) -> String {
    let count = usize::from(bytes[1]);
    let mut authority: u64 = 0;
    for &byte in bytes.get(2..8).expect("an identifier authority") {
        authority = authority.checked_shl(8).expect("48 bits") | u64::from(byte);
    }
    let mut text = format!("S-1-{authority}");
    for part in bytes
        .get(8..)
        .expect("sub-authorities")
        .as_chunks::<4>()
        .0
        .iter()
        .take(count)
    {
        let value = u32::from_le_bytes(*part);
        let _ = write!(text, "-{value}");
    }
    text
}

/// The ACEs of `path`'s DACL; it must have one, not a null DACL.
pub(crate) fn aces_at(path: &Path, what: &str) -> Vec<Ace> {
    let found = security(path);
    aces_of(
        found
            .dacl
            .as_deref()
            .unwrap_or_else(|| panic!("{what} has a DACL, not a null one")),
    )
}

/// Whether `mask` is full control.
pub(crate) fn is_full(mask: u32) -> bool {
    mask == FULL_CONTROL || mask == GENERIC_ALL
}

/// Fails the test unless `path` is owned by `SYSTEM` or Administrators,
/// its DACL names no other account at all (no Users, Authenticated Users,
/// Everyone or user), and `SYSTEM` has full control of it.
pub(crate) fn assert_admin_only(path: &Path, what: &str) {
    let owner = security(path).owner;
    assert!(
        owner == SYSTEM || owner == ADMINISTRATORS,
        "{what} is owned by SYSTEM or Administrators, not {owner}"
    );
    assert_names_only_admins(path, what);
}

/// Fails the test unless `path`'s DACL names no account but `SYSTEM` and
/// Administrators, and gives `SYSTEM` full control, whoever owns it.
pub(crate) fn assert_names_only_admins(path: &Path, what: &str) {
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
pub(crate) fn assert_data_folder_dacl(path: &Path, what: &str) {
    assert_admin_only(path, what);
    assert_protected_dacl(path, what);
}

/// The DACL part of [`assert_data_folder_dacl`], for a process that isn't
/// elevated, whose folders its own user owns.
pub(crate) fn assert_protected_dacl(path: &Path, what: &str) {
    assert_names_only_admins(path, what);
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
