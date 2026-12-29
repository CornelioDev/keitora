// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether the store's files can only have been written by `SYSTEM` or
//! Administrators, checked race-free before the store opens (T-5.3,
//! ADR-0032, amending ADR-0019).
//!
//! SQLite plays back a hot journal at the first read, and keeps whatever
//! file is there as the store's journal (`journal_mode = PERSIST`). So a
//! `keitora.db-journal` someone else could write would let them change the
//! database through `SYSTEM`, at any time while the service runs, and a
//! planted `keitora.db` could name another user's SID as a restored
//! session's starter, whose programs the service would then end
//! (ADR-0013, ADR-0019). In service mode the store is therefore only opened
//! if:
//!
//! - the data folder is a directory, not a reparse point, owned by `SYSTEM`
//!   or Administrators, and no other account may add, delete or change what
//!   is in it;
//! - each of `keitora.db`, `keitora.db-journal`, `keitora.db-wal` and
//!   `keitora.db-shm` is absent, or a regular file (not a directory, not a
//!   reparse point) with one name (no other hard link through which it could
//!   be changed), owned by `SYSTEM` or Administrators, and writable by no
//!   other account.
//!
//! The check is race-free: [`StoreFiles::hold`] opens the folder and each
//! file that exists as itself, never following a reparse point, and keeps
//! the handles, which don't share deleting, so nothing held can be deleted,
//! renamed or replaced until they close; [`StoreFiles::check`] reads the
//! attributes, link count, owner and DACL from those handles, never by path
//! again. The runtime holds them across the check and the store's open
//! (`runtime::open_store`). T-2.7's interim check read each file by its path,
//! so a file swapped between the check and the open wasn't caught.
//!
//! The installer asks the same of a folder it finds
//! ([`StoreFiles::hold_trusted`], #308), but must know whether what is wrong
//! may pass: it moves an untrusted folder aside, and never one it couldn't
//! read because another program was using it. It also puts up with write access
//! for an administrator's own account, which Explorer gives to one who clicks
//! "Continue" to open the folder: moving the folder would lose the user's
//! history from sight, and securing the folder takes that access back.
//!
//! The decisions themselves are pure ([`check_security`], `judge_folder`
//! and `judge_file`): they read an owner's SID, a DACL's bytes and a file's
//! attributes, as `keitora-sys` returns them, so they are tested without
//! real files.

use std::fmt;
use std::fs::File;
use std::io;
use std::os::windows::io::AsHandle as _;
use std::path::{Path, PathBuf};

use keitora_sys::file_system::{FileInformation, ItselfAccess, file_information, open_itself};
use keitora_sys::local_group::administrators;
use keitora_sys::security::{FileSecurity, handle_file_security};

use super::DB_FILE_NAME;

/// `SYSTEM`.
const SYSTEM: &str = "S-1-5-18";

/// `BUILTIN\Administrators`.
const ADMINISTRATORS: &str = "S-1-5-32-544";

/// The accounts that may own and write a trusted file. No other account
/// gets write access to the data folder (`crate::data_dir::DATA_DIR_DACL`),
/// so no other one needs to be trusted (#177).
const ADMIN_ACCOUNTS: [&str; 2] = [SYSTEM, ADMINISTRATORS];

/// `Everyone`.
const EVERYONE: &str = "S-1-1-0";

/// `Authenticated Users`.
const AUTHENTICATED_USERS: &str = "S-1-5-11";

/// `BUILTIN\Users`.
const USERS: &str = "S-1-5-32-545";

/// The groups that hold every user. They never count as an administrator, not
/// even if someone made them members of Administrators.
const EVERY_USER: [&str; 3] = [EVERYONE, AUTHENTICATED_USERS, USERS];

/// The accounts and groups that `SYSTEM` acts as, so that an ACE that denies
/// something to one of them denies it to the service.
const SERVICE_IDENTITIES: [&str; 4] = [SYSTEM, ADMINISTRATORS, EVERYONE, AUTHENTICATED_USERS];

/// Every access right that changes a file, its attributes, its security or
/// whether it exists: `FILE_WRITE_DATA`, `FILE_APPEND_DATA`,
/// `FILE_WRITE_EA`, `FILE_WRITE_ATTRIBUTES`, `DELETE`, `WRITE_DAC`,
/// `WRITE_OWNER`, `MAXIMUM_ALLOWED`, `GENERIC_ALL` and `GENERIC_WRITE`. On a
/// folder, the first two are the rights to add a file and a subfolder.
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

/// The access rights that include reading a file's data: `FILE_READ_DATA`,
/// `GENERIC_READ` and `GENERIC_ALL`.
const READ_RIGHTS: u32 = 0x0000_0001 | 0x8000_0000 | 0x1000_0000;

/// `FILE_DELETE_CHILD`: on a folder, the right to delete anything in it,
/// whatever the item's own DACL says.
const DELETE_CHILD: u32 = 0x0000_0040;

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

/// What follows `keitora.db` in the names of the store's files: the
/// database itself, its rollback journal, and the write-ahead log and its
/// index, which this build's SQLite never opens (it has no WAL) but a
/// future one could.
const STORE_FILE_SUFFIXES: [&str; 4] = ["", JOURNAL_SUFFIX, "-wal", "-shm"];

/// What follows `keitora.db` in the rollback journal's name.
const JOURNAL_SUFFIX: &str = "-journal";

/// Why the store's files aren't trusted. It names no account and no path, so
/// it can be logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distrust {
    /// A store file, or the data folder, isn't owned by `SYSTEM` or
    /// Administrators, so its owner can change its DACL.
    Owner,
    /// A store file, or the data folder, has a null DACL, which lets
    /// everyone write it.
    NullDacl,
    /// A DACL couldn't be decoded.
    MalformedDacl,
    /// A DACL has an allowing ACE of a type this check doesn't decode.
    UnknownAce,
    /// A DACL lets another account change a store file, or add, delete or
    /// change what is in the data folder.
    WritableByOthers,
    /// A store file, or the data folder, is a reparse point, such as a
    /// symbolic link or a junction, which can lead to a file the check
    /// didn't read.
    ReparsePoint,
    /// A store file has more than one name (hard link), through which it can
    /// be changed from another folder.
    LinkCount,
    /// A store file is a folder, or the data folder isn't one.
    NotAFile,
    /// The data folder or a store file couldn't be opened, or its security
    /// or attributes read. The only reason that may not last: see
    /// [`Distrust::is_definite`].
    Unreadable,
}

impl Distrust {
    /// Whether the files are known to be untrusted, rather than unread: every
    /// reason but [`Distrust::Unreadable`], which a later attempt may not
    /// meet.
    #[must_use]
    pub fn is_definite(self) -> bool {
        self != Self::Unreadable
    }

    /// Whether only who owns the files or who may write them is wrong, not what
    /// they are.
    pub(crate) fn is_about_access(self) -> bool {
        match self {
            Self::Owner
            | Self::NullDacl
            | Self::MalformedDacl
            | Self::UnknownAce
            | Self::WritableByOthers => true,
            Self::ReparsePoint | Self::LinkCount | Self::NotAFile | Self::Unreadable => false,
        }
    }
}

impl fmt::Display for Distrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Owner => {
                "a store file or the data folder isn't owned by SYSTEM or Administrators"
            }
            Self::NullDacl => {
                "a store file or the data folder has no DACL, so everyone can write it"
            }
            Self::MalformedDacl => "a store file's or the data folder's DACL can't be decoded",
            Self::UnknownAce => {
                "a store file's or the data folder's DACL has an access entry the check doesn't \
                 know"
            }
            Self::WritableByOthers => {
                "a store file or the data folder can be written by other accounts"
            }
            Self::ReparsePoint => "the data folder or a store file is a reparse point",
            Self::LinkCount => "a store file has more than one hard link",
            Self::NotAFile => "a store file is a folder, or the data folder isn't one",
            Self::Unreadable => {
                "the data folder or a store file couldn't be opened, or its security read"
            }
        })
    }
}

/// The data folder and the store's files that exist, each held open as
/// itself (`keitora_sys::file_system::open_itself`): never through a reparse
/// point, and without sharing deleting, so that none of them can be deleted,
/// renamed or replaced while held, though SQLite can still open them to read
/// and write. The handles close when it is dropped.
#[derive(Debug)]
pub struct StoreFiles {
    /// The data folder.
    folder: File,
    /// Each store file that exists, with whether it is the rollback journal.
    files: Vec<HeldFile>,
}

/// What [`StoreFiles`] couldn't open or read.
#[derive(Debug)]
pub(crate) struct HoldError {
    /// The data folder, or a store file.
    pub(crate) path: PathBuf,
    /// Why.
    pub(crate) source: io::Error,
}

/// One store file [`StoreFiles`] holds.
#[derive(Debug)]
struct HeldFile {
    /// Whether it is `keitora.db-journal`.
    journal: bool,
    /// The handle.
    file: File,
}

impl StoreFiles {
    /// Opens and holds the data folder `data_dir` and each of `keitora.db`,
    /// `keitora.db-journal`, `keitora.db-wal` and `keitora.db-shm` in it that
    /// exists. Who owns them and their DACLs don't matter here:
    /// [`StoreFiles::check`] judges them. If the folder is a reparse point or
    /// not a directory, a path through it could lead anywhere, so nothing in
    /// it is opened, and the check refuses it.
    ///
    /// # Errors
    ///
    /// [`Distrust::Unreadable`] if the folder is missing, or it or a file
    /// that exists can't be opened, for instance because its DACL denies
    /// reading it, or someone has it open without sharing reading and
    /// writing.
    pub fn hold(data_dir: &Path) -> Result<Self, Distrust> {
        let mut held = Self::hold_folder(data_dir).map_err(|_| Distrust::Unreadable)?;
        let information = file_information(&held.folder).map_err(|_| Distrust::Unreadable)?;
        if information.is_reparse_point() || !information.is_directory() {
            return Ok(held);
        }
        held.hold_files(data_dir)
            .map_err(|_| Distrust::Unreadable)?;
        Ok(held)
    }

    /// Holds and checks the data folder and the store's files, as
    /// [`StoreFiles::hold`] and [`StoreFiles::check`], for the installer:
    /// `Ok(Err(_))` if they are untrusted for good, with the reason. The files are
    /// only opened once the folder passes, so no other account can swap them
    /// meanwhile.
    ///
    /// Unlike the service, it lets the direct members of this computer's
    /// Administrators group write them ([`allowing_administrators`]). Whoever
    /// keeps them must secure them, and then [`StoreFiles::check`] them.
    ///
    /// A store file whose DACL keeps `SYSTEM` and Administrators from reading
    /// it is refused for good too, though the service only sees that it can't
    /// open it.
    ///
    /// # Errors
    ///
    /// What couldn't be opened or read for another reason, which may pass, such
    /// as a program that has it open without sharing it, or a list of
    /// administrators that Windows doesn't give.
    pub(crate) fn hold_trusted(data_dir: &Path) -> Result<Result<Self, Distrust>, HoldError> {
        let failed = |source| HoldError {
            path: data_dir.to_path_buf(),
            source,
        };
        let mut held = Self::hold_folder(data_dir)?;
        if let Err(reason) = held.check_for_installer().map_err(failed)? {
            return Ok(Err(reason));
        }
        if let Err(error) = held.hold_files(data_dir) {
            let refusal = if error.source.kind() == io::ErrorKind::PermissionDenied {
                refusal_unopened(&error.path).map_err(failed)?
            } else {
                None
            };
            return refusal.map_or(Err(error), |reason| Ok(Err(reason)));
        }
        let verdict = held.check_for_installer().map_err(failed)?;
        Ok(verdict.map(|()| held))
    }

    /// [`StoreFiles::check`], [`allowing_administrators`].
    ///
    /// # Errors
    ///
    /// If something couldn't be read, which may pass.
    fn check_for_installer(&self) -> io::Result<Result<(), Distrust>> {
        match allowing_administrators(administrators, |writers| self.check_allowing(writers))? {
            Err(reason) if !reason.is_definite() => Err(io::Error::other(reason.to_string())),
            verdict => Ok(verdict),
        }
    }

    /// Opens and holds the data folder alone.
    fn hold_folder(data_dir: &Path) -> Result<Self, HoldError> {
        let folder =
            open_itself(data_dir, ItselfAccess::ReadSecurity).map_err(|source| HoldError {
                path: data_dir.to_path_buf(),
                source,
            })?;
        Ok(Self {
            folder,
            files: Vec::new(),
        })
    }

    /// Opens and holds each store file that exists in `data_dir`, the folder
    /// held.
    fn hold_files(&mut self, data_dir: &Path) -> Result<(), HoldError> {
        for suffix in STORE_FILE_SUFFIXES {
            let path = data_dir.join(format!("{DB_FILE_NAME}{suffix}"));
            match open_itself(&path, ItselfAccess::ReadSecurity) {
                Ok(file) => self.files.push(HeldFile {
                    journal: suffix == JOURNAL_SUFFIX,
                    file,
                }),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(HoldError { path, source }),
            }
        }
        Ok(())
    }

    /// Judges what is held, reading everything from the handles: `Ok` only
    /// if the data folder is a directory, not a reparse point, owned by
    /// `SYSTEM` or Administrators and with a DACL that lets no other account
    /// add, delete or change what is in it, and each store file held is a
    /// regular file with one link, owned by `SYSTEM` or Administrators and
    /// writable by no other account. The folder is judged first.
    ///
    /// # Errors
    ///
    /// The first [`Distrust`] found; [`Distrust::Unreadable`] if attributes
    /// or security can't be read.
    pub fn check(&self) -> Result<(), Distrust> {
        self.check_allowing(&[])
    }

    /// [`StoreFiles::check`], letting the accounts `writers` write too.
    fn check_allowing(&self, writers: &[String]) -> Result<(), Distrust> {
        judge_folder(read(&self.folder)?, writers)?;
        for held in &self.files {
            judge_file(read(&held.file)?, writers)?;
        }
        Ok(())
    }

    /// Closes the rollback journal's handle, if one is held, and keeps the
    /// others.
    ///
    /// SQLite plays back a hot journal at the first read and then, in the
    /// default `DELETE` mode it opens in, deletes it, which a held journal
    /// would refuse: the store couldn't open after a crash. So the runtime
    /// releases the journal just before the store opens, once the check has
    /// passed. In service mode that leaves no gap: the data folder, still
    /// held and judged above, lets only `SYSTEM` and Administrators create,
    /// delete or rename a file in it, so no one else can put another journal
    /// in its place meanwhile.
    pub(crate) fn release_journal(&mut self) {
        self.files.retain(|held| !held.journal);
    }
}

/// The attributes and security of the file or folder `file` holds open.
///
/// # Errors
///
/// [`Distrust::Unreadable`] if either can't be read.
fn read(file: &File) -> Result<(FileInformation, FileSecurity), Distrust> {
    let information = file_information(file).map_err(|_| Distrust::Unreadable)?;
    let security = handle_file_security(file.as_handle()).map_err(|_| Distrust::Unreadable)?;
    Ok((information, security))
}

/// What `judge` says, given the accounts that may write besides
/// [`ADMIN_ACCOUNTS`]: none, or, if someone else may write, the direct members
/// of Administrators that `list` gives, but for [`EVERY_USER`]. `list` is only
/// called then.
///
/// Only direct members count: an administrator through another group, such as a
/// domain's, doesn't.
///
/// # Errors
///
/// If `list` fails.
fn allowing_administrators(
    list: impl FnOnce() -> io::Result<Vec<String>>,
    judge: impl Fn(&[String]) -> Result<(), Distrust>,
) -> io::Result<Result<(), Distrust>> {
    let verdict = judge(&[]);
    if verdict != Err(Distrust::WritableByOthers) {
        return Ok(verdict);
    }
    let mut writers = list().map_err(|error| {
        io::Error::other(format!(
            "couldn't list this computer's administrators: {error}"
        ))
    })?;
    writers.retain(|sid| !EVERY_USER.contains(&sid.as_str()));
    Ok(judge(&writers))
}

/// Why the store file at `path`, which can't be opened to read its data, is
/// refused for good: for what it is or who may change it, or because its DACL
/// keeps the service from reading it. `None` if that can't be told: Windows also
/// denies access to a file that is being deleted, and so may an antivirus for a
/// moment.
///
/// # Errors
///
/// As [`allowing_administrators`].
fn refusal_unopened(path: &Path) -> io::Result<Option<Distrust>> {
    let Ok(file) = open_itself(path, ItselfAccess::OnlySecurity) else {
        return Ok(None);
    };
    let Ok((information, security)) = read(&file) else {
        return Ok(None);
    };
    if shuts_service_out(&security) == Ok(true) {
        return Ok(Some(Distrust::Unreadable));
    }
    let verdict = allowing_administrators(administrators, |writers| {
        judge_file((information, security.clone()), writers)
    })?;
    Ok(verdict.err())
}

/// Whether the DACL of `security` keeps the service from reading the file's
/// data: it has an ACE that denies it to one of [`SERVICE_IDENTITIES`], or none
/// that allows it to `SYSTEM` or Administrators. What it says about any other
/// account, such as an administrator's own, doesn't matter.
///
/// # Errors
///
/// [`Distrust::MalformedDacl`] if the DACL can't be decoded.
fn shuts_service_out(security: &FileSecurity) -> Result<bool, Distrust> {
    let Some(dacl) = security.dacl.as_deref() else {
        return Ok(false);
    };
    let mut allowed = false;
    for ace in aces(dacl)? {
        if ace.flags & INHERIT_ONLY != 0 || ace.mask()? & READ_RIGHTS == 0 {
            continue;
        }
        let sid = ace.sid()?;
        if DENYING.contains(&ace.kind) {
            if SERVICE_IDENTITIES.contains(&sid.as_str()) {
                return Ok(true);
            }
            continue;
        }
        allowed |=
            matches!(ace.kind, ACCESS_ALLOWED | ACCESS_ALLOWED_CALLBACK) && is_admin_account(&sid);
    }
    Ok(!allowed)
}

/// Whether the data folder, with these attributes and security, can only
/// have been changed by `SYSTEM`, Administrators or `writers`: a directory, not
/// a reparse point, owned by one of the first two, and no other account may add,
/// delete or change what is in it.
///
/// # Errors
///
/// What makes it untrusted: what it is before who owns it.
fn judge_folder(
    (information, security): (FileInformation, FileSecurity),
    writers: &[String],
) -> Result<(), Distrust> {
    if information.is_reparse_point() {
        return Err(Distrust::ReparsePoint);
    }
    if !information.is_directory() {
        return Err(Distrust::NotAFile);
    }
    check_rights(&security, WRITE_RIGHTS | DELETE_CHILD, writers)
}

/// Whether a store file, with these attributes and security, can only have
/// been written by `SYSTEM`, Administrators or `writers`: a regular file, not a
/// reparse point, with one link, and otherwise passing [`check_security`].
///
/// # Errors
///
/// What makes it untrusted: what it is before who owns it.
fn judge_file(
    (information, security): (FileInformation, FileSecurity),
    writers: &[String],
) -> Result<(), Distrust> {
    if information.is_reparse_point() {
        return Err(Distrust::ReparsePoint);
    }
    if information.is_directory() {
        return Err(Distrust::NotAFile);
    }
    if information.links != 1 {
        return Err(Distrust::LinkCount);
    }
    check_rights(&security, WRITE_RIGHTS, writers)
}

/// Whether `security`, an owner and a DACL as
/// `keitora_sys::security::file_security` reads them, is that of a file
/// only `SYSTEM` and Administrators can own and change. Inherit-only ACEs
/// don't apply to a file and denying ones never make it writable, so both
/// are skipped; an allowing ACE of any type but the two decoded fails the
/// check.
///
/// # Errors
///
/// What makes the file untrusted, naming no account.
pub fn check_security(security: &FileSecurity) -> Result<(), Distrust> {
    check_rights(security, WRITE_RIGHTS, &[])
}

/// Whether `sid` is `SYSTEM` or Administrators, the accounts that may own
/// and write the service's files.
pub(crate) fn is_admin_account(sid: &str) -> bool {
    ADMIN_ACCOUNTS.contains(&sid)
}

/// [`check_security`], with `write_rights` as the rights no other account
/// may have, but for the accounts `writers`. These may never own it.
fn check_rights(
    security: &FileSecurity,
    write_rights: u32,
    writers: &[String],
) -> Result<(), Distrust> {
    if !is_admin_account(&security.owner) {
        return Err(Distrust::Owner);
    }
    let dacl = security.dacl.as_deref().ok_or(Distrust::NullDacl)?;
    for ace in aces(dacl)? {
        if ace.flags & INHERIT_ONLY != 0 || DENYING.contains(&ace.kind) {
            continue;
        }
        if ace.kind != ACCESS_ALLOWED && ace.kind != ACCESS_ALLOWED_CALLBACK {
            return Err(Distrust::UnknownAce);
        }
        let (mask, sid) = (ace.mask()?, ace.sid()?);
        if mask & write_rights != 0 && !is_admin_account(&sid) && !writers.contains(&sid) {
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

impl Ace<'_> {
    /// The access rights it is about.
    fn mask(&self) -> Result<u32, Distrust> {
        self.body
            .get(..4)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
            .ok_or(Distrust::MalformedDacl)
    }

    /// The account it is about. Only for the types laid out as a mask, then a
    /// SID.
    fn sid(&self) -> Result<String, Distrust> {
        self.body
            .get(4..)
            .and_then(sid_text)
            .ok_or(Distrust::MalformedDacl)
    }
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
        assert_eq!(
            check_security(&security(SYSTEM, Some(service_dacl()))),
            Ok(())
        );
        assert_eq!(
            check_security(&security(ADMINISTRATORS, Some(service_dacl()))),
            Ok(())
        );
        // An empty DACL grants nothing.
        assert_eq!(check_security(&security(SYSTEM, Some(acl(&[])))), Ok(()));
    }

    #[test]
    fn a_file_another_account_owns_is_not_trusted() {
        assert_eq!(
            check_security(&security("S-1-5-21-1-2-3-1001", Some(service_dacl()))),
            Err(Distrust::Owner)
        );
    }

    #[test]
    fn a_file_with_a_null_dacl_is_not_trusted() {
        assert_eq!(
            check_security(&security(SYSTEM, None)),
            Err(Distrust::NullDacl)
        );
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
                    check_security(&security(SYSTEM, Some(dacl))),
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
            assert_eq!(
                check_security(&security(SYSTEM, Some(dacl))),
                Ok(()),
                "{kind}"
            );
        }
        let dacl = service_dacl_and(ace(ACCESS_ALLOWED, INHERIT_ONLY | 0x01, FULL, &a_user()));
        assert_eq!(check_security(&security(SYSTEM, Some(dacl))), Ok(()));
    }

    #[test]
    fn an_allowing_entry_of_another_type_is_not_trusted() {
        // ACCESS_ALLOWED_OBJECT_ACE_TYPE and ACCESS_ALLOWED_COMPOUND_ACE_TYPE.
        for kind in [0x5, 0x4] {
            let dacl = service_dacl_and(ace(kind, 0, READ_EXECUTE, &a_user()));
            assert_eq!(
                check_security(&security(SYSTEM, Some(dacl))),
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
                check_security(&security(SYSTEM, Some(dacl))),
                Err(Distrust::MalformedDacl),
                "{name}"
            );
        }
    }

    #[test]
    fn a_dacl_shuts_service_out_if_it_denies_reading_or_never_allows_it() {
        // `ACCESS_DENIED_ACE_TYPE`, `FILE_READ_DATA` and `FILE_WRITE_DATA`.
        let (denied, read, write) = (0x1, 0x1, 0x2);
        let everyone = sid(1, &[0]);
        let denies = |flags, mask| service_dacl_and(ace(denied, flags, mask, &everyone));
        for (name, dacl, shut) in [
            ("as the service leaves it", service_dacl(), false),
            ("denies reading", denies(0, read), true),
            ("denies everything", denies(0, FULL), true),
            ("denies writing", denies(0, write), false),
            (
                "denies it to what it holds",
                denies(INHERIT_ONLY, read),
                false,
            ),
            (
                "denies it to an administrator's account",
                service_dacl_and(ace(denied, 0, FULL, &a_user())),
                false,
            ),
            (
                "denies it to Administrators",
                service_dacl_and(ace(denied, 0, read, &admins())),
                true,
            ),
            ("empty", acl(&[]), true),
            (
                "allows only users",
                acl(&[ace(ACCESS_ALLOWED, 0, READ_EXECUTE, &users())]),
                true,
            ),
            (
                "allows only administrators",
                acl(&[ace(ACCESS_ALLOWED, 0, FULL, &admins())]),
                false,
            ),
        ] {
            assert_eq!(
                shuts_service_out(&security(SYSTEM, Some(dacl))),
                Ok(shut),
                "{name}"
            );
        }
        assert_eq!(shuts_service_out(&security(SYSTEM, None)), Ok(false));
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

    /// Every reason.
    const REASONS: [Distrust; 9] = [
        Distrust::Owner,
        Distrust::NullDacl,
        Distrust::MalformedDacl,
        Distrust::UnknownAce,
        Distrust::WritableByOthers,
        Distrust::ReparsePoint,
        Distrust::LinkCount,
        Distrust::NotAFile,
        Distrust::Unreadable,
    ];

    /// `FILE_ATTRIBUTE_ARCHIVE`, `FILE_ATTRIBUTE_DIRECTORY` and
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const ARCHIVE: u32 = 0x20;
    const DIRECTORY: u32 = 0x10;
    const REPARSE: u32 = 0x400;

    fn info(attributes: u32, links: u32) -> FileInformation {
        FileInformation { attributes, links }
    }

    /// What the data folder's DACL hands down to a folder.
    fn folder_dacl() -> Vec<u8> {
        acl(&[
            ace(ACCESS_ALLOWED, 0x03, FULL, &system()),
            ace(ACCESS_ALLOWED, 0x03, FULL, &admins()),
        ])
    }

    #[test]
    fn a_store_file_is_judged_by_what_it_is_before_who_owns_it() {
        let trusted = || security(SYSTEM, Some(service_dacl()));
        assert_eq!(judge_file((info(ARCHIVE, 1), trusted()), &[]), Ok(()));
        assert_eq!(
            judge_file((info(ARCHIVE | REPARSE, 1), trusted()), &[]),
            Err(Distrust::ReparsePoint)
        );
        // A junction is a directory and a reparse point: a reparse point.
        assert_eq!(
            judge_file((info(DIRECTORY | REPARSE, 1), trusted()), &[]),
            Err(Distrust::ReparsePoint)
        );
        assert_eq!(
            judge_file((info(DIRECTORY, 1), trusted()), &[]),
            Err(Distrust::NotAFile)
        );
        for links in [0, 2, u32::MAX] {
            assert_eq!(
                judge_file((info(ARCHIVE, links), trusted()), &[]),
                Err(Distrust::LinkCount),
                "{links}"
            );
        }
        assert_eq!(
            judge_file(
                (
                    info(ARCHIVE | REPARSE, 2),
                    security("S-1-5-21-1-2-3-1001", None)
                ),
                &[]
            ),
            Err(Distrust::ReparsePoint)
        );
        assert_eq!(
            judge_file(
                (info(ARCHIVE, 1), security("S-1-5-21-1-2-3-1001", None)),
                &[]
            ),
            Err(Distrust::Owner)
        );
    }

    #[test]
    fn the_data_folder_is_judged_like_a_file_and_by_who_may_delete_in_it() {
        let trusted = || security(ADMINISTRATORS, Some(folder_dacl()));
        assert_eq!(judge_folder((info(DIRECTORY, 1), trusted()), &[]), Ok(()));
        assert_eq!(
            judge_folder((info(DIRECTORY | REPARSE, 1), trusted()), &[]),
            Err(Distrust::ReparsePoint)
        );
        assert_eq!(
            judge_folder((info(ARCHIVE, 1), trusted()), &[]),
            Err(Distrust::NotAFile)
        );
        assert_eq!(
            judge_folder(
                (
                    info(DIRECTORY, 1),
                    security("S-1-5-21-1-2-3-1001", Some(folder_dacl()))
                ),
                &[]
            ),
            Err(Distrust::Owner)
        );
        // What `C:\ProgramData` hands down: Users may add files and
        // subfolders in it.
        let mut aces = vec![
            ace(ACCESS_ALLOWED, 0x13, FULL, &system()),
            ace(ACCESS_ALLOWED, 0x13, READ_EXECUTE, &users()),
        ];
        aces.push(ace(ACCESS_ALLOWED, 0x12, 0x0000_0116, &users()));
        assert_eq!(
            judge_folder(
                (info(DIRECTORY, 1), security(SYSTEM, Some(acl(&aces)))),
                &[]
            ),
            Err(Distrust::WritableByOthers)
        );
        // Deleting what is in it is enough on a folder, not on a file.
        let delete_child = acl(&[ace(ACCESS_ALLOWED, 0, DELETE_CHILD, &users())]);
        assert_eq!(
            judge_folder(
                (
                    info(DIRECTORY, 1),
                    security(SYSTEM, Some(delete_child.clone()))
                ),
                &[]
            ),
            Err(Distrust::WritableByOthers)
        );
        assert_eq!(
            judge_file(
                (info(ARCHIVE, 1), security(SYSTEM, Some(delete_child))),
                &[]
            ),
            Ok(())
        );
    }

    /// What the installer says of a file or, if `folder`, of the data folder,
    /// with `extra` after the service's DACL, on a computer whose
    /// Administrators are `members`.
    fn installer_says(folder: bool, extra: Vec<u8>, members: &[&str]) -> Result<(), Distrust> {
        let found = security(SYSTEM, Some(service_dacl_and(extra)));
        let list = || Ok(members.iter().map(|&sid| sid.to_owned()).collect());
        allowing_administrators(list, |writers| {
            if folder {
                judge_folder((info(DIRECTORY, 1), found.clone()), writers)
            } else {
                judge_file((info(ARCHIVE, 1), found.clone()), writers)
            }
        })
        .expect("the members are listed")
    }

    #[test]
    fn the_installer_lets_only_direct_administrators_write() {
        const A_USER: &str = "S-1-5-21-1-2-3-1001";
        const ANOTHER: &str = "S-1-5-21-1-2-3-1002";
        // What Explorer's "Continue" adds.
        let explorer = || ace(ACCESS_ALLOWED, 0x03, FULL, &a_user());
        for folder in [true, false] {
            assert_eq!(
                installer_says(folder, explorer(), &[ANOTHER, A_USER]),
                Ok(())
            );
            for members in [&[][..], &[ANOTHER]] {
                assert_eq!(
                    installer_says(folder, explorer(), members),
                    Err(Distrust::WritableByOthers),
                    "{members:?}"
                );
            }
            // Not even if someone made them members.
            for group in [users(), sid(1, &[0]), sid(5, &[11])] {
                assert_eq!(
                    installer_says(folder, ace(ACCESS_ALLOWED, 0, FULL, &group), &EVERY_USER),
                    Err(Distrust::WritableByOthers),
                    "{group:?}"
                );
            }
        }
    }

    #[test]
    fn an_administrators_own_account_may_write_but_not_own() {
        let owner = "S-1-5-21-1-2-3-1001";
        assert_eq!(
            allowing_administrators(
                || Ok(vec![owner.to_owned()]),
                |writers| judge_file(
                    (info(ARCHIVE, 1), security(owner, Some(service_dacl()))),
                    writers
                )
            )
            .expect("tells"),
            Err(Distrust::Owner)
        );
    }

    #[test]
    fn administrators_are_listed_only_if_someone_else_may_write() {
        for verdict in REASONS
            .into_iter()
            .filter(|&reason| reason != Distrust::WritableByOthers)
            .map(Err)
            .chain([Ok(())])
        {
            let list = || panic!("listed for {verdict:?}");
            let found = allowing_administrators(list, |_| verdict).expect("tells");
            assert_eq!(found, verdict);
        }
    }

    #[test]
    fn administrators_that_cant_be_listed_are_an_error_and_not_distrust() {
        let error = allowing_administrators(
            || Err(io::Error::other("no answer")),
            |_| Err(Distrust::WritableByOthers),
        )
        .expect_err("it can't tell");
        let text = error.to_string();
        assert!(
            text.contains("administrators") && text.contains("no answer"),
            "{text}"
        );
    }

    #[test]
    fn only_an_unreadable_file_may_pass_later() {
        for reason in REASONS {
            assert_eq!(
                reason.is_definite(),
                reason != Distrust::Unreadable,
                "{reason:?}"
            );
        }
    }

    #[test]
    fn reasons_name_no_account() {
        for reason in REASONS {
            let text = reason.to_string();
            assert!(!text.is_empty() && !text.contains("S-1-"), "{text}");
        }
    }

    /// A fresh folder named after a test, under the system's temporary
    /// folder, deleted when dropped.
    struct Sandbox(std::path::PathBuf);

    impl Sandbox {
        fn new(test_name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-file-trust-unit-tests")
                .join(format!("{test_name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The journal's name.
    fn journal() -> String {
        format!("{DB_FILE_NAME}{JOURNAL_SUFFIX}")
    }

    #[test]
    fn files_this_user_made_are_held_but_not_trusted() {
        let sandbox = Sandbox::new("this-user");
        for name in [DB_FILE_NAME.to_owned(), journal()] {
            std::fs::write(sandbox.0.join(name), b"x").expect("writes");
        }
        let held = StoreFiles::hold(&sandbox.0).expect("holds them");
        assert_eq!(held.files.len(), 2);
        // Tests don't run as `SYSTEM`; an elevated one's files are owned by
        // Administrators, but the temporary folder lets this user write
        // them.
        let found = held.check();
        assert!(
            matches!(found, Err(Distrust::Owner | Distrust::WritableByOthers)),
            "{found:?}"
        );
    }

    #[test]
    fn a_missing_data_folder_cant_be_held() {
        let sandbox = Sandbox::new("missing");
        assert_eq!(
            StoreFiles::hold(&sandbox.0.join("not-yet")).map(drop),
            Err(Distrust::Unreadable)
        );
    }

    #[test]
    fn a_store_file_in_use_is_an_error_and_not_distrust() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let sandbox = Sandbox::new("in-use");
        let db = sandbox.0.join(DB_FILE_NAME);
        std::fs::write(&db, b"x").expect("writes");
        let _in_use = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&db)
            .expect("opens it for itself alone");

        let mut held = StoreFiles::hold_folder(&sandbox.0).expect("holds the folder");
        let error = held.hold_files(&sandbox.0).expect_err("it is in use");

        assert_eq!(error.path, db);
        // `ERROR_SHARING_VIOLATION`.
        assert_eq!(error.source.raw_os_error(), Some(32));
    }

    #[test]
    fn a_store_file_whose_dacl_denies_reading_it_is_refused_for_good() {
        let sandbox = Sandbox::new("shut");
        let db = sandbox.0.join(DB_FILE_NAME);
        std::fs::write(&db, b"x").expect("writes");
        let denied = std::process::Command::new("icacls")
            .arg(&db)
            .args(["/deny", "*S-1-1-0:(RD)"])
            .output()
            .expect("runs icacls");
        assert!(denied.status.success(), "{denied:?}");

        let mut held = StoreFiles::hold_folder(&sandbox.0).expect("holds the folder");
        let error = held.hold_files(&sandbox.0).expect_err("it can't be read");

        assert_eq!(error.source.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(
            refusal_unopened(&db).expect("tells"),
            Some(Distrust::Unreadable)
        );
        assert_eq!(
            refusal_unopened(&sandbox.0.join("missing")).expect("tells"),
            None
        );
    }

    #[test]
    fn a_data_folder_that_is_a_junction_is_held_as_itself_and_refused() {
        let sandbox = Sandbox::new("junction");
        let target = sandbox.0.join("target");
        std::fs::create_dir_all(&target).expect("creates the target");
        std::fs::write(target.join(DB_FILE_NAME), b"x").expect("writes");
        let link = sandbox.0.join("link");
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
        let held = StoreFiles::hold(&link).expect("holds the junction");
        assert!(held.files.is_empty(), "nothing is opened through it");
        assert_eq!(held.check(), Err(Distrust::ReparsePoint));
        drop(held);
        // Removing the junction leaves its target alone.
        std::fs::remove_dir(&link).expect("removes the junction");
    }

    #[test]
    fn releasing_the_journal_keeps_the_rest_held() {
        let sandbox = Sandbox::new("release");
        for name in [DB_FILE_NAME.to_owned(), journal()] {
            std::fs::write(sandbox.0.join(name), b"x").expect("writes");
        }
        let mut held = StoreFiles::hold(&sandbox.0).expect("holds them");
        assert!(
            std::fs::rename(sandbox.0.join(journal()), sandbox.0.join("moved")).is_err(),
            "a held journal can't be moved"
        );
        held.release_journal();
        std::fs::rename(sandbox.0.join(journal()), sandbox.0.join("moved"))
            .expect("a released journal can be moved");
        assert!(
            std::fs::remove_file(sandbox.0.join(DB_FILE_NAME)).is_err(),
            "the database is still held"
        );
    }
}
