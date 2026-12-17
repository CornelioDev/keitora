// SPDX-License-Identifier: MIT OR Apache-2.0

//! Launch at login (T-3.13): whether Windows starts the app when the user
//! logs in, and the "Launch at login" switch in Settings behind it.
//!
//! - **Where it lives.** Windows is the source of truth: the app's value
//!   under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, which the
//!   user may also turn off in Task Manager. The app keeps no copy of it, so
//!   [`get_launch_at_login`] reads Windows on every call.
//! - **Who reads and writes it.** A [`LaunchAtLogin`] backend. The app's real
//!   one is `tauri-plugin-autostart`'s manager, used through its Rust API
//!   only: the interface gets no `autostart:*` permission, so it can't call
//!   the plugin's own commands (`capabilities/default.json`). Tests give a
//!   fake to `configure_with`.
//! - **What the interface sees.** Two local commands that send nothing to
//!   the service, so they work whatever the session, strict or not. A
//!   failure is `{ "code": "launch_at_login_failed" }`, with no message from
//!   Windows.
//! - **How a login launch is told apart.** The `Run` entry starts the app
//!   with [`LAUNCH_AT_LOGIN_ARG`]; [`launched_at_login`] looks for it, and
//!   `run()` then leaves the window hidden in the tray.

use std::error::Error;
use std::ffi::OsStr;

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager as _, Runtime, State};
use tauri_plugin_autostart::AutoLaunchManager;

use crate::error::CommandError;

/// The argument the `Run` entry starts the app with, so that it knows it was
/// launched at login.
pub const LAUNCH_AT_LOGIN_ARG: &str = "--autostart";

/// What a [`LaunchAtLogin`] backend fails with.
pub type LaunchAtLoginError = Box<dyn Error + Send + Sync>;

/// Where Windows keeps whether it starts the app at login. The app's real
/// one is `tauri-plugin-autostart` (`AutoLaunchManager`); tests give a fake.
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

/// The real backend: the `Run` entry, through `tauri-plugin-autostart`.
impl LaunchAtLogin for AutoLaunchManager {
    fn is_enabled(&self) -> Result<bool, LaunchAtLoginError> {
        Ok(AutoLaunchManager::is_enabled(self)?)
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), LaunchAtLoginError> {
        if enabled {
            self.enable()?;
        } else {
            self.disable()?;
        }
        Ok(())
    }
}

/// The backend the commands use, kept in the app's state.
pub(crate) enum Backend {
    /// `tauri-plugin-autostart`'s manager, which the plugin puts in the
    /// app's state when it starts.
    Autostart,
    /// The backend given to `configure_with`.
    Given(Box<dyn LaunchAtLogin>),
}

impl Backend {
    /// Runs `action` on the backend, turning any failure into the client's
    /// own error, so that no message from Windows reaches the interface.
    fn call<R: Runtime, T>(
        &self,
        app: &AppHandle<R>,
        action: impl FnOnce(&dyn LaunchAtLogin) -> Result<T, LaunchAtLoginError>,
    ) -> Result<T, CommandError> {
        let result = match self {
            Self::Given(backend) => action(backend.as_ref()),
            Self::Autostart => match app.try_state::<AutoLaunchManager>() {
                Some(manager) => action(manager.inner()),
                None => return Err(CommandError::LaunchAtLoginFailed),
            },
        };
        result.map_err(|_| CommandError::LaunchAtLoginFailed)
    }
}

/// `tauri-plugin-autostart`, whose `Run` entry starts the app with
/// [`LAUNCH_AT_LOGIN_ARG`].
pub(crate) fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_autostart::Builder::new()
        .arg(LAUNCH_AT_LOGIN_ARG)
        .build()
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
pub(crate) fn get_launch_at_login<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
) -> Result<bool, CommandError> {
    backend.call(&app, |backend| backend.is_enabled())
}

/// Makes Windows start the app at login, or stop doing so. Sends nothing to
/// the service, so a strict session doesn't lock it.
///
/// # Errors
///
/// Rejects with `launch_at_login_failed` if the setting can't be changed;
/// what Windows had may then be unchanged.
#[tauri::command(async)]
pub(crate) fn set_launch_at_login<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
    enabled: bool,
) -> Result<(), CommandError> {
    backend.call(&app, |backend| backend.set_enabled(enabled))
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
