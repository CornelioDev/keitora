// SPDX-License-Identifier: MIT OR Apache-2.0

//! Launch at login (T-3.13): whether Windows starts the app when the user
//! logs in, and the "Launch at login" switch in Settings behind it.
//!
//! - **Where it lives.** Windows is the source of truth: the app's value
//!   under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, which the
//!   user may also turn off in Task Manager. The app keeps no copy of it, so
//!   [`get_launch_at_login`] reads Windows on every call.
//! - **Who reads and writes it.** A [`LaunchAtLogin`] backend. The app's real
//!   one is [`UserRunEntry`], this user's entry alone. It isn't
//!   `tauri-plugin-autostart`, whose `auto-launch` also writes, reads and
//!   deletes an entry for every user (#225). Tests give a fake to
//!   `configure_with`.
//! - **What the interface sees.** Two local commands that send nothing to
//!   the service, so they work whatever the session, strict or not. A
//!   failure is `{ "code": "launch_at_login_failed" }`, with no message from
//!   Windows.
//! - **How a login launch is told apart.** The `Run` entry starts the app
//!   with [`LAUNCH_AT_LOGIN_ARG`]; [`launched_at_login`] looks for it, and
//!   `run()` then leaves the window hidden in the tray.

use std::error::Error;
use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;

use keitora_sys::registry::{Access, Hive, Key, REG_SZ, Value};
use tauri::State;

use crate::error::CommandError;

/// The argument the `Run` entry starts the app with, so that it knows it was
/// launched at login.
pub const LAUNCH_AT_LOGIN_ARG: &str = "--autostart";

/// The name of the app's `Run` entry.
const ENTRY_NAME: &str = "Keitora";

/// The key, under `HKEY_CURRENT_USER`, whose values Windows starts when the
/// user logs in.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The key, under `HKEY_CURRENT_USER`, where Task Manager keeps which of those
/// are on: a binary value of the same name, whose first byte is odd if the user
/// turned it off. Microsoft doesn't document it.
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// What a [`LaunchAtLogin`] backend fails with.
pub type LaunchAtLoginError = Box<dyn Error + Send + Sync>;

/// Where Windows keeps whether it starts the app at login. The app's real
/// one is [`UserRunEntry`]; tests give a fake.
pub trait LaunchAtLogin: Send + Sync + 'static {
    /// Whether Windows starts the app at login now.
    ///
    /// # Errors
    ///
    /// Returns the backend's error if the setting can't be read.
    fn is_enabled(&self) -> Result<bool, LaunchAtLoginError>;

    /// Makes Windows start the app at login, or stop doing so.
    ///
    /// # Errors
    ///
    /// Returns the backend's error if the setting can't be changed.
    fn set_enabled(&self, enabled: bool) -> Result<(), LaunchAtLoginError>;
}

/// The app's real backend: the value `name` of this user's [`RUN_KEY`], which
/// starts `program` with [`LAUNCH_AT_LOGIN_ARG`].
///
/// It never reads nor writes `HKEY_LOCAL_MACHINE`, whose entries start a
/// program for every user, not even when the app runs elevated (#225).
#[derive(Debug)]
pub struct UserRunEntry {
    /// The value's name.
    name: String,
    /// The command line it holds.
    command: Value,
}

impl UserRunEntry {
    /// The entry `name` that starts `program`, an absolute path. Creating it
    /// writes nothing.
    pub fn new(name: &str, program: &Path) -> Self {
        let data = OsStr::new("\"")
            .encode_wide()
            .chain(program.as_os_str().encode_wide())
            .chain(format!("\" {LAUNCH_AT_LOGIN_ARG}\0").encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        Self {
            name: name.to_owned(),
            command: Value { kind: REG_SZ, data },
        }
    }

    /// Whether the user turned the entry off in Task Manager.
    fn is_turned_off(&self) -> io::Result<bool> {
        let state = match Key::open(Hive::CurrentUser, APPROVED_KEY, Access::Read)? {
            Some(key) => key.query(&self.name)?,
            None => None,
        };
        Ok(state.is_some_and(|state| state.data.first().is_some_and(|byte| byte % 2 == 1)))
    }
}

impl LaunchAtLogin for UserRunEntry {
    fn is_enabled(&self) -> Result<bool, LaunchAtLoginError> {
        let Some(key) = Key::open(Hive::CurrentUser, RUN_KEY, Access::Read)? else {
            return Ok(false);
        };
        Ok(key.query(&self.name)?.is_some() && !self.is_turned_off()?)
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), LaunchAtLoginError> {
        if enabled {
            Key::create(Hive::CurrentUser, RUN_KEY, Access::ReadWrite)?
                .set(&self.name, &self.command)?;
            // With no state of Task Manager's, the entry is on.
            if self.is_turned_off()?
                && let Some(key) = Key::open(Hive::CurrentUser, APPROVED_KEY, Access::ReadWrite)?
            {
                key.delete_value(&self.name)?;
            }
        } else if let Some(key) = Key::open(Hive::CurrentUser, RUN_KEY, Access::ReadWrite)? {
            key.delete_value(&self.name)?;
        }
        Ok(())
    }
}

/// The backend the commands use, kept in the app's state. There is none if
/// Windows didn't say which program is running.
pub(crate) struct Backend(Option<Box<dyn LaunchAtLogin>>);

impl Backend {
    /// `backend` behind the commands.
    pub(crate) fn new(backend: impl LaunchAtLogin) -> Self {
        Self(Some(Box::new(backend)))
    }

    /// The app's real one: the entry [`ENTRY_NAME`], which starts the running
    /// program.
    pub(crate) fn real() -> Self {
        std::env::current_exe().map_or(Self(None), |program| {
            Self::new(UserRunEntry::new(ENTRY_NAME, &program))
        })
    }

    /// Runs `action` on the backend, turning any failure into the client's
    /// own error, so that no message from Windows reaches the interface.
    fn call<T>(
        &self,
        action: impl FnOnce(&dyn LaunchAtLogin) -> Result<T, LaunchAtLoginError>,
    ) -> Result<T, CommandError> {
        self.0
            .as_deref()
            .and_then(|backend| action(backend).ok())
            .ok_or(CommandError::LaunchAtLoginFailed)
    }
}

/// Whether `args`, the command line with the program first, as
/// `std::env::args_os()` gives it, is a launch at login: one of the
/// arguments after the program is exactly [`LAUNCH_AT_LOGIN_ARG`].
pub fn launched_at_login<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    args.into_iter()
        .skip(1)
        .any(|arg| arg.as_ref() == OsStr::new(LAUNCH_AT_LOGIN_ARG))
}

/// Resolves with whether Windows starts the app at login, read from Windows
/// on every call. Sends nothing to the service.
///
/// # Errors
///
/// Rejects with `launch_at_login_failed` if the setting can't be read.
#[tauri::command(async)]
pub(crate) fn get_launch_at_login(backend: State<'_, Backend>) -> Result<bool, CommandError> {
    backend.call(|backend| backend.is_enabled())
}

/// Makes Windows start the app at login, or stop doing so. Sends nothing to
/// the service, so a strict session doesn't lock it.
///
/// # Errors
///
/// Rejects with `launch_at_login_failed` if the setting can't be changed;
/// what Windows had may then be unchanged.
#[tauri::command(async)]
pub(crate) fn set_launch_at_login(
    backend: State<'_, Backend>,
    enabled: bool,
) -> Result<(), CommandError> {
    backend.call(|backend| backend.set_enabled(enabled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_s_own_name_is_not_an_argument() {
        assert!(!launched_at_login(["--autostart"]));
        assert!(launched_at_login(["--autostart", "--autostart"]));
    }
}
