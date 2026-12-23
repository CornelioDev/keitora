// SPDX-License-Identifier: MIT OR Apache-2.0

//! Group Policy: asking Windows to apply the computer's policies again, so
//! that programs that wait for its notification, such as Chromium-based
//! browsers, read their policy keys at once.

use std::io;

use windows_sys::Win32::System::GroupPolicy::{RP_FORCE, RefreshPolicyEx};

/// Asks Windows to refresh the computer's Group Policy, even if no change was
/// detected, with `RefreshPolicyEx(TRUE, RP_FORCE)`: the machine-policy
/// notification then fires, and programs registered for it
/// (`RegisterGPNotification`) read their policies again.
///
/// Windows documents it as starting the refresh, not waiting for it to
/// finish, but it is a synchronous call to the Group Policy service, so a
/// caller that mustn't wait calls it from a thread of its own. It is the
/// refresh `gpupdate /target:computer /force` asks for, so on a
/// domain-joined machine it reads the domain's policies too.
///
/// # Errors
///
/// The Win32 error, from `GetLastError`, if the refresh couldn't be
/// started.
pub fn refresh_machine_policy() -> io::Result<()> {
    // SAFETY: `RefreshPolicyEx` takes two plain values and no pointer.
    let refreshed = unsafe { RefreshPolicyEx(1, RP_FORCE) };
    if refreshed == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
