// SPDX-License-Identifier: MIT OR Apache-2.0

//! Single instance (T-3.13): starting the app while it runs brings the
//! running app's window to the front instead of opening a second app, with
//! a second tray icon and a second subscription to the service.
//!
//! `tauri-plugin-single-instance` holds a named mutex for the app's
//! identifier. A second launch finds it taken, passes its command line to
//! the running app, which calls [`on_second_instance`], and ends at once.
//! The plugin is used through its Rust API only.
//!
//! The plugin ends the process when the mutex is taken, so [`single_instance`]
//! is separate from `configure`: tests build many apps in one process with
//! `configure`, and only `run()` adds it.

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Builder, Manager as _, Runtime, WebviewWindow};

/// The label of the app's window (`tauri.conf.json`).
pub(crate) const MAIN_WINDOW: &str = "main";

/// What [`bring_to_front`] does to a window.
pub trait MainWindow {
    /// Restores the window if it is minimized.
    ///
    /// # Errors
    ///
    /// Returns Tauri's error if the window can't be restored.
    fn unminimize(&self) -> tauri::Result<()>;

    /// Shows the window if it is hidden.
    ///
    /// # Errors
    ///
    /// Returns Tauri's error if the window can't be shown.
    fn show(&self) -> tauri::Result<()>;

    /// Gives the window the keyboard focus, bringing it to the front.
    ///
    /// # Errors
    ///
    /// Returns Tauri's error if the window can't take the focus.
    fn set_focus(&self) -> tauri::Result<()>;
}

impl<R: Runtime> MainWindow for WebviewWindow<R> {
    fn unminimize(&self) -> tauri::Result<()> {
        WebviewWindow::unminimize(self)
    }

    fn show(&self) -> tauri::Result<()> {
        WebviewWindow::show(self)
    }

    fn set_focus(&self) -> tauri::Result<()> {
        WebviewWindow::set_focus(self)
    }
}

/// Leaves `window` visible, restored and focused, whether it was hidden to
/// the tray, minimized or both.
///
/// It restores and shows the window before focusing it, as Windows gives the
/// focus only to a visible, restored window. Each step is tried even if an
/// earlier one failed: there is nothing else to do about a failure.
pub fn bring_to_front(window: &impl MainWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Brings the main window to the front, if it exists.
pub(crate) fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        bring_to_front(&window);
    }
}

/// Adds `tauri-plugin-single-instance` to `builder`, with
/// [`on_second_instance`] as what a second launch does.
///
/// `run()` calls it on `tauri::Builder::default()` before `configure`, so
/// that its plugin is the first one: a second launch ends before the other
/// plugins start, such as the tray's icon and the event subscription.
pub fn single_instance<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.plugin(plugin())
}

/// The plugin, with [`on_second_instance`] as its callback.
fn plugin<R: Runtime>() -> TauriPlugin<R> {
    tauri_plugin_single_instance::init(|app, args, cwd| on_second_instance(app, args, cwd))
}

/// What the running app does when the app is started again: it brings the
/// main window to the front and opens no other window.
///
/// The second launch's arguments and working directory are ignored, as any
/// program the user runs can start the app with any of them.
pub fn on_second_instance<R: Runtime>(app: &AppHandle<R>, _args: Vec<String>, _cwd: String) {
    show_main_window(app);
}
