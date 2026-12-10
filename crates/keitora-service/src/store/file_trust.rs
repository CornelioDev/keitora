// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether the store's files can only have been written by `SYSTEM` or
//! Administrators: the condition for trusting the starter's SID a restored
//! session names (ADR-0019).
//!
//! Until T-5.3 restricts the data folder, any standard user can plant
//! `keitora.db` or its journal and write a snapshot that names another
//! user's SID; the service, as `SYSTEM`, would then end that user's
//! programs. So a stored starter is trusted only if both files are owned by
//! `SYSTEM` or Administrators and their DACLs give no other account a right
//! that changes them, and neither they nor the data folder is a reparse
//! point. The service checks before it opens the store, as opening plays
//! back and deletes a hot journal a user could have planted, and again
//! after, as opening creates the files. This is the part of T-5.3's file
//! check that T-2.7 needs: it reads each file by its path, so a file
//! swapped between the check and the open isn't caught, and link counts and
//! the folder's own owner and DACL aren't checked; T-5.3 holds a handle
//! across the check and the open.
//!
//! The decision is pure ([`check`]): it reads the owner's SID and the DACL's
//! bytes, as `keitora_sys::security::file_security` returns them, so it is
//! tested without real files.

use std::fmt;
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt as _;
use std::path::Path;

use keitora_sys::security::{FileSecurity, file_security};

use super::DB_FILE_NAME;

/// `FILE_ATTRIBUTE_REPARSE_POINT`: a symbolic link, a junction or another
/// reparse point.
const REPARSE_POINT: u32 = 0x400;

/// `SYSTEM`.
const SYSTEM: &str = "S-1-5-18";

/// `BUILTIN\Administrators`.
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// The accounts that may own and write a trusted file.
const ADMIN_ACCOUNTS: [&str; 2] = [SYSTEM, ADMINISTRATORS];

/// Every access right that changes a file, its attributes, its security or
/// whether it exists: `FILE_WRITE_DATA`, `FILE_APPEND_DATA`,
/// `FILE_WRITE_EA`, `FILE_WRITE_ATTRIBUTES`, `DELETE`, `WRITE_DAC`,
/// `WRITE_OWNER`, `MAXIMUM_ALLOWED`, `GENERIC_ALL` and `GENERIC_WRITE`.
const WRITE_RIGHTS: u32 = 0x0000_0002
    | 0x0000_0004
    | 0x0000_0010
    | 0x0000_0100
    | 0x0001_0000
    | 0x0004_0000
    | 0x0008_0000
    | 0x0200_0000
    | 0x1000_0000
    | 0x4000_0000;

/// `ACCESS_ALLOWED_ACE_TYPE`.
const ACCESS_ALLOWED: u8 = 0x0;
/// `ACCESS_ALLOWED_CALLBACK_ACE_TYPE`: an allowing ACE laid out like
/// `ACCESS_ALLOWED_ACE_TYPE`, with application data after the SID.
const ACCESS_ALLOWED_CALLBACK: u8 = 0x9;
/// The ACE types that only deny: `ACCESS_DENIED_ACE_TYPE`,
/// `ACCESS_DENIED_OBJECT_ACE_TYPE`, `ACCESS_DENIED_CALLBACK_ACE_TYPE` and
/// `ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE`. A deny never makes a file
/// writable.
const DENYING: [u8; 4] = [0x1, 0x6, 0xA, 0xC];

/// `INHERIT_ONLY_ACE`: the ACE doesn't apply to the file itself.
const INHERIT_ONLY: u8 = 0x08;

/// The size of an `ACL` header.
const ACL_HEADER_LEN: usize = 8;
/// The size of an `ACE_HEADER`.
const ACE_HEADER_LEN: usize = 4;

/// Why a file isn't trusted. It names no account, so it can be logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Distrust {
    /// Its owner isn't `SYSTEM` or Administrators.
    Owner,
    /// It has a null DACL, which lets everyone write it.
    NullDacl,
    /// Its DACL couldn't be decoded.
    MalformedDacl,
    /// Its DACL has an allowing ACE of a type this check doesn't decode.
    UnknownAce,
    /// Its DACL lets another account change it.
    WritableByOthers,
    /// It, or the data folder, is a reparse point, such as a symbolic link
    /// or a junction, which can lead to a file the check didn't read.
    ReparsePoint,
    /// Its security, or whether it exists, couldn't be read. The only
    /// reason that may not last: see [`Distrust::is_definite`].
    Unreadable,
}

impl Distrust {
    /// Whether the files are known to be untrusted, rather than unread: every
    /// reason but [`Distrust::Unreadable`], which a later attempt may not
    /// meet.
    pub(crate) fn is_definite(self) -> bool {
        self != Self::Unreadable
    }
}

impl fmt::Display for Distrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Owner => "a store file isn't owned by SYSTEM or Administrators",
            Self::NullDacl => "a store file has no DACL, so everyone can write it",
            Self::MalformedDacl => "a store file's DACL can't be decoded",
            Self::UnknownAce => "a store file's DACL has an access entry the check doesn't know",
            Self::WritableByOthers => "a store file can be written by other accounts",
            Self::ReparsePoint => "the data folder or a store file is a reparse point",
            Self::Unreadable => "a store file's owner and DACL can't be read",
        })
    }
}

/// When the store's files are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Before the store is opened: the data folder and the database may not
    /// exist yet, as on the first start.
    BeforeOpen,
    /// After it is opened: the database must exist.
    AfterOpen,
}

/// Checks the data folder `data_dir`, its database and the database's
/// rollback journal: `Ok` only if neither is a reparse point and each file
/// that exists is owned by `SYSTEM` or Administrators and no other account
/// may change it. Missing files pass, but for the database at
/// [`Stage::AfterOpen`].
///
/// # Errors
///
/// The first [`Distrust`] found; [`Distrust::Unreadable`] if whether a
/// file exists, or its security, can't be read, or if the database is
/// missing after the store was opened.
pub(crate) fn check_store_files(data_dir: &Path, stage: Stage) -> Result<(), Distrust> {
    let opened = stage == Stage::AfterOpen;
    if !exists_as_itself(data_dir, opened)? {
        return Ok(());
    }
    check_file(&data_dir.join(DB_FILE_NAME), opened)?;
    check_file(&data_dir.join(format!("{DB_FILE_NAME}-journal")), false)
}

/// Whether `path` exists, read without following a reparse point; a missing
/// one is an error only if it is `required`.
///
/// # Errors
///
/// [`Distrust::ReparsePoint`] if it is one, [`Distrust::Unreadable`] if it
/// can't be read or is required and missing.
fn exists_as_itself(path: &Path, required: bool) -> Result<bool, Distrust> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_attributes() & REPARSE_POINT != 0 => {
            Err(Distrust::ReparsePoint)
        }
        Ok(_) => Ok(true),
        Err(error) if !required && error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Distrust::Unreadable),
    }
}

/// Checks one file; a missing one passes unless it is `required`.
fn check_file(path: &Path, required: bool) -> Result<(), Distrust> {
    if !exists_as_itself(path, required)? {
        return Ok(());
    }
    match file_security(path) {
        Ok(security) => check(&security),
        Err(error) if !required && error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Distrust::Unreadable),
    }
}

/// Whether `security` is that of a file only `SYSTEM` and Administrators
/// can own and change. Inherit-only ACEs don't apply to a file and denying
/// ones never make it writable, so both are skipped; an allowing ACE of any
/// type but the two decoded fails the check.
///
/// # Errors
///
/// What makes the file untrusted.
pub(crate) fn check(security: &FileSecurity) -> Result<(), Distrust> {
    if !ADMIN_ACCOUNTS.contains(&security.owner.as_str()) {
        return Err(Distrust::Owner);
    }
    let dacl = security.dacl.as_deref().ok_or(Distrust::NullDacl)?;
    for Ace { kind, flags, body } in aces(dacl)? {
        if flags & INHERIT_ONLY != 0 || DENYING.contains(&kind) {
            continue;
        }
        if kind != ACCESS_ALLOWED && kind != ACCESS_ALLOWED_CALLBACK {
            return Err(Distrust::UnknownAce);
        }
        let mask = body
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
            .ok_or(Distrust::MalformedDacl)?;
        let sid = body
            .get(4..)
            .and_then(sid_text)
            .ok_or(Distrust::MalformedDacl)?;
        if mask & WRITE_RIGHTS != 0 && !ADMIN_ACCOUNTS.contains(&sid.as_str()) {
            return Err(Distrust::WritableByOthers);
        }
    }
    Ok(())
}

/// One ACE of a DACL.
struct Ace<'a> {
    /// Its type (`AceType`).
    kind: u8,
    /// Its flags (`AceFlags`).
    flags: u8,
    /// The bytes after its header.
    body: &'a [u8],
}

/// The ACEs of the ACL `dacl`.
///
/// # Errors
///
/// [`Distrust::MalformedDacl`] if the header or an ACE doesn't fit.
fn aces(dacl: &[u8]) -> Result<Vec<Ace<'_>>, Distrust> {
    let malformed = Distrust::MalformedDacl;
    let size = read_u16(dacl, 2).ok_or(malformed)?;
    let count = read_u16(dacl, 4).ok_or(malformed)?;
    let acl = dacl.get(..usize::from(size)).ok_or(malformed)?;
    let mut rest = acl.get(ACL_HEADER_LEN..).ok_or(malformed)?;
    let mut found = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let kind = *rest.first().ok_or(malformed)?;
        let flags = *rest.get(1).ok_or(malformed)?;
        let ace_size = usize::from(read_u16(rest, 2).ok_or(malformed)?);
        if ace_size < ACE_HEADER_LEN {
            return Err(malformed);
        }
        let (ace, after) = rest.split_at_checked(ace_size).ok_or(malformed)?;
        let body = ace.get(ACE_HEADER_LEN..).ok_or(malformed)?;
        found.push(Ace { kind, flags, body });
        rest = after;
    }
    Ok(found)
}

/// The little-endian `u16` at `offset` of `bytes`.
fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    let pair = <[u8; 2]>::try_from(bytes.get(offset..end)?).ok()?;
    Some(u16::from_le_bytes(pair))
}

/// The SID that starts `bytes` (a binary `SID`: revision, sub-authority
/// count, a 48-bit big-endian identifier authority, then little-endian
/// `u32` sub-authorities), in the text form `ConvertSidToStringSidW`
/// writes; `None` if it doesn't fit or isn't revision 1.
fn sid_text(bytes: &[u8]) -> Option<String> {
    if *bytes.first()? != 1 {
        return None;
    }
    let count = usize::from(*bytes.get(1)?);
    let mut authority: u64 = 0;
    for &byte in bytes.get(2..8)? {
        authority = authority.checked_shl(8)? | u64::from(byte);
    }
    let mut text = if authority <= u64::from(u32::MAX) {
        format!("S-1-{authority}")
    } else {
        format!("S-1-0x{authority:012X}")
    };
    for index in 0..count {
        let start = index.checked_mul(4)?.checked_add(8)?;
        let end = start.checked_add(4)?;
        let part = <[u8; 4]>::try_from(bytes.get(start..end)?).ok()?;
        text.push('-');
        text.push_str(&u32::from_le_bytes(part).to_string());
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A binary SID: `authority` and `subs`.
    fn sid(authority: u64, subs: &[u32]) -> Vec<u8> {
        let mut bytes = vec![1, u8::try_from(subs.len()).expect("few")];
        bytes.extend_from_slice(&authority.to_be_bytes()[2..]);
        for sub in subs {
            bytes.extend_from_slice(&sub.to_le_bytes());
        }
        bytes
    }

    /// An ACE of `kind` with `flags`, `mask` and `sid`.
    fn ace(kind: u8, flags: u8, mask: u32, sid: &[u8]) -> Vec<u8> {
        let size = u16::try_from(sid.len().checked_add(8).expect("small")).expect("small");
        let mut bytes = vec![kind, flags];
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&mask.to_le_bytes());
        bytes.extend_from_slice(sid);
        bytes
    }

    /// An ACL of `aces`.
    fn acl(aces: &[Vec<u8>]) -> Vec<u8> {
        let body: Vec<u8> = aces.concat();
        let size = u16::try_from(body.len().checked_add(8).expect("small")).expect("small");
        let count = u16::try_from(aces.len()).expect("few");
        let mut bytes = vec![2, 0];
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&body);
        bytes
    }

    fn system() -> Vec<u8> {
        sid(5, &[18])
    }

    fn admins() -> Vec<u8> {
        sid(5, &[32, 544])
    }

    fn users() -> Vec<u8> {
        sid(5, &[32, 545])
    }

    fn a_user() -> Vec<u8> {
        sid(5, &[21, 1, 2, 3, 1001])
    }

    /// Full control, and read and execute (`FILE_GENERIC_READ |
    /// FILE_GENERIC_EXECUTE`).
    const FULL: u32 = 0x001F_01FF;
    const READ_EXECUTE: u32 = 0x0012_00A9;

    fn security(owner: &str, dacl: Option<Vec<u8>>) -> FileSecurity {
        FileSecurity {
            owner: owner.to_owned(),
            dacl,
        }
    }

    /// The ACEs a file created by `SYSTEM` in `%ProgramData%\Keitora` gets
    /// (inherited: flag `0x10`).
    fn service_aces() -> Vec<Vec<u8>> {
        vec![
            ace(ACCESS_ALLOWED, 0x10, FULL, &system()),
            ace(ACCESS_ALLOWED, 0x10, FULL, &admins()),
            ace(ACCESS_ALLOWED, 0x10, READ_EXECUTE, &users()),
        ]
    }

    /// Their DACL.
    fn service_dacl() -> Vec<u8> {
        acl(&service_aces())
    }

    /// Their DACL with `extra` after them.
    fn service_dacl_and(extra: Vec<u8>) -> Vec<u8> {
        let mut aces = service_aces();
        aces.push(extra);
        acl(&aces)
    }

    #[test]
    fn a_file_only_admins_can_change_is_trusted() {
        assert_eq!(check(&security(SYSTEM, Some(service_dacl()))), Ok(()));
        assert_eq!(
            check(&security(ADMINISTRATORS, Some(service_dacl()))),
            Ok(())
        );
        // An empty DACL grants nothing.
        assert_eq!(check(&security(SYSTEM, Some(acl(&[])))), Ok(()));
    }

    #[test]
    fn a_file_another_account_owns_is_not_trusted() {
        assert_eq!(
            check(&security("S-1-5-21-1-2-3-1001", Some(service_dacl()))),
            Err(Distrust::Owner)
        );
    }

    #[test]
    fn a_file_with_a_null_dacl_is_not_trusted() {
        assert_eq!(check(&security(SYSTEM, None)), Err(Distrust::NullDacl));
    }

    #[test]
    fn any_write_right_for_another_account_is_not_trusted() {
        for right in [
            0x0000_0002,
            0x0000_0004,
            0x0000_0010,
            0x0000_0100,
            0x0001_0000,
            0x0004_0000,
            0x0008_0000,
            0x0200_0000,
            0x1000_0000,
            0x4000_0000,
        ] {
            for (kind, who) in [
                (ACCESS_ALLOWED, users()),
                (ACCESS_ALLOWED, a_user()),
                (ACCESS_ALLOWED_CALLBACK, a_user()),
            ] {
                let dacl = service_dacl_and(ace(kind, 0, right, &who));
                assert_eq!(
                    check(&security(SYSTEM, Some(dacl))),
                    Err(Distrust::WritableByOthers),
                    "{right:#x}"
                );
            }
        }
    }

    #[test]
    fn denies_and_inherit_only_entries_dont_count() {
        for kind in DENYING {
            let dacl = service_dacl_and(ace(kind, 0, FULL, &a_user()));
            assert_eq!(check(&security(SYSTEM, Some(dacl))), Ok(()), "{kind}");
        }
        let dacl = service_dacl_and(ace(ACCESS_ALLOWED, INHERIT_ONLY | 0x01, FULL, &a_user()));
        assert_eq!(check(&security(SYSTEM, Some(dacl))), Ok(()));
    }

    #[test]
    fn an_allowing_entry_of_another_type_is_not_trusted() {
        // ACCESS_ALLOWED_OBJECT_ACE_TYPE and ACCESS_ALLOWED_COMPOUND_ACE_TYPE.
        for kind in [0x5, 0x4] {
            let dacl = service_dacl_and(ace(kind, 0, READ_EXECUTE, &a_user()));
            assert_eq!(
                check(&security(SYSTEM, Some(dacl))),
                Err(Distrust::UnknownAce),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_dacl_that_doesnt_fit_is_malformed() {
        let whole = service_dacl();
        let mut wrong_size = whole.clone();
        wrong_size[2] = wrong_size[2].wrapping_add(4);
        let mut more_aces = whole.clone();
        more_aces[4] = 9;
        let mut tiny_ace = whole.clone();
        tiny_ace[10] = 2;
        tiny_ace[11] = 0;
        let mut bad_sid_revision = acl(&[ace(ACCESS_ALLOWED, 0, FULL, &system())]);
        bad_sid_revision[16] = 2;
        for (name, dacl) in [
            ("empty", Vec::new()),
            ("header only, cut", whole[..6].to_vec()),
            ("size past the end", wrong_size),
            ("more ACEs than bytes", more_aces),
            ("an ACE smaller than its header", tiny_ace),
            ("a SID that isn't revision 1", bad_sid_revision),
        ] {
            assert_eq!(
                check(&security(SYSTEM, Some(dacl))),
                Err(Distrust::MalformedDacl),
                "{name}"
            );
        }
    }

    #[test]
    fn sids_read_as_windows_writes_them() {
        assert_eq!(sid_text(&system()).as_deref(), Some(SYSTEM));
        assert_eq!(sid_text(&admins()).as_deref(), Some(ADMINISTRATORS));
        assert_eq!(
            sid_text(&sid(0x1234_5678_9ABC, &[7])).as_deref(),
            Some("S-1-0x123456789ABC-7")
        );
        assert_eq!(
            sid_text(&sid(u64::from(u32::MAX), &[u32::MAX])).as_deref(),
            Some("S-1-4294967295-4294967295")
        );
        let mut cut = a_user();
        cut.pop();
        assert_eq!(sid_text(&cut), None);
    }

    /// A fresh folder named after a test, under the system's temporary
    /// folder, deleted when dropped.
    struct Sandbox(std::path::PathBuf);

    impl Sandbox {
        fn new(test_name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-file-trust-unit-tests")
                .join(format!("{test_name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Tests don't run as `SYSTEM` or with an Administrators-owned token,
    /// so the files they create are never trusted.
    fn is_this_users(found: Result<(), Distrust>) -> bool {
        matches!(found, Err(Distrust::Owner | Distrust::WritableByOthers))
    }

    #[test]
    fn a_missing_store_passes_before_it_is_opened_only() {
        let sandbox = Sandbox::new("missing");
        let missing_folder = sandbox.0.join("not-yet");
        for dir in [&sandbox.0, &missing_folder] {
            assert_eq!(check_store_files(dir, Stage::BeforeOpen), Ok(()));
            assert_eq!(
                check_store_files(dir, Stage::AfterOpen),
                Err(Distrust::Unreadable)
            );
        }
    }

    #[test]
    fn a_database_of_this_user_is_not_trusted() {
        let sandbox = Sandbox::new("database");
        fs::write(sandbox.0.join(DB_FILE_NAME), b"x").expect("writes");
        for stage in [Stage::BeforeOpen, Stage::AfterOpen] {
            let found = check_store_files(&sandbox.0, stage);
            assert!(is_this_users(found), "{stage:?}: {found:?}");
        }
    }

    #[test]
    fn a_journal_planted_before_the_database_is_not_trusted() {
        let sandbox = Sandbox::new("journal");
        fs::write(sandbox.0.join(format!("{DB_FILE_NAME}-journal")), b"x").expect("writes");
        let found = check_store_files(&sandbox.0, Stage::BeforeOpen);
        assert!(is_this_users(found), "{found:?}");
        assert!(found.is_err_and(Distrust::is_definite));
    }

    #[test]
    fn a_data_folder_that_is_a_junction_is_not_trusted() {
        let sandbox = Sandbox::new("junction");
        let target = sandbox.0.join("target");
        let link = sandbox.0.join("link");
        fs::create_dir_all(&target).expect("creates the target");
        // A junction needs no privilege, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(&target)
            .env_remove("PSModulePath")
            .output()
            .expect("runs cmd");
        assert!(made.status.success(), "{made:?}");
        for stage in [Stage::BeforeOpen, Stage::AfterOpen] {
            assert_eq!(
                check_store_files(&link, stage),
                Err(Distrust::ReparsePoint),
                "{stage:?}"
            );
        }
        // Removing the junction leaves its target alone.
        fs::remove_dir(&link).expect("removes the junction");
    }

    #[test]
    fn only_an_unreadable_file_may_pass_later() {
        for reason in [
            Distrust::Owner,
            Distrust::NullDacl,
            Distrust::MalformedDacl,
            Distrust::UnknownAce,
            Distrust::WritableByOthers,
            Distrust::ReparsePoint,
        ] {
            assert!(reason.is_definite(), "{reason:?}");
        }
        assert!(!Distrust::Unreadable.is_definite());
    }

    #[test]
    fn reasons_name_no_account() {
        for reason in [
            Distrust::Owner,
            Distrust::NullDacl,
            Distrust::MalformedDacl,
            Distrust::UnknownAce,
            Distrust::WritableByOthers,
            Distrust::ReparsePoint,
            Distrust::Unreadable,
        ] {
            assert!(!reason.to_string().contains("S-1-"), "{reason}");
        }
    }
}
