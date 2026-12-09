// SPDX-License-Identifier: MIT OR Apache-2.0

//! Terminal Services sessions: which one is at the console, and the token
//! of the user signed in to it.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::{FALSE, HANDLE};
use windows_sys::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};

use crate::security::Token;

/// What `WTSGetActiveConsoleSessionId` returns when no session is attached
/// to the console, as while sessions switch.
const NO_SESSION: u32 = 0xFFFF_FFFF;

/// The id of the session attached to the physical console, from
/// `WTSGetActiveConsoleSessionId`, or `None` if none is, as during a switch
/// between sessions.
#[must_use]
pub fn active_console_session_id() -> Option<u32> {
    // SAFETY: `WTSGetActiveConsoleSessionId` takes no argument and can't
    // fail; it reports "no session" as `0xFFFFFFFF`.
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    (session != NO_SESSION).then_some(session)
}

/// The primary token of the user signed in to session `session_id`, from
/// `WTSQueryUserToken`.
///
/// Only a caller running as `LocalSystem` with `SeTcbPrivilege`, such as
/// the installed service, may call it; any other gets an error.
///
/// # Errors
///
/// Returns the Win32 error: `ERROR_NO_TOKEN` when no user is signed in to
/// the session, `ERROR_PRIVILEGE_NOT_HELD` when the caller isn't
/// `LocalSystem`.
pub fn user_token(session_id: u32) -> io::Result<Token> {
    let mut raw: HANDLE = ptr::null_mut();
    // SAFETY: `raw` is a valid place for the token handle, which the caller
    // then owns; the session id is a plain value.
    let queried = unsafe { WTSQueryUserToken(session_id, &raw mut raw) };
    if queried == FALSE {
        return Err(io::Error::last_os_error());
    }
    Token::from_raw(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_token_needs_local_system() {
        // Tests don't run as `LocalSystem`, so this is refused, never a
        // token of another user. Under `LocalSystem` it would succeed.
        if crate::security::current_process_sid().expect("a SID") != "S-1-5-18" {
            let session = active_console_session_id().unwrap_or(0);
            assert!(user_token(session).is_err());
        }
    }
}
