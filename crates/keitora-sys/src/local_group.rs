// SPDX-License-Identifier: MIT OR Apache-2.0

//! This computer's local groups: who the administrators are.

use std::ffi::c_void;
use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::FALSE;
use windows_sys::Win32::NetworkManagement::NetManagement::{
    LOCALGROUP_MEMBERS_INFO_0, NetApiBufferFree, NetLocalGroupGetMembers,
};
use windows_sys::Win32::Security::{
    CreateWellKnownSid, LookupAccountSidW, SID_NAME_USE, WinBuiltinAdministratorsSid,
};

use crate::security::sid_to_text;

/// The size of the largest SID, in bytes (`SECURITY_MAX_SID_SIZE`).
const MAX_SID: usize = 68;

/// Room for an account's or a domain's name, in UTF-16 units: more than the 256
/// characters a local group's may have.
const MAX_NAME: usize = 512;

/// Asks `NetLocalGroupGetMembers` for every member at once
/// (`MAX_PREFERRED_LENGTH`).
const EVERY_MEMBER: u32 = u32::MAX;

/// The SIDs, as text, of the direct members of this computer's Administrators
/// group, accounts and groups alike, from `NetLocalGroupGetMembers`.
///
/// The group is found by its SID, as its name depends on Windows' language. The
/// members are only asked for as SIDs, which this computer keeps, so that none
/// has to be looked up in a domain.
///
/// # Errors
///
/// The Win32 error of the call that failed, or an error if the list came
/// incomplete.
pub fn administrators() -> io::Result<Vec<String>> {
    let group = administrators_name()?;
    let mut buffer = NetBuffer(ptr::null_mut());
    let (mut read, mut total) = (0_u32, 0_u32);
    // SAFETY: a null server is this computer; `group` is a NUL-terminated
    // UTF-16 string that lives past the call; `buffer.0`, `read` and `total` are
    // valid places for what the call writes, and `buffer` frees the memory it
    // allocates; no resume handle is passed (null).
    let status = unsafe {
        NetLocalGroupGetMembers(
            ptr::null(),
            group.as_ptr(),
            0,
            &raw mut buffer.0,
            EVERY_MEMBER,
            &raw mut read,
            &raw mut total,
            ptr::null_mut(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(
            i32::try_from(status).unwrap_or(i32::MAX),
        ));
    }
    if read != total || (read > 0 && buffer.0.is_null()) {
        return Err(io::Error::other("the list of members came incomplete"));
    }
    let entries = buffer.0.cast::<LOCALGROUP_MEMBERS_INFO_0>();
    let count = usize::try_from(read).map_err(|_| io::Error::other("too many members"))?;
    let mut members = Vec::new();
    for index in 0..count {
        // SAFETY: the call filled the buffer with `read` entries of level 0,
        // aligned for them, and `index` is below that count.
        let entry = unsafe { entries.wrapping_add(index).read() };
        // The SID is in the same buffer, which is freed after the loop.
        members.push(sid_to_text(entry.lgrmi0_sid)?);
    }
    Ok(members)
}

/// The name of the Administrators group in this Windows' language, as a
/// NUL-terminated UTF-16 string, from `LookupAccountSidW`.
fn administrators_name() -> io::Result<Vec<u16>> {
    // `u32` items give the SID its alignment.
    let mut sid = [0_u32; MAX_SID.div_ceil(4)];
    let mut sid_size =
        u32::try_from(size_of_val(&sid)).map_err(|_| io::Error::other("a buffer too large"))?;
    let sid = sid.as_mut_ptr().cast::<c_void>();
    // SAFETY: `sid` is writable for `sid_size` bytes and aligned for a SID; this
    // well-known SID needs no domain (null).
    let created = unsafe {
        CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            ptr::null_mut(),
            sid,
            &raw mut sid_size,
        )
    };
    if created == FALSE {
        return Err(io::Error::last_os_error());
    }
    let mut name = vec![0_u16; MAX_NAME];
    let mut domain = vec![0_u16; MAX_NAME];
    let size = u32::try_from(MAX_NAME).map_err(|_| io::Error::other("a buffer too large"))?;
    let (mut name_size, mut domain_size) = (size, size);
    let mut kind: SID_NAME_USE = 0;
    // SAFETY: a null system is this computer; `sid` is the valid SID made above;
    // `name` and `domain` are writable for the sizes given; all of them, and the
    // places for the sizes and the kind, live past the call.
    let found = unsafe {
        LookupAccountSidW(
            ptr::null(),
            sid,
            name.as_mut_ptr(),
            &raw mut name_size,
            domain.as_mut_ptr(),
            &raw mut domain_size,
            &raw mut kind,
        )
    };
    if found == FALSE {
        return Err(io::Error::last_os_error());
    }
    // It ends with a NUL that the size doesn't count, and the buffer is all
    // NULs after it.
    Ok(name)
}

/// Memory that a network management function allocated for its caller to free,
/// or null; freed when dropped.
struct NetBuffer(*mut u8);

impl Drop for NetBuffer {
    fn drop(&mut self) {
        // SAFETY: the pointer is null, which is allowed, or came from
        // `NetLocalGroupGetMembers`, whose documentation asks for this call;
        // this value owns it alone and frees it once, here.
        let _ = unsafe { NetApiBufferFree(self.0.cast::<c_void>()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_administrators_as_sids() {
        let members = administrators().expect("lists them");
        // Windows doesn't let its built-in Administrator, whose SID ends in 500,
        // leave the group.
        assert!(
            members
                .iter()
                .any(|sid| sid.starts_with("S-1-5-21-") && sid.ends_with("-500")),
            "{members:?}"
        );
        assert!(
            members.iter().all(|sid| sid.starts_with("S-1-")),
            "{members:?}"
        );
    }
}
