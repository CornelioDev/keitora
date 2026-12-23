// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-3.13, Rust part: launch at login and single
//! instance. Test depth: critical (two new plugins, two new local Tauri
//! commands). The frontend half, the "Launch at login" switch in Settings,
//! is `apps/desktop/tests/acceptance/t3-13-launch-at-login.spec.ts`; the new
//! commands' bindings are in the amended `t3-1-bindings.spec.ts`, T-3.1's
//! `committed_bindings_are_what_the_rust_code_generates` keeps the committed
//! bindings in step, and `t3-1-permissions.spec.ts` keeps the capability as
//! it is (no `autostart:*` permission for the interface).
//!
//! Roadmap: "Launch at login (`tauri-plugin-autostart`), with its switch in
//! Settings (from T-3.9), and single instance
//! (`tauri-plugin-single-instance`)." The design the orchestrator fixed for
//! it: both plugins are used through their Rust API only. Windows (the
//! `HKCU\…\Run` entry) is the source of truth for launch at login, read and
//! written through a backend the app is given ([`LaunchAtLogin`]), so these
//! tests use a fake and never touch this machine's registry.
//!
//! # Criteria covered
//!
//! - **LL-1** `get_launch_at_login` (no arguments) resolves with what the
//!   backend says, reading it on every call (the user may change it in Task
//!   Manager meanwhile), and needs no service.
//!   - `get_launch_at_login_reads_windows_on_every_call_without_a_service`
//! - **LL-2** `set_launch_at_login` (argument `enabled`, a boolean) asks the
//!   backend exactly once for that value and resolves with `null`; it needs
//!   no service, so it works whatever the session, strict or not.
//!   - `set_launch_at_login_writes_the_choice_once_and_get_then_reads_it`
//! - **LL-3** A backend failure rejects with the client's own error,
//!   exactly `{ "code": "launch_at_login_failed" }` (no OS message leaks to
//!   the interface); a failed write leaves the setting as it was.
//!   - `a_failure_to_read_rejects_with_launch_at_login_failed`
//!   - `a_failure_to_write_rejects_and_leaves_the_setting_as_it_was`
//! - **LL-4** `set_launch_at_login` refuses an `enabled` that is missing,
//!   null or not a boolean, and then never reaches the backend.
//!   - `set_launch_at_login_refuses_a_missing_or_mistyped_enabled`
//! - **LL-5** The app `run()` builds ([`configure`]) has
//!   `tauri-plugin-autostart`, its real backend.
//!   - `configure_registers_the_autostart_plugin`
//! - **LL-6** A launch at login passes [`LAUNCH_AT_LOGIN_ARG`],
//!   `--autostart`, and [`launched_at_login`] tells it from a normal launch
//!   (exact argument, anywhere after the program), so the app starts hidden
//!   in the tray only then.
//!   - `only_the_autostart_argument_means_a_launch_at_login`
//! - **SI-1** [`single_instance`] adds `tauri-plugin-single-instance` to a
//!   builder, and [`configure`] alone doesn't (its plugin ends the process
//!   when a second app with the same identifier starts in it, so it must
//!   stay out of the app the tests build; `run()` adds it first, before
//!   `configure`'s plugins).
//!   - `single_instance_registers_the_plugin_and_configure_alone_does_not`
//! - **SI-2** [`bring_to_front`] leaves the main window visible, restored
//!   and focused, whether it was hidden to the tray, minimized or both; a
//!   call that fails doesn't stop the others.
//!   - `bring_to_front_shows_restores_and_focuses_a_hidden_minimized_window`
//!   - `bring_to_front_still_shows_and_focuses_when_one_call_fails`
//! - **SI-3** [`on_second_instance`], the plugin's callback, ignores the
//!   second launch's arguments and working directory, whatever they are,
//!   and opens no other window.
//!   - `a_second_launch_opens_no_other_window_whatever_its_arguments`
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// Where Windows keeps whether it starts the app at login. The app's
//! /// real one is tauri-plugin-autostart; tests give a fake.
//! pub trait LaunchAtLogin: Send + Sync + 'static {
//!     fn is_enabled(&self)
//!         -> Result<bool, Box<dyn std::error::Error + Send + Sync>>;
//!     fn set_enabled(&self, enabled: bool)
//!         -> Result<(), Box<dyn std::error::Error + Send + Sync>>;
//! }
//!
//! /// What `configure` does, with `launch_at_login` behind the commands
//! /// `get_launch_at_login` and `set_launch_at_login`. `configure` is this
//! /// with tauri-plugin-autostart, which it registers, as the backend.
//! pub fn configure_with<R: tauri::Runtime>(builder: tauri::Builder<R>,
//!     config: ClientConfig, launch_at_login: impl LaunchAtLogin)
//!     -> tauri::Builder<R>;
//!
//! /// The argument the login launch passes (in the Run entry).
//! pub const LAUNCH_AT_LOGIN_ARG: &str = "--autostart";
//! /// Whether `args` (the command line, program first, as
//! /// `std::env::args_os()` gives it) is a launch at login.
//! pub fn launched_at_login<I, S>(args: I) -> bool
//! where I: IntoIterator<Item = S>, S: AsRef<std::ffi::OsStr>;
//!
//! /// Adds tauri-plugin-single-instance to `builder`, with
//! /// `on_second_instance` as its callback. `run()` calls it on
//! /// `tauri::Builder::default()` before `configure`, so it is the first
//! /// plugin.
//! pub fn single_instance<R: tauri::Runtime>(builder: tauri::Builder<R>)
//!     -> tauri::Builder<R>;
//! /// Brings the main window to the front; the arguments are ignored.
//! pub fn on_second_instance<R: tauri::Runtime>(app: &tauri::AppHandle<R>,
//!     args: Vec<String>, cwd: String);
//!
//! /// What `bring_to_front` does to a window, implemented for
//! /// `tauri::WebviewWindow<R>`.
//! pub trait MainWindow {
//!     fn unminimize(&self) -> tauri::Result<()>;
//!     fn show(&self) -> tauri::Result<()>;
//!     fn set_focus(&self) -> tauri::Result<()>;
//! }
//! pub fn bring_to_front(window: &impl MainWindow);
//! ```
//!
//! and the Tauri commands `get_launch_at_login` (resolves with a boolean)
//! and `set_launch_at_login` (argument `enabled`, resolves with `null`),
//! registered by `configure`/`configure_with` and listed in the bindings
//! (`commands.getLaunchAtLogin()`, `commands.setLaunchAtLogin(enabled)`).
//! They are app commands, so the capability stays as it is.
//!
//! # How they run
//!
//! The commands run on Tauri's mock runtime (`acceptance_desktop/mock_app.rs`)
//! with no service and a fake [`LaunchAtLogin`]. Only one test builds an app
//! with the single-instance plugin, under an identifier unique to this
//! process: the plugin's named mutex lives as long as the process, and a
//! second app with the plugin and the same identifier would end it, with
//! exit code 0, so cargo would still report success. That is also why
//! [`configure`] must leave the plugin out: every desktop test builds its
//! app with it.
//! The mock runtime's windows don't keep their state (always visible, never
//! focused), so [`bring_to_front`] is checked on a fake window that behaves
//! as Windows does: a hidden or minimized window can't take the focus.
//!
//! Not covered here, left to the orchestrator's check of the real app and to
//! review: that `run()` adds [`single_instance`] before `configure`'s
//! plugins and passes `--autostart` to tauri-plugin-autostart; that a launch
//! at login starts with the window hidden and a normal launch shows it; that
//! a second launch shows the running app's window and leaves one tray icon;
//! that the switch really adds and removes the `HKCU\…\Run` entry.

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file doesn't listen to the app's events")]
mod mock_app;

use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keitora_desktop_lib::{
    ClientConfig, LAUNCH_AT_LOGIN_ARG, LaunchAtLogin, MainWindow, ServerIdentity, bring_to_front,
    configure, configure_with, launched_at_login, on_second_instance, single_instance,
};
use mock_app::{MockApp, unused_pipe_name};
use serde_json::{Value, json};
use tauri::Manager as _;
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri_plugin_autostart::ManagerExt as _;

/// The error the commands reject with when the backend fails.
const FAILED: &str = "launch_at_login_failed";

// ---------------------------------------------------------------------------
// A fake launch-at-login backend
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct LoginState {
    enabled: bool,
    fail_reads: bool,
    fail_writes: bool,
    reads: usize,
    /// Every value the app asked to write, in order.
    writes: Vec<bool>,
}

/// Stands for the `HKCU\…\Run` entry. Clones share it, so a test keeps one
/// and gives the other to the app.
#[derive(Debug, Clone, Default)]
struct FakeLogin(Arc<Mutex<LoginState>>);

impl FakeLogin {
    fn enabled(enabled: bool) -> Self {
        let fake = Self::default();
        fake.state().enabled = enabled;
        fake
    }

    fn state(&self) -> MutexGuard<'_, LoginState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl LaunchAtLogin for FakeLogin {
    fn is_enabled(&self) -> Result<bool, Box<dyn Error + Send + Sync>> {
        let mut state = self.state();
        state.reads = state.reads.checked_add(1).expect("few reads");
        if state.fail_reads {
            return Err("access denied reading HKCU\\Software\\…\\Run".into());
        }
        Ok(state.enabled)
    }

    fn set_enabled(&self, enabled: bool) -> Result<(), Box<dyn Error + Send + Sync>> {
        let mut state = self.state();
        state.writes.push(enabled);
        if state.fail_writes {
            return Err("access denied writing HKCU\\Software\\…\\Run".into());
        }
        state.enabled = enabled;
        Ok(())
    }
}

/// The app, with no service, and `login` as its launch-at-login backend.
fn app_with(login: &FakeLogin, test: &str) -> MockApp {
    let config = ClientConfig::new(unused_pipe_name(test), ServerIdentity::CurrentUser);
    MockApp::start(configure_with(mock_builder(), config, login.clone()))
}

fn get(app: &MockApp) -> Result<Value, Value> {
    app.invoke("get_launch_at_login", json!({}))
}

fn set(app: &MockApp, args: Value) -> Result<Value, Value> {
    app.invoke("set_launch_at_login", args)
}

// ---------------------------------------------------------------------------
// LL-1 to LL-4: the commands
// ---------------------------------------------------------------------------

#[test]
fn get_launch_at_login_reads_windows_on_every_call_without_a_service() {
    let login = FakeLogin::enabled(true);
    let app = app_with(&login, "get");

    assert_eq!(
        get(&app),
        Ok(json!(true)),
        "Windows starts the app at login"
    );

    // The user turns it off outside the app, e.g. in Task Manager.
    login.state().enabled = false;
    assert_eq!(
        get(&app),
        Ok(json!(false)),
        "the command reads Windows again instead of a copy"
    );
    assert_eq!(login.state().reads, 2, "one read per call");
    assert!(login.state().writes.is_empty(), "reading writes nothing");
}

#[test]
fn set_launch_at_login_writes_the_choice_once_and_get_then_reads_it() {
    let login = FakeLogin::enabled(false);
    let app = app_with(&login, "set");

    assert_eq!(set(&app, json!({ "enabled": true })), Ok(Value::Null));
    assert_eq!(login.state().writes, vec![true], "one write, of `true`");
    assert_eq!(get(&app), Ok(json!(true)), "and Windows now has it");

    assert_eq!(set(&app, json!({ "enabled": false })), Ok(Value::Null));
    assert_eq!(
        login.state().writes,
        vec![true, false],
        "one more write, of `false`"
    );
    assert_eq!(get(&app), Ok(json!(false)));
}

#[test]
fn a_failure_to_read_rejects_with_launch_at_login_failed() {
    let login = FakeLogin::enabled(true);
    login.state().fail_reads = true;
    let app = app_with(&login, "read-fails");

    assert_eq!(
        get(&app),
        Err(json!({ "code": FAILED })),
        "the client's own error, with no OS message"
    );
}

#[test]
fn a_failure_to_write_rejects_and_leaves_the_setting_as_it_was() {
    let login = FakeLogin::enabled(false);
    login.state().fail_writes = true;
    let app = app_with(&login, "write-fails");

    assert_eq!(
        set(&app, json!({ "enabled": true })),
        Err(json!({ "code": FAILED })),
        "the client's own error, with no OS message"
    );
    assert_eq!(login.state().writes, vec![true], "it was tried once");

    login.state().fail_writes = false;
    assert_eq!(
        get(&app),
        Ok(json!(false)),
        "the setting is still what Windows had"
    );
}

#[test]
fn set_launch_at_login_refuses_a_missing_or_mistyped_enabled() {
    let login = FakeLogin::enabled(false);
    let app = app_with(&login, "bad-args");

    for args in [
        json!({}),
        json!({ "enabled": null }),
        json!({ "enabled": "true" }),
        json!({ "enabled": 1 }),
        json!({ "enabled": [true] }),
    ] {
        assert!(
            set(&app, args.clone()).is_err(),
            "set_launch_at_login({args}) is refused"
        );
    }
    assert!(
        login.state().writes.is_empty(),
        "a refused call never reaches Windows"
    );
}

// ---------------------------------------------------------------------------
// LL-5 and LL-6: the plugin and the login launch
// ---------------------------------------------------------------------------

#[test]
fn configure_registers_the_autostart_plugin() {
    let app = MockApp::without_service("autostart-plugin");
    // Only looks the plugin's state up: nothing reads or writes the registry.
    let registered = catch_unwind(AssertUnwindSafe(|| {
        let _ = app.handle().autolaunch();
    }));
    assert!(
        registered.is_ok(),
        "the app built by `configure` has tauri-plugin-autostart"
    );
}

#[test]
fn only_the_autostart_argument_means_a_launch_at_login() {
    assert_eq!(LAUNCH_AT_LOGIN_ARG, "--autostart");

    let exe = r"C:\Program Files\Keitora\keitora-desktop.exe";
    assert!(
        launched_at_login([exe, "--autostart"]),
        "the Run entry's launch"
    );
    assert!(
        launched_at_login([exe, "--other", "--autostart"]),
        "wherever the argument is"
    );

    assert!(
        !launched_at_login([exe]),
        "a normal launch shows the window"
    );
    assert!(!launched_at_login(Vec::<String>::new()), "no command line");
    for other in ["--autostart=1", "--autostartx", "autostart", "-autostart"] {
        assert!(
            !launched_at_login([exe, other]),
            "`{other}` is not the login argument"
        );
    }
}

// ---------------------------------------------------------------------------
// SI-1: the plugin
// ---------------------------------------------------------------------------

#[test]
fn single_instance_registers_the_plugin_and_configure_alone_does_not() {
    // `configure` first: its app must not hold the instance's mutex.
    let plain = MockApp::without_service("no-single-instance");
    assert!(
        !plain.handle().remove_plugin("single-instance"),
        "`configure` alone leaves tauri-plugin-single-instance out"
    );

    // The one app of this process with the plugin (see "How they run"),
    // under an identifier of its own, so that its mutex is this process's
    // alone. Tauri runs the plugins' setup when it builds the app.
    let mut context = mock_context(noop_assets());
    context.config_mut().identifier = format!(
        "io.github.corneliodev.keitora.acceptance-t3-13-{}",
        std::process::id()
    );
    let config = ClientConfig::new(
        unused_pipe_name("single-instance"),
        ServerIdentity::CurrentUser,
    );
    let app = configure(single_instance(mock_builder()), config)
        .build(context)
        .expect("the app with single instance builds");
    assert!(
        app.handle().remove_plugin("single-instance"),
        "`single_instance` adds tauri-plugin-single-instance"
    );
}

// ---------------------------------------------------------------------------
// SI-2: bringing the window to the front
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    visible: bool,
    minimized: bool,
    focused: bool,
}

/// A window that behaves as Windows does: only a visible, restored window
/// takes the focus.
#[derive(Debug)]
struct FakeWindow {
    state: Mutex<Shown>,
    fail_unminimize: bool,
}

impl FakeWindow {
    fn new(visible: bool, minimized: bool) -> Self {
        Self {
            state: Mutex::new(Shown {
                visible,
                minimized,
                focused: false,
            }),
            fail_unminimize: false,
        }
    }

    fn shown(&self) -> Shown {
        *self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Shown)) {
        let mut shown = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut shown);
    }
}

impl MainWindow for FakeWindow {
    fn unminimize(&self) -> tauri::Result<()> {
        if self.fail_unminimize {
            return Err(tauri::Error::WindowNotFound);
        }
        self.update(|shown| shown.minimized = false);
        Ok(())
    }

    fn show(&self) -> tauri::Result<()> {
        self.update(|shown| shown.visible = true);
        Ok(())
    }

    fn set_focus(&self) -> tauri::Result<()> {
        self.update(|shown| shown.focused = shown.visible && !shown.minimized);
        Ok(())
    }
}

const IN_FRONT: Shown = Shown {
    visible: true,
    minimized: false,
    focused: true,
};

#[test]
fn bring_to_front_shows_restores_and_focuses_a_hidden_minimized_window() {
    for (visible, minimized, what) in [
        (false, false, "hidden to the tray"),
        (true, true, "minimized"),
        (false, true, "minimized, then hidden to the tray"),
        (true, false, "behind other windows"),
    ] {
        let window = FakeWindow::new(visible, minimized);
        bring_to_front(&window);
        assert_eq!(
            window.shown(),
            IN_FRONT,
            "a window {what} ends visible, restored and focused"
        );
    }
}

#[test]
fn bring_to_front_still_shows_and_focuses_when_one_call_fails() {
    let window = FakeWindow {
        fail_unminimize: true,
        ..FakeWindow::new(false, false)
    };
    bring_to_front(&window);
    assert_eq!(
        window.shown(),
        IN_FRONT,
        "a failed restore doesn't stop the show and the focus"
    );
}

// ---------------------------------------------------------------------------
// SI-3: the second launch
// ---------------------------------------------------------------------------

#[test]
fn a_second_launch_opens_no_other_window_whatever_its_arguments() {
    let app = MockApp::without_service("second-launch");
    let exe = r"C:\Program Files\Keitora\keitora-desktop.exe".to_owned();
    let long = "x".repeat(64 * 1024);

    for (args, cwd) in [
        (vec![exe.clone()], r"C:\Users\someone".to_owned()),
        (
            vec![exe.clone(), LAUNCH_AT_LOGIN_ARG.to_owned()],
            r"C:\Windows\System32".to_owned(),
        ),
        (vec![], String::new()),
        (
            vec![exe.clone(), "keitora://stop".to_owned(), long],
            "\u{FFFD}".to_owned(),
        ),
    ] {
        on_second_instance(app.handle(), args, cwd);
    }

    let windows = app.handle().webview_windows();
    assert_eq!(
        windows.len(),
        1,
        "still the one window: {:?}",
        windows.keys()
    );
    assert!(windows.contains_key("main"), "and it is the main one");
}
