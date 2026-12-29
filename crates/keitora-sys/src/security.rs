// SPDX-License-Identifier: MIT OR Apache-2.0

//! Security descriptors, built from text in the Security Descriptor
//! Definition Language (SDDL); access tokens: whose a process is, in which
//! session it runs and whom it makes the owner of what it creates; who owns
//! a file and its DACL, read by path or by handle, and setting a DACL by
//! handle; and who owns a kernel object, such as a pipe, open by handle.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FALSE, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetTokenInformation,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    SetKernelObjectSecurity, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenSessionId,
    TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::process::ProcessHandle;

/// A security descriptor that Windows allocated from an SDDL string, freed
/// when it is dropped.
///
/// It is read-only once built, so it can be shared and moved between threads.
#[derive(Debug)]
pub struct SecurityDescriptor {
    /// Memory from `LocalAlloc`, never null.
    raw: PSECURITY_DESCRIPTOR,
}

// SAFETY: the descriptor is never written after `ConvertStringSecurityDescriptor
// ToSecurityDescriptorW` returns, and `LocalFree` may be called from any
// thread, so sharing and moving the owner is sound.
unsafe impl Send for SecurityDescriptor {}
// SAFETY: see the `Send` impl; every method takes `&self` and only reads.
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    /// Builds a security descriptor from `sddl`, such as
    /// `D:P(A;;FA;;;SY)`.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] if `sddl` has a NUL, or the
    /// Win32 error if Windows can't parse it.
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        if sddl.contains('\0') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "an SDDL string can't contain NUL",
            ));
        }
        let wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let mut raw: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that lives past the
        // call; `raw` is a valid place for the output pointer; the size out
        // parameter is optional and passed as null.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &raw mut raw,
                ptr::null_mut(),
            )
        };
        if converted == FALSE || raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { raw })
    }

    /// A `SECURITY_ATTRIBUTES` that points to this descriptor and isn't
    /// inherited by child processes. It borrows the descriptor, so it must
    /// not be used after `self` is dropped.
    pub(crate) fn attributes(&self) -> io::Result<SECURITY_ATTRIBUTES> {
        let length = u32::try_from(size_of::<SECURITY_ATTRIBUTES>())
            .map_err(|_| io::Error::other("SECURITY_ATTRIBUTES is too large"))?;
        Ok(SECURITY_ATTRIBUTES {
            nLength: length,
            lpSecurityDescriptor: self.raw,
            bInheritHandle: FALSE,
        })
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: `raw` came from `ConvertStringSecurityDescriptorTo
        // SecurityDescriptorW`, which documents `LocalFree` as the way to free
        // it, and it is freed once, here.
        let _ = unsafe { LocalFree(self.raw) };
    }
}

/// Room for a `TOKEN_USER`: a `SID_AND_ATTRIBUTES` plus the SID it points to,
/// which Windows caps at `SECURITY_MAX_SID_SIZE` (68) bytes. `u64` items give
/// the buffer the alignment a `TOKEN_USER` needs.
const TOKEN_USER_WORDS: usize = 32;

/// An upper bound on the characters of a SID in text form, which is `S-`, a
/// revision, an identifier authority and up to 15 sub-authorities, each at
/// most 10 digits and a separator: 190 characters at the very most.
const MAX_SID_TEXT: usize = 256;

/// The SID of the account the current process runs as, in the text form SDDL
/// uses: `S-1-5-18` for the installed service (`SYSTEM`), the developer's own
/// SID when the service runs with `--console`.
///
/// Callers use it to name themselves in a security descriptor, so that a DACL
/// can grant the service what it needs without granting it to everyone who
/// shares its session.
///
/// # Errors
///
/// Returns the Win32 error if the process token can't be opened or read, or if
/// Windows can't turn its user's SID into text.
pub fn current_process_sid() -> io::Result<String> {
    Token::of_current_process()?.user_sid()
}

/// An access token, open for reading (`TOKEN_QUERY`), closed when dropped.
#[derive(Debug)]
pub struct Token {
    /// The token handle, never null.
    handle: OwnedHandle,
}

impl Token {
    /// Takes ownership of `raw`, a token handle that the caller owns alone,
    /// or fails if it is null.
    pub(crate) fn from_raw(raw: HANDLE) -> io::Result<Self> {
        if raw.is_null() {
            return Err(io::Error::other("Windows returned no token handle"));
        }
        // SAFETY: `raw` is an open token handle that only the caller owned
        // and now hands over, so the `OwnedHandle` is its sole owner and
        // closes it exactly once.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        Ok(Self { handle })
    }

    /// The current process's token, from `OpenProcessToken`.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error if the token can't be opened.
    pub fn of_current_process() -> io::Result<Self> {
        // SAFETY: `GetCurrentProcess` takes no argument and returns a pseudo
        // handle to the calling process that needs no closing.
        let process = unsafe { GetCurrentProcess() };
        open_process_token(process)
    }

    /// The token of the process `process` refers to, from
    /// `OpenProcessToken`. The handle must have been opened with
    /// [`ProcessAccess::Inspect`](crate::process::ProcessAccess::Inspect).
    ///
    /// # Errors
    ///
    /// Returns the Win32 error if the token can't be opened, as for some
    /// protected processes.
    pub fn of_process(process: &ProcessHandle) -> io::Result<Self> {
        open_process_token(process.raw())
    }

    /// The SID of the token's user, in the text form SDDL uses, such as
    /// `S-1-5-18` for `SYSTEM`; from `GetTokenInformation` with `TokenUser`.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error if the token can't be read, or if Windows
    /// can't turn the SID into text.
    pub fn user_sid(&self) -> io::Result<String> {
        let mut buffer = [0_u64; TOKEN_USER_WORDS];
        let length = u32::try_from(size_of_val(&buffer))
            .map_err(|_| io::Error::other("the token information buffer is too large"))?;
        let mut needed = 0_u32;
        // SAFETY: the handle is an open token with `TOKEN_QUERY`; `buffer` is
        // writable, aligned for a `TOKEN_USER` and `length` bytes long, which
        // is more than a `TOKEN_USER` and the largest SID take; `needed` is a
        // valid place for the length Windows reports.
        let read = unsafe {
            GetTokenInformation(
                self.handle.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast::<c_void>(),
                length,
                &raw mut needed,
            )
        };
        if read == FALSE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above succeeded, so it wrote a `TOKEN_USER` at the
        // start of `buffer`, which is aligned for one; the `TOKEN_USER` is
        // `Copy` and its `Sid` points into `buffer`, which outlives the
        // borrow below.
        let user = unsafe { buffer.as_ptr().cast::<TOKEN_USER>().read() };
        sid_to_text(user.User.Sid)
    }

    /// The SID the token makes the owner of the objects its process creates
    /// without naming an owner, in the text form SDDL uses; from
    /// `GetTokenInformation` with `TokenOwner`.
    ///
    /// It is usually the token's user, but an elevated administrator's token
    /// and some of `SYSTEM`'s make the Administrators group (`S-1-5-32-544`)
    /// the owner instead.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error if the token can't be read, or if Windows
    /// can't turn the SID into text.
    pub fn default_owner_sid(&self) -> io::Result<String> {
        // A `TOKEN_OWNER` is a pointer to a SID, which Windows writes after
        // it in the same buffer; the buffer of `user_sid` has room for both.
        let mut buffer = [0_u64; TOKEN_USER_WORDS];
        let length = u32::try_from(size_of_val(&buffer))
            .map_err(|_| io::Error::other("the token information buffer is too large"))?;
        let mut needed = 0_u32;
        // SAFETY: the handle is an open token with `TOKEN_QUERY`; `buffer` is
        // writable, aligned for a `TOKEN_OWNER` and `length` bytes long, more
        // than a `TOKEN_OWNER` and the largest SID take; `needed` is a valid
        // place for the length Windows reports.
        let read = unsafe {
            GetTokenInformation(
                self.handle.as_raw_handle(),
                TokenOwner,
                buffer.as_mut_ptr().cast::<c_void>(),
                length,
                &raw mut needed,
            )
        };
        if read == FALSE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the call above succeeded, so it wrote a `TOKEN_OWNER` at
        // the start of `buffer`, which is aligned for one; the `TOKEN_OWNER`
        // is `Copy` and its `Owner` points into `buffer`, which outlives the
        // borrow below.
        let owner = unsafe { buffer.as_ptr().cast::<TOKEN_OWNER>().read() };
        if owner.Owner.is_null() {
            return Err(io::Error::other("the token names no default owner"));
        }
        sid_to_text(owner.Owner)
    }

    /// The Terminal Services session the token belongs to, from
    /// `GetTokenInformation` with `TokenSessionId`.
    ///
    /// # Errors
    ///
    /// Returns the Win32 error if the token can't be read.
    pub fn session_id(&self) -> io::Result<u32> {
        let mut session: u32 = 0;
        let length =
            u32::try_from(size_of::<u32>()).map_err(|_| io::Error::other("a u32 is too large"))?;
        let mut needed = 0_u32;
        // SAFETY: the handle is an open token with `TOKEN_QUERY`; `session`
        // is a live, aligned `u32` of `length` bytes, which is what this
        // class writes; `needed` is a valid place for the length.
        let read = unsafe {
            GetTokenInformation(
                self.handle.as_raw_handle(),
                TokenSessionId,
                (&raw mut session).cast::<c_void>(),
                length,
                &raw mut needed,
            )
        };
        if read == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok(session)
    }
}

/// The token of `process`, a process handle with at least
/// `PROCESS_QUERY_LIMITED_INFORMATION` (or the current process's pseudo
/// handle), open for reading, from `OpenProcessToken`.
fn open_process_token(process: HANDLE) -> io::Result<Token> {
    let mut raw: HANDLE = ptr::null_mut();
    // SAFETY: `process` is a process handle valid for the call, and `raw` is
    // a valid place for the token handle.
    let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut raw) };
    if opened == FALSE {
        return Err(io::Error::last_os_error());
    }
    Token::from_raw(raw)
}

/// Who owns a file and who may do what with it, as
/// [`file_security`] reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSecurity {
    /// The owner's SID, in the text form SDDL uses.
    pub owner: String,
    /// The DACL, byte for byte as Windows keeps it (an `ACL` header and its
    /// ACEs), or `None` for a null DACL, which grants everyone every right.
    /// Interpreting it is the caller's: this crate has no policy.
    pub dacl: Option<Vec<u8>>,
}

/// The owner and the DACL of the file at `path`, from
/// `GetNamedSecurityInfoW` (`SE_FILE_OBJECT`, owner and DACL only). It
/// needs `READ_CONTROL` on the file, and follows a symbolic link to its
/// target.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] if `path` has a NUL; otherwise the Win32
/// error, such as `ERROR_FILE_NOT_FOUND` or `ERROR_ACCESS_DENIED`.
pub fn file_security(path: &Path) -> io::Result<FileSecurity> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a path can't contain NUL",
        ));
    }
    let wide: Vec<u16> = wide.into_iter().chain(std::iter::once(0)).collect();
    let mut owner: PSID = ptr::null_mut();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that lives past the
    // call; `owner`, `dacl` and `descriptor` are valid places for the
    // pointers Windows returns, and the group and SACL, not asked for, are
    // passed as null.
    let error = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            &raw mut dacl,
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(
            i32::try_from(error).unwrap_or(i32::MAX),
        ));
    }
    if descriptor.is_null() {
        return Err(io::Error::other(
            "GetNamedSecurityInfoW returned no security descriptor",
        ));
    }
    let read = read_owner_and_dacl(owner, dacl);
    // SAFETY: `descriptor` came from `GetNamedSecurityInfoW`, which documents
    // `LocalFree` as the way to free it, and it is freed once, here, after
    // the last use of `owner` and `dacl`, which point into it.
    let _ = unsafe { LocalFree(descriptor) };
    read
}

/// The owner and the DACL of the file or directory `handle` refers to, from
/// `GetSecurityInfo` (`SE_FILE_OBJECT`, owner and DACL only). The handle
/// needs `READ_CONTROL`.
///
/// Unlike [`file_security`], which opens the file again by its path, it
/// reads the very object the handle holds open: a file swapped, renamed or
/// replaced by a link after the handle was opened isn't what is read.
///
/// # Errors
///
/// Returns the Win32 error, such as `ERROR_ACCESS_DENIED` for a handle
/// without `READ_CONTROL`, or an error if the descriptor has no owner or
/// Windows can't turn its SID into text.
pub fn handle_file_security(handle: BorrowedHandle<'_>) -> io::Result<FileSecurity> {
    let mut owner: PSID = ptr::null_mut();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `handle` is open for the call; `owner`, `dacl` and
    // `descriptor` are valid places for the pointers Windows returns, and the
    // group and SACL, not asked for, are passed as null.
    let error = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            ptr::null_mut(),
            &raw mut dacl,
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(
            i32::try_from(error).unwrap_or(i32::MAX),
        ));
    }
    if descriptor.is_null() {
        return Err(io::Error::other(
            "GetSecurityInfo returned no security descriptor",
        ));
    }
    let read = read_owner_and_dacl(owner, dacl);
    // SAFETY: `descriptor` came from `GetSecurityInfo`, which documents
    // `LocalFree` as the way to free it, and it is freed once, here, after
    // the last use of `owner` and `dacl`, which point into it.
    let _ = unsafe { LocalFree(descriptor) };
    read
}

/// Replaces the DACL of the object `handle` refers to with the DACL of
/// `descriptor`, from `SetKernelObjectSecurity` (`DACL_SECURITY_INFORMATION`
/// only). The handle needs `WRITE_DAC`.
///
/// The DACL is written as given, with its control flags: protected (`P` in
/// SDDL) or not, auto-inherited (`AI`) or not, and each ACE's flags,
/// `INHERITED_ACE` (`ID`) included. Nothing is inherited from the object's
/// parent, and nothing is propagated to its children: a caller that changes
/// a folder's inheritable ACEs sets its children itself. The owner, group
/// and SACL are left as they are.
///
/// # Errors
///
/// Returns the Win32 error, such as `ERROR_ACCESS_DENIED` for a handle
/// without `WRITE_DAC`.
pub fn set_dacl(handle: BorrowedHandle<'_>, descriptor: &SecurityDescriptor) -> io::Result<()> {
    // SAFETY: `handle` is open for the call, and `descriptor.raw` is a valid
    // self-relative security descriptor that `descriptor` keeps alive past
    // the call, which only reads it.
    let set = unsafe {
        SetKernelObjectSecurity(
            handle.as_raw_handle(),
            DACL_SECURITY_INFORMATION,
            descriptor.raw,
        )
    };
    if set == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Who owns a kernel object and its primary group, as [`object_owner`]
/// reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectOwner {
    /// The owner's SID, in the text form SDDL uses.
    pub owner: String,
    /// The primary group's SID, in the text form SDDL uses.
    pub group: String,
}

/// The owner and the primary group of the object `handle` refers to, such as
/// a named pipe a client opened; from `GetSecurityInfo` (`SE_KERNEL_OBJECT`,
/// owner and group only). The handle needs `READ_CONTROL`, which
/// [`CLIENT_ACCESS`](crate::named_pipe::CLIENT_ACCESS) includes.
///
/// Windows sets the owner when the object is created: the creator's default
/// owner ([`Token::default_owner_sid`]), or one it names, which must be its
/// own user or one of its groups that may own objects unless it holds
/// `SeRestorePrivilege`. The primary group is the creator's default one, or
/// any SID the creator names.
///
/// # Errors
///
/// Returns the Win32 error, such as `ERROR_ACCESS_DENIED` for a handle
/// without `READ_CONTROL`, or an error if the descriptor has no owner or no
/// group, or Windows can't turn a SID into text.
pub fn object_owner(handle: BorrowedHandle<'_>) -> io::Result<ObjectOwner> {
    let mut owner: PSID = ptr::null_mut();
    let mut group: PSID = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `handle` is open for the call; `owner`, `group` and
    // `descriptor` are valid places for the pointers Windows returns, and the
    // DACL and SACL, not asked for, are passed as null.
    let error = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION,
            &raw mut owner,
            &raw mut group,
            ptr::null_mut(),
            ptr::null_mut(),
            &raw mut descriptor,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(
            i32::try_from(error).unwrap_or(i32::MAX),
        ));
    }
    if descriptor.is_null() {
        return Err(io::Error::other(
            "GetSecurityInfo returned no security descriptor",
        ));
    }
    let read = read_owner_and_group(owner, group);
    // SAFETY: `descriptor` came from `GetSecurityInfo`, which documents
    // `LocalFree` as the way to free it, and it is freed once, here, after
    // the last use of `owner` and `group`, which point into it.
    let _ = unsafe { LocalFree(descriptor) };
    read
}

/// The owner's and the group's SIDs as text. Both point into a security
/// descriptor that stays alive for the call, and may be null.
fn read_owner_and_group(owner: PSID, group: PSID) -> io::Result<ObjectOwner> {
    if owner.is_null() || group.is_null() {
        return Err(io::Error::other(
            "the object's security descriptor has no owner or no group",
        ));
    }
    Ok(ObjectOwner {
        owner: sid_to_text(owner)?,
        group: sid_to_text(group)?,
    })
}

/// The owner's SID as text and a copy of the DACL's bytes. `owner` and
/// `dacl` point into a security descriptor that stays alive for the call;
/// `dacl` may be null.
fn read_owner_and_dacl(owner: PSID, dacl: *const ACL) -> io::Result<FileSecurity> {
    if owner.is_null() {
        return Err(io::Error::other(
            "the file's security descriptor has no owner",
        ));
    }
    let owner = sid_to_text(owner)?;
    if dacl.is_null() {
        return Ok(FileSecurity { owner, dacl: None });
    }
    // SAFETY: `dacl` is a non-null pointer to the `ACL` header of the
    // descriptor's DACL, alive for the call. A self-relative descriptor
    // doesn't promise the header's alignment, so it is read unaligned.
    let header = unsafe { dacl.read_unaligned() };
    let size = usize::from(header.AclSize);
    if size < size_of::<ACL>() {
        return Err(io::Error::other(
            "the file's DACL is shorter than its header",
        ));
    }
    // SAFETY: an ACL is `AclSize` bytes long from its header, all inside the
    // descriptor, which stays alive while the slice is copied below.
    let bytes = unsafe { std::slice::from_raw_parts(dacl.cast::<u8>(), size) };
    Ok(FileSecurity {
        owner,
        dacl: Some(bytes.to_vec()),
    })
}

/// `sid` in the text form SDDL uses.
///
/// `sid` must point to a valid SID that stays alive for the call.
pub(crate) fn sid_to_text(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: `sid` is valid for the call, as the caller of this function says,
    // and `text` is a valid place for the string Windows allocates.
    let converted = unsafe { ConvertSidToStringSidW(sid, &raw mut text) };
    if converted == FALSE || text.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut units: Vec<u16> = Vec::new();
    let mut terminated = false;
    for offset in 0..MAX_SID_TEXT {
        let location = text.wrapping_add(offset);
        // SAFETY: `text` is a NUL-terminated UTF-16 string that
        // `ConvertSidToStringSidW` allocated, and the loop stops at its NUL,
        // so every read is inside that string.
        let unit = unsafe { location.read() };
        if unit == 0 {
            terminated = true;
            break;
        }
        units.push(unit);
    }
    // SAFETY: `text` came from `ConvertSidToStringSidW`, which documents
    // `LocalFree` as the way to free it, and it is freed once, here.
    let _ = unsafe { LocalFree(text.cast::<c_void>()) };
    if !terminated {
        return Err(io::Error::other(
            "ConvertSidToStringSidW returned an unterminated string",
        ));
    }
    String::from_utf16(&units).map_err(|_| io::Error::other("a SID's text isn't valid UTF-16"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_descriptor_from_valid_sddl() {
        let descriptor = SecurityDescriptor::from_sddl("D:P(A;;FA;;;SY)").expect("valid SDDL");
        let attributes = descriptor.attributes().expect("attributes");
        assert!(!attributes.lpSecurityDescriptor.is_null());
        assert_eq!(attributes.bInheritHandle, FALSE);
    }

    #[test]
    fn rejects_invalid_sddl() {
        assert!(SecurityDescriptor::from_sddl("not sddl").is_err());
        assert!(SecurityDescriptor::from_sddl("D:P(A;;FA;;;SY)\0").is_err());
    }

    #[test]
    fn reads_the_sid_of_the_current_process() {
        let sid = current_process_sid().expect("the process has a user SID");
        assert!(sid.starts_with("S-1-"), "{sid} doesn't look like a SID");
        assert!(sid.len() > 8, "{sid} is too short for a user SID");
        // It names a trustee Windows accepts in a DACL.
        SecurityDescriptor::from_sddl(&format!("D:P(A;;FA;;;{sid})"))
            .expect("the SID works as an SDDL trustee");
    }

    #[test]
    fn a_process_handle_gives_the_same_token_user_and_session() {
        use crate::process::{ProcessAccess, current_process_id};
        let own = Token::of_current_process().expect("opens");
        let process = ProcessHandle::open(current_process_id(), ProcessAccess::Inspect)
            .expect("opens the process");
        let through_handle = Token::of_process(&process).expect("opens the token");
        assert_eq!(
            own.user_sid().expect("reads"),
            through_handle.user_sid().expect("reads")
        );
        assert_eq!(
            own.session_id().expect("reads"),
            through_handle.session_id().expect("reads")
        );
    }

    #[test]
    fn a_files_owner_and_dacl_are_read() {
        let path =
            std::env::temp_dir().join(format!("keitora-sys-file-security-{}", std::process::id()));
        std::fs::write(&path, b"x").expect("writes the file");
        let security = file_security(&path);
        let _ = std::fs::remove_file(&path);
        let security = security.expect("reads the file's security");
        assert!(security.owner.starts_with("S-1-"), "{}", security.owner);
        let dacl = security.dacl.expect("a temporary file has a DACL");
        // The header: revision 2 or 4, then its size, which is the copy's.
        assert!(matches!(dacl.first(), Some(2 | 4)), "{dacl:?}");
        let size = u16::from_le_bytes([dacl[2], dacl[3]]);
        assert_eq!(usize::from(size), dacl.len());
    }

    #[test]
    fn a_missing_file_or_a_nul_has_no_security() {
        let missing = std::env::temp_dir().join("keitora-sys-no-such-file-2727");
        assert_eq!(
            file_security(&missing).expect_err("missing").raw_os_error(),
            Some(2)
        );
        assert_eq!(
            file_security(Path::new("a\0b")).expect_err("NUL").kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn the_default_owner_is_the_user_or_the_administrators() {
        let token = Token::of_current_process().expect("opens");
        let owner = token.default_owner_sid().expect("reads");
        let user = token.user_sid().expect("reads");
        assert!(
            owner == user || owner == "S-1-5-32-544",
            "{owner} is neither the user {user} nor the Administrators"
        );
    }

    /// Serves a pipe named `name` protected by `sddl`, opens it as a client
    /// and reads who owns it.
    fn owner_of_a_pipe(name: &str, sddl: Option<&str>) -> io::Result<ObjectOwner> {
        use std::os::windows::io::AsHandle as _;

        use tokio::net::windows::named_pipe::ServerOptions;

        use crate::named_pipe::{CLIENT_ACCESS, create_server, open_client};

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .expect("a runtime");
        runtime.block_on(async {
            let options = ServerOptions::new();
            let _server = match sddl {
                Some(sddl) => {
                    let security = SecurityDescriptor::from_sddl(sddl).expect("valid SDDL");
                    create_server(&options, name, &security).expect("the server")
                }
                None => options.create(name).expect("the server"),
            };
            let client = open_client(name, CLIENT_ACCESS).expect("the client");
            object_owner(client.as_handle())
        })
    }

    #[test]
    fn a_pipe_is_owned_by_its_creators_default_owner() {
        let name = format!(r"\\.\pipe\keitora-sys-owner-{}", std::process::id());
        let owner = owner_of_a_pipe(&name, None).expect("reads the pipe's owner");
        let token = Token::of_current_process().expect("opens");
        assert_eq!(owner.owner, token.default_owner_sid().expect("reads"));
        assert!(owner.group.starts_with("S-1-"), "{}", owner.group);
    }

    #[test]
    fn a_creator_may_name_any_group_but_only_an_owner_it_holds() {
        let sid = current_process_sid().expect("a SID");
        // Any group goes, `SYSTEM` included: the group proves nothing alone.
        let name = format!(r"\\.\pipe\keitora-sys-group-{}", std::process::id());
        let owner = owner_of_a_pipe(&name, Some(&format!("O:{sid}G:SYD:P(A;;FA;;;{sid})")))
            .expect("reads the pipe's owner");
        assert_eq!(owner.owner, sid);
        assert_eq!(owner.group, "S-1-5-18");

        // But not `SYSTEM` as the owner, which this process doesn't hold.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .expect("a runtime");
        let created = runtime.block_on(async {
            let name = format!(r"\\.\pipe\keitora-sys-system-owner-{}", std::process::id());
            let security = SecurityDescriptor::from_sddl(&format!("O:SYG:SYD:P(A;;FA;;;{sid})"))
                .expect("valid SDDL");
            crate::named_pipe::create_server(
                &tokio::net::windows::named_pipe::ServerOptions::new(),
                &name,
                &security,
            )
            .map(drop)
        });
        // ERROR_INVALID_OWNER
        assert_eq!(created.expect_err("not ours").raw_os_error(), Some(1307));
    }

    #[test]
    fn a_handle_without_read_control_has_no_owner_to_read() {
        use std::os::windows::io::AsHandle as _;

        use tokio::net::windows::named_pipe::ServerOptions;

        use crate::named_pipe::open_client;

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .expect("a runtime");
        let error = runtime.block_on(async {
            let name = format!(
                r"\\.\pipe\keitora-sys-no-read-control-{}",
                std::process::id()
            );
            let _server = ServerOptions::new().create(&name).expect("the server");
            // `FILE_READ_DATA | SYNCHRONIZE`, without `READ_CONTROL`.
            let client = open_client(&name, 0x0010_0001).expect("the client");
            object_owner(client.as_handle()).expect_err("no READ_CONTROL")
        });
        assert_eq!(error.raw_os_error(), Some(5));
    }

    #[test]
    fn a_null_token_handle_is_refused() {
        assert!(Token::from_raw(ptr::null_mut()).is_err());
    }

    #[test]
    fn the_sid_is_the_same_every_time() {
        let first = current_process_sid().expect("a SID");
        let second = current_process_sid().expect("a SID");
        assert_eq!(first, second);
    }
    #[test]
    fn a_dacl_set_by_handle_is_written_as_given_and_read_back_by_handle() {
        use std::os::windows::io::AsHandle as _;

        use crate::file_system::{ItselfAccess, open_itself};

        let root =
            std::env::temp_dir().join(format!("keitora-sys-set-dacl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("creates the folder");
        let file = root.join("file.txt");
        std::fs::write(&file, b"x").expect("writes the file");
        let sid = current_process_sid().expect("a SID");
        // Its creator's default owner: this user, or Administrators when
        // elevated.
        let owner_before = file_security(&file).map(|security| security.owner);
        // An ACE flagged as inherited (`ID`) keeps its flag: nothing is
        // recomputed from the parent.
        let descriptor =
            SecurityDescriptor::from_sddl(&format!("D:(A;ID;FA;;;{sid})")).expect("valid SDDL");
        let read = open_itself(&file, ItselfAccess::ChangeDacl).and_then(|held| {
            set_dacl(held.as_handle(), &descriptor)?;
            handle_file_security(held.as_handle())
        });
        let by_path = file_security(&file);
        let without_write_dac = open_itself(&file, ItselfAccess::ReadSecurity)
            .and_then(|held| set_dacl(held.as_handle(), &descriptor));
        let _ = std::fs::remove_dir_all(&root);

        let read = read.expect("sets and reads the DACL");
        assert_eq!(
            read.owner,
            owner_before.expect("reads the owner before"),
            "the owner is left as it was"
        );
        let dacl = read.dacl.clone().expect("a DACL");
        assert_eq!(u16::from_le_bytes([dacl[4], dacl[5]]), 1, "{dacl:?}");
        // ACCESS_ALLOWED_ACE_TYPE, INHERITED_ACE, FILE_ALL_ACCESS.
        assert_eq!(dacl.get(8..14), Some(&[0, 0x10, 36, 0, 0xFF, 0x01][..]));
        assert_eq!(by_path.expect("reads by path"), read);
        // ERROR_ACCESS_DENIED
        assert_eq!(
            without_write_dac.expect_err("no WRITE_DAC").raw_os_error(),
            Some(5)
        );
    }
}
