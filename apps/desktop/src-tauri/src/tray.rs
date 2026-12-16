// SPDX-License-Identifier: MIT OR Apache-2.0

//! The icon in the notification area (T-3.11): a tooltip with the phase and
//! the time left, and a menu with that same line, "Open Keitora", "Stop
//! session" and "Quit Keitora".
//!
//! - **What it knows.** [`TrayModel`] keeps the interface's texts and the
//!   latest session state with the moment it arrived. The state comes from
//!   the event subscription (`crate::events`): `GetState` each time it
//!   connects ([`read_state`]), then every `state_changed`; it is forgotten
//!   when the subscription ends, so a stale state never enables Stop.
//! - **Its words.** Rust has no translations, so the interface sends every
//!   text with the local command [`set_tray_texts`] when it starts and when
//!   its language changes. Until then the tray shows only the app's name and
//!   no menu.
//! - **What it shows.** A thread of its own puts [`tray_view`]'s tooltip and
//!   Stop rule on the icon and the menu once a second, so the time counts
//!   down locally between states.
//! - **What it does** ([`handle_tray_action`]). A left click on the icon, or
//!   "Open Keitora", shows and focuses the window. "Stop session" sends
//!   `StopSession` with no text, only for an active session with no lock
//!   (it can't ask for a `random_text` lock's text); the service decides
//!   anyway. "Quit Keitora" ends the app and sends nothing, so the session
//!   and the blocking go on.
//! - **Closing the window** hides it instead ([`on_run_event`]); only Quit
//!   ends the app.
//!
//! The icon is the app's window icon. Without one, as on Tauri's mock
//! runtime, there is no icon, and the rest works as before.

mod texts;
mod view;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use keitora_ipc::{Request, Response, SessionState};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager as _, RunEvent, Runtime, State, WindowEvent};

pub use texts::TrayTexts;
pub(crate) use texts::{check_text, is_invisible_format, refused};
pub use view::{TrayView, tray_view};

use crate::client::Client;
use crate::error::CommandError;

/// The label of the app's window (`tauri.conf.json`).
const MAIN_WINDOW: &str = "main";

/// The id of the tray icon.
const TRAY_ID: &str = "keitora";

/// What the tooltip says before the interface sends its texts, or while the
/// state is unknown: the product's name, the same in every language.
const APP_NAME: &str = "Keitora";

/// How often the tooltip and the menu are brought up to date.
const TICK: Duration = Duration::from_secs(1);

/// The ids of the menu's items.
const STATUS_ID: &str = "tray-status";
const OPEN_ID: &str = "tray-open";
const STOP_ID: &str = "tray-stop";
const QUIT_ID: &str = "tray-quit";

/// A tray menu item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// "Open Keitora": show and focus the window.
    Open,
    /// "Stop session": stop a session that has no lock.
    Stop,
    /// "Quit Keitora": end the app, not the session.
    Quit,
}

impl TrayAction {
    /// The action of the menu item `id`, if it has one.
    fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            OPEN_ID => Some(Self::Open),
            STOP_ID => Some(Self::Stop),
            QUIT_ID => Some(Self::Quit),
            _ => None,
        }
    }
}

/// What the tray knows: the interface's texts and the latest state.
#[derive(Debug, Default)]
pub(crate) struct TrayModel(Mutex<Known>);

#[derive(Debug, Default)]
struct Known {
    /// The texts the interface sent last, once checked.
    texts: Option<TrayTexts>,
    /// The latest state, and when it arrived; `None` while unknown.
    state: Option<(SessionState, Instant)>,
    /// Counts the changes to `state`, so that the answer to a `GetState`
    /// sent before an event, or before the subscription ended, is dropped
    /// rather than put over what came after it.
    changes: u64,
}

impl TrayModel {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_texts(&self, texts: TrayTexts) {
        self.known().texts = Some(texts);
    }

    /// Takes the state of a `state_changed` event.
    fn state_changed(&self, state: SessionState) {
        let mut known = self.known();
        known.state = Some((state, Instant::now()));
        known.changes = known.changes.wrapping_add(1);
    }

    /// Forgets the state: the subscription ended, so it may be stale.
    fn forget_state(&self) {
        let mut known = self.known();
        known.state = None;
        known.changes = known.changes.wrapping_add(1);
    }

    /// Takes the answer to a `GetState` sent when `changes` was `asked_at`,
    /// unless the state changed since.
    fn state_read(&self, state: SessionState, asked_at: u64) {
        let mut known = self.known();
        if known.changes == asked_at {
            known.state = Some((state, Instant::now()));
            known.changes = known.changes.wrapping_add(1);
        }
    }

    fn changes(&self) -> u64 {
        self.known().changes
    }

    /// Whether "Stop session" may send a stop, judged on the latest state.
    fn stop_allowed(&self) -> bool {
        self.known()
            .state
            .as_ref()
            .is_some_and(|(state, _)| view::stop_allowed(state))
    }

    /// What the icon and the menu should show now.
    fn display(&self) -> Display {
        let known = self.known();
        let Some(texts) = &known.texts else {
            return Display {
                tooltip: APP_NAME.to_owned(),
                menu: None,
            };
        };
        let view = match &known.state {
            Some((state, arrived)) => tray_view(state, texts, arrived.elapsed()),
            None => TrayView {
                tooltip: APP_NAME.to_owned(),
                stop_enabled: false,
            },
        };
        Display {
            menu: Some(MenuTexts {
                status: view.tooltip.clone(),
                open: texts.open.clone(),
                stop: texts.stop.clone(),
                quit: texts.quit.clone(),
                stop_enabled: view.stop_enabled,
            }),
            tooltip: view.tooltip,
        }
    }
}

/// What the icon and its menu show.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Display {
    tooltip: String,
    /// `None` until the interface has sent its texts.
    menu: Option<MenuTexts>,
}

/// What the menu shows.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MenuTexts {
    status: String,
    open: String,
    stop: String,
    quit: String,
    stop_enabled: bool,
}

/// Takes the tray's texts in the interface's language. Sends nothing to
/// the service.
///
/// Every text is checked first (see `TrayTexts`), and texts that fail are
/// refused with the protocol's `validation` error, leaving the tray as it
/// was.
#[tauri::command]
pub(crate) fn set_tray_texts(
    model: State<'_, TrayModel>,
    texts: TrayTexts,
) -> Result<(), CommandError> {
    texts.validate()?;
    model.set_texts(texts);
    Ok(())
}

/// What the tray menu does when the user picks `action` (the menu's event
/// handler calls it).
///
/// Stop sends `StopSession`, with no text, only if the latest state is an
/// active session whose lock kind is `none`; otherwise it does nothing.
/// Quit ends the app and sends nothing to the service.
pub fn handle_tray_action<R: Runtime>(app: &AppHandle<R>, action: TrayAction) {
    match action {
        TrayAction::Open => show_main_window(app),
        TrayAction::Stop => stop_session(app),
        TrayAction::Quit => app.exit(0),
    }
}

/// Shows, restores and focuses the main window.
fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        // Each fails only if the window is gone, and then there is nothing
        // to show.
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Sends `StopSession` if the latest state allows it.
fn stop_session<R: Runtime>(app: &AppHandle<R>) {
    let allowed = app
        .try_state::<TrayModel>()
        .is_some_and(|model| model.stop_allowed());
    if !allowed {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(client) = app.try_state::<Client>() {
            // The outcome reaches the tray, and the window, as a
            // `state_changed` event; a refusal leaves nothing to undo.
            let _ = client.request(Request::StopSession { text: None }).await;
        }
    });
}

/// Hides the main window when it is asked to close, instead of closing it.
///
/// It runs where run events arrive (a plugin's `on_event`), which is where
/// both the real runtime and the mock one deliver `CloseRequested`. It
/// leaves `ExitRequested` alone: once no window is left, the app may end.
pub(crate) fn on_run_event<R: Runtime>(app: &AppHandle<R>, event: &RunEvent) {
    if let RunEvent::WindowEvent {
        label,
        event: WindowEvent::CloseRequested { api, .. },
        ..
    } = event
        && label == MAIN_WINDOW
    {
        api.prevent_close();
        if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
            // It fails only if the window is already gone.
            let _ = window.hide();
        }
    }
}

/// Takes the state of a `state_changed` event.
pub(crate) fn state_changed<R: Runtime>(app: &AppHandle<R>, state: SessionState) {
    if let Some(model) = app.try_state::<TrayModel>() {
        model.state_changed(state);
    }
}

/// Forgets the state, as the subscription ended.
pub(crate) fn forget_state<R: Runtime>(app: &AppHandle<R>) {
    if let Some(model) = app.try_state::<TrayModel>() {
        model.forget_state();
    }
}

/// Asks the service for the state, as the subscription has just connected
/// and events sent before it were missed.
///
/// It notes how many changes the state has had before it returns, and the
/// request runs on its own task: an event, or the end of the subscription,
/// that comes after this call makes the answer stale, so it is dropped.
pub(crate) fn read_state<R: Runtime>(app: &AppHandle<R>) {
    let Some(asked_at) = app.try_state::<TrayModel>().map(|model| model.changes()) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (Some(model), Some(client)) = (app.try_state::<TrayModel>(), app.try_state::<Client>())
        else {
            return;
        };
        if let Ok(Response::State { state }) = client.request(Request::GetState).await {
            model.state_read(state, asked_at);
        }
    });
}

/// Puts the icon in the notification area, with the app's window icon, and
/// starts the thread that keeps it up to date. Does nothing if the app has
/// no window icon.
///
/// # Errors
///
/// Returns Tauri's error if the icon can't be created, or the thread can't
/// be started.
pub(crate) fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(image) = app.default_window_icon().cloned() else {
        return Ok(());
    };
    let icon = TrayIconBuilder::with_id(TRAY_ID)
        .icon(image)
        .tooltip(APP_NAME)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if let Some(action) = TrayAction::from_menu_id(event.id().as_ref()) {
                handle_tray_action(app, action);
            }
        })
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(icon.app_handle());
            }
        })
        .build(app)?;
    let app = app.clone();
    thread::Builder::new()
        .name("keitora-tray".to_owned())
        .spawn(move || keep_up_to_date(&app, icon))?;
    Ok(())
}

/// Brings the icon and its menu up to date every [`TICK`], for as long as
/// the app runs.
fn keep_up_to_date<R: Runtime>(app: &AppHandle<R>, icon: TrayIcon<R>) {
    let mut tray = Tray {
        icon,
        menu: None,
        shown: None,
    };
    loop {
        if let Some(model) = app.try_state::<TrayModel>() {
            tray.show(app, model.display());
        }
        thread::sleep(TICK);
    }
}

/// The icon and its menu, owned by the thread that updates them.
struct Tray<R: Runtime> {
    icon: TrayIcon<R>,
    /// Built once the interface has sent its texts.
    menu: Option<TrayMenu<R>>,
    /// What was last put on them.
    shown: Option<Display>,
}

impl<R: Runtime> Tray<R> {
    /// Puts `display` on the icon and the menu, changing only what differs
    /// from what they show. A change that fails is tried again on the next
    /// one.
    fn show(&mut self, app: &AppHandle<R>, display: Display) {
        let shown = self.shown.take();
        if shown.as_ref().map(|shown| &shown.tooltip) != Some(&display.tooltip) {
            let _ = self.icon.set_tooltip(Some(&display.tooltip));
        }
        if let Some(texts) = &display.menu {
            match &self.menu {
                Some(menu) => menu.update(shown.and_then(|shown| shown.menu).as_ref(), texts),
                None => self.menu = TrayMenu::build(app, &self.icon, texts).ok(),
            }
        }
        self.shown = Some(display);
    }
}

/// The menu's items.
struct TrayMenu<R: Runtime> {
    status: MenuItem<R>,
    open: MenuItem<R>,
    stop: MenuItem<R>,
    quit: MenuItem<R>,
}

impl<R: Runtime> TrayMenu<R> {
    /// Builds the menu with `texts` and attaches it to `icon`: the status
    /// line (never enabled), Open, Stop and Quit.
    fn build(app: &AppHandle<R>, icon: &TrayIcon<R>, texts: &MenuTexts) -> tauri::Result<Self> {
        let item = |id: &str, text: &str, enabled: bool| {
            MenuItem::with_id(app, id, menu_label(text), enabled, None::<&str>)
        };
        let menu = Self {
            status: item(STATUS_ID, &texts.status, false)?,
            open: item(OPEN_ID, &texts.open, true)?,
            stop: item(STOP_ID, &texts.stop, texts.stop_enabled)?,
            quit: item(QUIT_ID, &texts.quit, true)?,
        };
        icon.set_menu(Some(Menu::with_items(
            app,
            &[
                &menu.status,
                &PredefinedMenuItem::separator(app)?,
                &menu.open,
                &menu.stop,
                &PredefinedMenuItem::separator(app)?,
                &menu.quit,
            ],
        )?))?;
        Ok(menu)
    }

    /// Changes the items whose text or state differs from `shown`.
    fn update(&self, shown: Option<&MenuTexts>, texts: &MenuTexts) {
        for (item, old, new) in [
            (
                &self.status,
                shown.map(|shown| &shown.status),
                &texts.status,
            ),
            (&self.open, shown.map(|shown| &shown.open), &texts.open),
            (&self.stop, shown.map(|shown| &shown.stop), &texts.stop),
            (&self.quit, shown.map(|shown| &shown.quit), &texts.quit),
        ] {
            if old != Some(new) {
                let _ = item.set_text(menu_label(new));
            }
        }
        if shown.map(|shown| shown.stop_enabled) != Some(texts.stop_enabled) {
            let _ = self.stop.set_enabled(texts.stop_enabled);
        }
    }
}

/// `text` as a Windows menu shows it as it is: `&` marks the next letter as
/// the item's access key, so a literal one is written `&&`.
fn menu_label(text: &str) -> String {
    text.replace('&', "&&")
}

#[cfg(test)]
mod tests {
    use keitora_core::engine::LockKind;
    use keitora_ipc::Phase;

    use super::*;

    fn texts() -> TrayTexts {
        serde_json::from_value(serde_json::json!({
            "open": "Open & go",
            "stop": "Stop session",
            "quit": "Quit Keitora",
            "focus": "Focus",
            "short_break": "Short break",
            "long_break": "Long break",
            "tooltip": "{phase} · {time}",
            "tooltip_paused": "{phase} · {time} (paused)",
            "tooltip_idle": "No session",
        }))
        .expect("valid texts")
    }

    fn focus(lock: LockKind) -> SessionState {
        SessionState {
            phase: Phase::Focus,
            cycle: 1,
            remaining_ms: 60_000,
            paused: false,
            lock: Some(lock),
            blocklist_id: Some("work".to_owned()),
            preset: None,
            started_at_unix_ms: None,
            session_remaining_ms: None,
        }
    }

    #[test]
    fn the_menu_ids_name_their_actions() {
        assert_eq!(TrayAction::from_menu_id(OPEN_ID), Some(TrayAction::Open));
        assert_eq!(TrayAction::from_menu_id(STOP_ID), Some(TrayAction::Stop));
        assert_eq!(TrayAction::from_menu_id(QUIT_ID), Some(TrayAction::Quit));
        assert_eq!(TrayAction::from_menu_id(STATUS_ID), None);
    }

    #[test]
    fn without_texts_only_the_name_shows() {
        let model = TrayModel::default();
        model.state_changed(focus(LockKind::None));
        assert_eq!(
            model.display(),
            Display {
                tooltip: APP_NAME.to_owned(),
                menu: None
            }
        );
    }

    #[test]
    fn the_menu_shows_the_texts_and_the_tooltip() {
        let model = TrayModel::default();
        model.set_texts(texts());
        let unknown = model.display();
        assert_eq!(unknown.tooltip, APP_NAME, "no state yet");
        assert_eq!(unknown.menu.map(|menu| menu.stop_enabled), Some(false));

        model.state_changed(focus(LockKind::None));
        let display = model.display();
        assert_eq!(display.tooltip, "Focus · 01:00");
        assert_eq!(
            display.menu,
            Some(MenuTexts {
                status: "Focus · 01:00".to_owned(),
                open: "Open & go".to_owned(),
                stop: "Stop session".to_owned(),
                quit: "Quit Keitora".to_owned(),
                stop_enabled: true,
            })
        );
        assert_eq!(menu_label("Open & go"), "Open && go");
    }

    #[test]
    fn a_forgotten_state_disables_stop() {
        let model = TrayModel::default();
        model.state_changed(focus(LockKind::None));
        assert!(model.stop_allowed());
        model.forget_state();
        assert!(!model.stop_allowed());
    }

    #[test]
    fn a_state_read_before_a_change_is_dropped() {
        let model = TrayModel::default();
        let asked_at = model.changes();
        model.state_changed(focus(LockKind::UntilTimerEnds));
        model.state_read(focus(LockKind::None), asked_at);
        assert!(!model.stop_allowed(), "the event came after the request");

        let asked_at = model.changes();
        model.state_read(focus(LockKind::None), asked_at);
        assert!(model.stop_allowed(), "nothing changed in between");
    }

    #[test]
    fn a_state_read_before_the_subscription_ended_is_dropped() {
        let model = TrayModel::default();
        let asked_at = model.changes();
        model.forget_state();
        model.state_read(focus(LockKind::None), asked_at);
        assert!(
            !model.stop_allowed(),
            "the answer came from a subscription that has ended"
        );
    }
}
