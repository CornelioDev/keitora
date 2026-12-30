# 0024 — Keep the desktop app's own preferences in the webview's storage, and the timer settings in the service

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

T-3.9's Settings page edits two kinds of choice:

- **Timer durations and cycles**, the default preset a new session starts with. The service already stores them (`Settings.default_preset`, read with `get_settings` and written with `update_settings`) and checks them against the core's limits.
- **Language, theme and "Strict mode by default"**, which only change how the desktop app looks or how its Timer page starts. Protocol version 1 has no place for them, and adding one means a protocol task that parallel loops may not make ([workflow](../workflow.md#working-in-parallel)).

"Strict mode by default" could look security-relevant. It only sets where the Timer page's strict switch starts: a strict start still goes through the confirmation dialog (T-3.6), and nothing about it reaches the service until the user confirms. Turning it off can't shorten or stop a session.

## Decision

- **Timer settings stay in the service.** The page saves the default preset with `update_settings` and sends the whole settings object back with only the preset changed, so fields a later protocol adds are kept. The form checks the core's limits for quick feedback; the service stays the authority.
- **App preferences stay in the app**, in the webview's `localStorage` (the user's own WebView2 profile), under `keitora.language`, `keitora.theme`, `keitora.strictByDefault` and, since T-6.15, `keitora.alarm` ([ADR-0041](0041-play-the-alarm-from-rust-with-synthesized-sounds.md)). The alarm replaced T-3.12's `keitora.soundOnPhaseChange`, which is only read while there is no `keitora.alarm`: `false` there means no alarm. `apps/desktop/src/lib/preferences.ts` reads and writes them, and the `preferences` Pinia store holds them.
- **Stored values are untrusted.** Language, theme and alarm must each be one of the known values, and strict by default is on only for the exact text `true`; anything else falls back to System, the classic alarm clock or off. A storage that can't be read or written never stops the app from starting.
- **Applied at once and at startup.** `main.ts` starts vue-i18n in the stored language (Windows' language for System), `useTheme` takes the stored theme (System follows `prefers-color-scheme`), and the `ui` store starts the Timer page's strict switch from strict by default and follows it when it changes.

## Alternatives considered

- **All settings in the service**: one place for everything, but it needs a protocol change for values only the app uses, and it makes the service store a UI language and theme.
- **A file through a Tauri plugin (`tauri-plugin-store`)**: survives a reset of the webview's data, but adds a plugin and a capability for three small values, which would make the task critical depth for no gain.

## Consequences

- No protocol, Tauri command or capability change; the page is a frontend change only.
- The preferences belong to this Windows user and this app install. Clearing WebView2's data resets them to System, System, off and the classic alarm clock.
- If a future client, such as the extension, needs one of these preferences, it moves to the service through a protocol task.
