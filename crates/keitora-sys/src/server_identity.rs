// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whom a client of Keitora's pipe trusts to serve it: the rule the desktop
//! app and the native messaging host share (ADR-0021).
//!
//! A standard user can create a pipe named `\\.\pipe\keitora` while the
//! service is stopped (#7), so a client checks who created the pipe it
//! opened before it writes anything to it. It reads the pipe's owner and
//! primary group from the opened handle ([`object_owner`]), which leaves no
//! gap between the check and the connection that is used.
//!
//! This module calls no Win32 function itself and holds no `unsafe` code: it
//! combines [`object_owner`] and [`Token`]. It lives here so that both
//! clients apply one rule, not two copies of it. Which identity a client
//! asks for is its own decision, made when it is built.

use std::io;
use std::os::windows::io::BorrowedHandle;

use crate::security::{ObjectOwner, Token, object_owner};

/// The SID of `SYSTEM`.
const SYSTEM_SID: &str = "S-1-5-18";

/// The SID of the built-in Administrators group.
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// Who a pipe's server must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerIdentity {
    /// The installed service: the server's process runs as `SYSTEM`.
    LocalSystem,
    /// The server's process runs as the same user as the client
    /// (`keitora-service --console` in development, and tests).
    CurrentUser,
}

impl ServerIdentity {
    /// Whether the server of the pipe whose client end is `pipe` is this
    /// identity, judged by the owner and primary group of the pipe.
    ///
    /// `pipe` needs `READ_CONTROL`, which
    /// [`CLIENT_ACCESS`](crate::named_pipe::CLIENT_ACCESS) includes. Anything
    /// that can't be read counts as untrusted.
    #[must_use]
    pub fn serves(self, pipe: BorrowedHandle<'_>) -> bool {
        let Ok(owner) = object_owner(pipe) else {
            return false;
        };
        match self {
            Self::LocalSystem => is_local_system(&owner),
            Self::CurrentUser => own_identity()
                .is_ok_and(|(user, default_owner)| is_current_user(&owner, &user, &default_owner)),
        }
    }
}

/// Whether a pipe owned as `pipe` was created by `SYSTEM`, as the installed
/// service's pipe is.
///
/// Windows makes the owner of a new object its creator's default owner, or
/// one the creator names, which must be its own user or one of its groups
/// that may own objects, unless it holds `SeRestorePrivilege`
/// ([`object_owner`]). A `SYSTEM` process owns what it creates as `SYSTEM` or
/// as the Administrators group, depending on how it was started, and stamps
/// `SYSTEM` as the primary group. So:
///
/// - the owner must be `SYSTEM` or the Administrators group, which no
///   process of a standard user, nor an administrator's unelevated one, can
///   make it: this is what keeps the user's own programs out;
/// - the primary group must be `SYSTEM`, which an elevated administrator's
///   process doesn't stamp by default: it tells the service from, say, a
///   development server run as an administrator. An administrator could
///   name that group on purpose, and is out of scope
///   (docs/threat-model.md).
fn is_local_system(pipe: &ObjectOwner) -> bool {
    (pipe.owner == SYSTEM_SID || pipe.owner == ADMINISTRATORS_SID) && pipe.group == SYSTEM_SID
}

/// Whether a pipe owned as `pipe` was created by a process of the client's
/// user: its owner is that user, or the default owner of the client's own
/// token, which for an elevated client is the Administrators group.
fn is_current_user(pipe: &ObjectOwner, user: &str, default_owner: &str) -> bool {
    pipe.owner == user || pipe.owner == default_owner
}

/// This process's user and default owner, as SIDs.
fn own_identity() -> io::Result<(String, String)> {
    let token = Token::of_current_process()?;
    Ok((token.user_sid()?, token.default_owner_sid()?))
}

#[cfg(test)]
mod tests {
    use std::os::windows::io::AsHandle as _;

    use tokio::net::windows::named_pipe::ServerOptions;

    use super::*;
    use crate::named_pipe::{CLIENT_ACCESS, open_client};

    const USER: &str = "S-1-5-21-1-2-3-1001";
    const USERS_GROUP: &str = "S-1-5-21-1-2-3-513";

    fn owned(owner: &str, group: &str) -> ObjectOwner {
        ObjectOwner {
            owner: owner.to_owned(),
            group: group.to_owned(),
        }
    }

    #[test]
    fn the_installed_service_s_pipe_is_trusted_as_local_system() {
        assert!(is_local_system(&owned(SYSTEM_SID, SYSTEM_SID)));
        assert!(is_local_system(&owned(ADMINISTRATORS_SID, SYSTEM_SID)));
    }

    #[test]
    fn a_user_s_or_an_administrator_s_pipe_is_not_local_system() {
        // A standard user's, even naming `SYSTEM` as its group.
        assert!(!is_local_system(&owned(USER, USERS_GROUP)));
        assert!(!is_local_system(&owned(USER, SYSTEM_SID)));
        // An elevated administrator's, with its default group.
        assert!(!is_local_system(&owned(ADMINISTRATORS_SID, USERS_GROUP)));
        // Another service account's.
        assert!(!is_local_system(&owned("S-1-5-19", "S-1-5-19")));
        assert!(!is_local_system(&owned(SYSTEM_SID, "S-1-5-19")));
    }

    #[test]
    fn the_current_user_s_pipe_is_trusted_as_current_user() {
        assert!(is_current_user(&owned(USER, USERS_GROUP), USER, USER));
        // An elevated client owns what it creates as the Administrators.
        assert!(is_current_user(
            &owned(ADMINISTRATORS_SID, USERS_GROUP),
            USER,
            ADMINISTRATORS_SID
        ));
        assert!(!is_current_user(
            &owned("S-1-5-21-1-2-3-1002", USERS_GROUP),
            USER,
            USER
        ));
        assert!(!is_current_user(&owned(SYSTEM_SID, SYSTEM_SID), USER, USER));
    }

    #[test]
    fn a_pipe_of_this_process_serves_as_current_user_only() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_io()
            .build()
            .expect("a runtime");
        let (current_user, local_system) = runtime.block_on(async {
            let name = format!(r"\\.\pipe\keitora-sys-identity-{}", std::process::id());
            let mut options = ServerOptions::new();
            options.first_pipe_instance(true);
            let _server = options.create(&name).expect("the server");
            let client = open_client(&name, CLIENT_ACCESS).expect("the client");
            (
                ServerIdentity::CurrentUser.serves(client.as_handle()),
                ServerIdentity::LocalSystem.serves(client.as_handle()),
            )
        });
        assert!(
            current_user,
            "this process's own pipe is the current user's"
        );
        assert!(!local_system, "this process isn't SYSTEM");
    }
}
