# 0025 — Own the tray in Rust, with its texts from the interface, and start the app through its own plugin

- **Status:** Accepted
- **Date:** 2026-12-16

## Context

T-3.11 adds an icon in Windows' notification area: a tooltip with the phase and the time left, a menu with Open, Stop (disabled when strict) and Quit, and a window that hides to the tray when closed.

Three constraints shaped it:

- **The tooltip must keep counting while the window is hidden.** A hidden WebView2 throttles its JavaScript timers, so a tooltip driven by the interface would fall behind exactly when the tray is the only thing on screen.
- **Every user-facing text goes through vue-i18n** (AGENTS.md). Rust has no translations.
- **The interface is untrusted** and gets only the permissions it needs. Tauri's JavaScript tray and menu APIs need `core:tray:*` and `core:menu:*` permissions, which would let the webview create and change native menus and icons.

ADR-0021 also left an open consequence: `configure()` started the event subscription in `Builder::setup`, so a later `.setup(...)` from the caller replaced it, and the tray needed setup of its own too.

## Decision

- **Rust owns the tray** (`apps/desktop/src-tauri/src/tray.rs`), with the `tray-icon` feature of `tauri` and a native menu: a disabled status line, Open Keitora, Stop session and Quit Keitora. A thread updates the tooltip and the menu once a second from the latest `SessionState`, counting down locally. The state comes from the existing event subscription, with a `GetState` each time it connects, and is forgotten when it ends.
- **The interface sends the texts** with one local command, `set_tray_texts`, when it starts and when its language changes (`useTray`). Rust only fills `{phase}` and `{time}` into the templates. The command checks every text (length in UTF-16 units, so the tooltip fits Windows' 128-unit buffer; no blank text; no control or invisible format characters; each placeholder exactly once; no unknown fields) and sends nothing to the service.
- **Stop is decided on the service's state, not the interface's.** It is enabled only for an active session whose lock kind is `none`, checked again when picked, and sends `StopSession` through the existing client; the service still refuses a strict stop.
- **The capability doesn't change.** The interface gets no tray, menu or window-visibility permission.
- **The app's startup is a plugin.** `configure()` adds a `tauri::plugin::Builder` plugin, named `keitora`, whose setup starts the subscription and builds the tray, and whose `on_event` hides the main window on `CloseRequested`. The caller's own `.setup(...)` no longer replaces it, before or after `configure()`. This settles ADR-0021's open consequence.

## Alternatives considered

- **Tray from the interface with Tauri's JavaScript API**: texts and state are already there, but it needs tray and menu permissions in the capability, and the hidden webview's throttled timers would make the tooltip late.
- **Translations in Rust**: no command needed, but a second set of strings outside vue-i18n, against the project's rule, and two places to keep `en` and `es` in step.
- **The mockup's custom tray panel** (mockup 09: progress, strict end time, Skip, blocklists): a second webview window with its own capability and positioning near the taskbar. Left for later; the roadmap's MVP asks for the native menu.

## Consequences

- Until the interface sends its texts, the tray shows only "Keitora" and no menu; a left click still opens the window.
- If the tray can't be built, the app doesn't start, rather than hiding a window with no way back.
- With the window hidden, starting the app again opens a second instance until T-3.13 adds single instance, which should then show the hidden window.
- New startup work goes into the `keitora` plugin, not `Builder::setup`.
