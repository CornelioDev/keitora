# 0023 — Open the ".exe" picker from a local Rust command with `rfd`, with no frontend permission

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

T-3.8's **Add application** dialog has a "Browse for .exe…" action, for programs the picker's list (ADR-0020) doesn't offer. A blocklist target needs the program's full path (`AppIdentifiers::windows_path`), and a web page can't learn it: WebView2's `<input type="file">` gives the file's name and contents, never its path.

Until T-3.8 every Tauri command of the app forwarded one protocol request to the service, and T-3.1's acceptance test held the generated commands to exactly that list ([ADR-0021](0021-desktop-ipc-client-server-identity-and-generated-bindings.md)). The main window's capability grants only the title bar's window permissions and listening to service events: no plugin, no dialog or file system API.

The usual way to open a native dialog in Tauri 2 is `tauri-plugin-dialog`, called from JavaScript with the `dialog:allow-open` permission. That plugin also brings `tauri-plugin-fs` and their permission sets, and the permission lets the interface choose the dialog's folder, filters and title, and pick folders or several files.

## Decision

- **A local command.** The app has one command that sends nothing to the service, `pick_executable`, in `apps/desktop/src-tauri/src/picker.rs`, exported through `tauri-specta` like the others. T-3.1's acceptance test was amended in T-3.8 (with the maintainer's approval) to allow exactly the protocol's commands plus this one.
- **It takes no argument.** The filter (`.exe`), the title and the starting folder are fixed in Rust, so the interface can't steer the dialog. It resolves with the full path of the file the user chose, or `null` if they cancelled or the dialog couldn't be shown; a path that isn't valid Unicode rejects with the client's own code `unusable_path`.
- **`rfd` directly**, version 0.18 with `default-features = false` (its defaults are Linux-only), not `tauri-plugin-dialog`. On Windows it adds only `rfd` itself; its other dependencies (`windows-sys` 0.61, `raw-window-handle`, `log`) were already in the tree. Its asynchronous dialog runs on a thread of its own, modal to the window that asked, so neither Tauri's main thread nor the async runtime waits for the user.
- **No frontend permission.** `capabilities/` doesn't change and `@tauri-apps/plugin-dialog` isn't used.
- **Checked twice.** The interface checks the path as the service would (a drive path to an `.exe`, at most `MAX_APP_ID_LEN` bytes, no character the service refuses) before it offers it as a row, and the service validates it again inside the blocklist sent with `upsert_blocklist`. The service only compares the path as text; it never opens it.
- **Future local commands** follow the same rule: fixed behavior in Rust, no arguments the interface could use to widen what it does, no new capability unless a task decides it, and a matching change to T-3.1's command list test.

## Alternatives considered

- **`tauri-plugin-dialog` from JavaScript** — the documented route, but it needs a dialog permission for the interface, lets it choose the dialog's options, and adds `tauri-plugin-fs` and two permission sets the app doesn't use.
- **`tauri-plugin-dialog`'s Rust API** — no frontend permission, but the plugin must still be registered, bringing the same crates and an unused JavaScript surface that only the capability keeps closed.
- **`<input type="file">`** — no path, only the file name, so the target could only match by name, which ADR-0020 rejects for list entries.
- **Typing a path** — error-prone, and the user can't see which programs exist.

## Consequences

- The interface can ask for one thing outside the service, a file chosen by the user, and learns only its path.
- Each call opens a dialog on a thread of its own; the interface keeps one open at a time, and the Rust side doesn't guard against concurrent calls (a hardening noted in T-3.8's security review as Info).
- The dialog's filter label is `*.exe`, the same in every language, as the Rust side holds no translated text.
