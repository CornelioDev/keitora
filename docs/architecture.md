# Architecture

This document explains how Keitora is put together and why. Decisions are recorded as ADRs in [`docs/adr/`](adr/); security assumptions are in [threat-model.md](threat-model.md).

## Overview

```
┌──────────────────────┐  Tauri commands  ┌──────────────────────┐
│ Vue 3 UI             │◄────────────────►│ src-tauri (client)   │
└──────────────────────┘                  └──────────┬───────────┘
                                                     │ named pipe \\.\pipe\keitora
┌──────────────────────┐ native messaging ┌──────────▼───────────┐
│ MV3 extension        │◄────────────────►│ keitora-nmh.exe      │──┐
│ (Chrome, Edge, Brave)│  stdin / stdout  └──────────────────────┘  │ named pipe
└──────────────────────┘                                            ▼
                                        ┌──────────────────────────────────────┐
                                        │ keitora-service  (LocalSystem)        │
                                        │  ├─ keitora-core: engine + rules      │
                                        │  ├─ process monitor                   │
                                        │  ├─ browser policies (HKLM)           │
                                        │  └─ SQLite  %ProgramData%\Keitora     │
                                        └──────────────────────────────────────┘
```

**Guiding principle:** the service is the only source of truth. The UI and the extension are untrusted clients — they request, the service decides ([ADR-0001](adr/0001-privileged-service-as-source-of-truth.md)).

## Crates and packages

| Unit | Kind | Responsibility | May depend on |
|---|---|---|---|
| `keitora-core` | Rust lib | Domain model, pomodoro state machine, site/app rule matching, strict-mode policy | `serde`, `thiserror`, `chrono` |
| `keitora-ipc` | Rust lib | Protocol types, versioning, line-delimited JSON framing | `keitora-core`, `serde` |
| `keitora-sys` | Rust lib | Safe wrappers around Win32 calls, one per call; the only crate with `unsafe` code | `windows-sys` |
| `keitora-service` | Rust bin + lib | Windows service, persistence, process monitor, pipe server, browser policies | `keitora-core`, `keitora-ipc`, `keitora-sys`, `windows-service`, `rusqlite`, `tokio`, `tracing` |
| `keitora-nmh` | Rust bin | Native messaging host: stdin/stdout ⇄ pipe | `keitora-ipc`; `keitora-sys` when it needs a Win32 call |
| `apps/desktop` | Tauri app | UI; `src-tauri` forwards commands to the pipe and events to the frontend | `keitora-core`, `keitora-ipc`, `tauri`, `tauri-specta`; `keitora-sys` when it needs a Win32 call |
| `extension` | TS | Applies site rules with `declarativeNetRequest`, shows the block page | — |

Dependencies only point downwards in this table. `keitora-core` never depends on anything platform-specific, which keeps it testable and reusable on Android and iOS later (via `uniffi`).

Every crate but `keitora-sys` has `#![forbid(unsafe_code)]`: a Win32 call that the standard library or a vetted crate doesn't offer gets a safe wrapper in `keitora-sys` ([ADR-0012](adr/0012-isolate-unsafe-code-in-keitora-sys.md)).

## IPC protocol (`keitora-ipc`)

- **Transport:** named pipe in byte mode, one JSON object per line (frames are lines of text and may be longer than a pipe message, so message mode is not used). The pipe's DACL allows `SYSTEM`, the interactive user and the account the service runs as, and no one else. The interactive user gets `0x12019b`: everything a client needs, without `FILE_CREATE_PIPE_INSTANCE`, so no process of that user can serve the pipe's name. An installed service runs as `SYSTEM`, so its DACL grants that right to no user; under `--console` the service's own ACE is the interactive user's, which keeps the exposure in development only ([threat-model.md](threat-model.md)). Clients open their end with that same mask, through `keitora_sys::named_pipe::open_client`. Remote clients are rejected.
- **Framing:** one frame per line: compact JSON ending in `
`, at most `MAX_FRAME_LEN` (8 MiB) bytes without it. The length is checked on the raw bytes, before parsing; a longer line is refused and the reader skips the rest of it without storing it ([ADR-0014](adr/0014-ipc-protocol-wire-format.md)).
- **Envelope:** `{ "v": 1, "id": "<id>", "kind": "request" | "response" | "event", "payload": { "type": "<snake_case name>", … } }`. The id is 1 to 64 bytes of ASCII letters, digits and `-`; a response carries the id of its request. The payload is flat: its fields sit next to `type`.
- **Requests:** `GetState`, `StartSession { blocklist_id, preset, lock }`, `StopSession { text }`, `PauseSession`, `ResumeSession`, `SkipBreak`, `ListBlocklists { page }`, `GetBlocklist { id }`, `UpsertBlocklist { blocklist }`, `DeleteBlocklist { id }`, `GetSettings`, `UpdateSettings { settings }`, `ListInstalledApps { page }`, `GetHistory { range, page }`, `GetBlockEvents { page }`, `Subscribe`, `ReportExtension { site_access }` (T-4.6, forwarded by the native messaging host, accepted only from a client a browser started) and `GetExtensionStatus`. Lists are paginated (`page` is `{ offset, limit }`, limit 1 to 100, and responses carry `next_offset`). No request carries a time, and none can end, shorten or re-time a session.
- **Responses:** `Ok`, `Subscribed`, `State`, `Blocklists`, `Blocklist`, `Settings`, `InstalledApps`, `History`, `BlockEvents`, `ExtensionStatus { browsers }` (Chrome, Edge, then Brave, each `active`, `no_site_access` or `inactive`), `Error { error }`. An `InstalledApps` item is `{ name, windows_exe, path, running }`: `windows_exe` and `path` may be `null`, `running` is required (T-2.8).
- **Events:** `StateChanged { state }` (it also reports phase changes), `TargetBlocked { event }`, `BlocklistChanged { id }`, `SessionEnded { outcome }`, `ExtensionStatusChanged { browsers }` (sent only on a change).
- **Session state:** `State` and `StateChanged` carry the same `state`: `{ phase, cycle, remaining_ms, paused, lock, blocklist_id, preset, started_at_unix_ms, session_remaining_ms }`. Every field is written; with no session `lock`, `blocklist_id`, `preset`, `started_at_unix_ms` and `session_remaining_ms` are `null`. `preset` is the one the session was started with, `started_at_unix_ms` its start by the service's wall clock (as its history entry records it, kept across a restore), and `session_remaining_ms` the active time left in the whole session: `remaining_ms` plus the full length of every later phase, on the engine's schedule (a skipped short break drops out of it). Pauses and sleep don't count ([ADR-0010](adr/0010-session-time-as-active-time.md)), so clients word an end time worked out from it as an estimate ([#198](https://github.com/CornelioDev/keitora/issues/198)). The last three were added by T-3.4a, keeping `v` 1: a state without them reads with them `null` ([ADR-0014](adr/0014-ipc-protocol-wire-format.md)).
- **Typed errors** (`{ "code": …}`): `strict_session_locked { reason }`, `validation { field, kind }`, `not_found`, `unsupported_version { supported }`, `frame_too_large { max }`, `malformed`, `invalid_state`, `internal`, and `not_permitted`, which the native messaging host sends for a request it doesn't forward and the service for a `report_extension` from a client no browser started. They never echo the client's text nor internal details.
- **Versioning:** `v` is one whole number, the major version. Additive changes keep it (unknown fields are ignored at every level); breaking changes bump it. A different `v` is answered with `unsupported_version` before the payload is read; an unknown `type` or `kind` is `malformed`, and the stream goes on.
- **Validation:** the decoder validates every request (blocklists, presets, locks, ids, pages, typed text) and rejects what is out of range with `validation`, so an invalid value never reaches the service. Request rate per connection is limited by the pipe server (T-2.4).
- **Pipe server limits (T-2.4):** at most 64 simultaneous connections (one beyond is closed at once); 50 requests a second sustained per connection with a burst of 100 (a faster client is slowed, not failed); at most 16 MiB (two maximum frames) waiting to be written to one connection, beyond which the connection is closed.

TypeScript types for the UI are generated by `tauri-specta` (`apps/desktop/src/services/bindings.ts`) from the desktop crate's `wire` module, which describes each of these types in the same JSON; `keitora-ipc` and `keitora-core` stay free of `specta`. Unit tests check that every `wire` type reads and writes its protocol type's JSON unchanged, and a test fails while the committed bindings are stale, so the frontend never hand-writes a message shape.

### Desktop client (T-3.1)

`apps/desktop/src-tauri` is the UI's client of the pipe ([ADR-0021](adr/0021-desktop-ipc-client-server-identity-and-generated-bindings.md)):

- **Commands.** One Tauri command per request but `Subscribe` (ADR-0016's names, plus `list_installed_apps`, `get_history`, `get_block_events` and `get_extension_status`). Each builds the request from its arguments and reads it with `keitora-ipc`'s decoder before sending it, so an out-of-range value is refused with the service's own `validation` error and nothing is sent; arguments a command doesn't take are dropped. A command resolves with what the response carries (`null` for `Ok`) and rejects with the service's error unchanged, or with a code of the client's own: `service_unavailable` (no service, a lost connection, or no answer within 20 seconds, longer than the 10 the service may wait for its engine), `service_untrusted` or `invalid_response` (a response `keitora-ipc` rejects, or the wrong one).
- **Local commands.** `set_tray_texts` (T-3.11) takes the tray's texts in the interface's language and sends nothing to the service; it refuses blank texts, control characters, texts over their limits (so any tooltip fits Windows' 127 UTF-16 units with the time in it) and tooltip templates without `{phase}` and `{time}` once each, with the protocol's `validation` error. `pick_executable` ([ADR-0023](adr/0023-desktop-local-commands-and-the-exe-picker.md); T-3.8, "Browse for .exe…" in the **Add application** dialog) sends nothing to the service: it opens Windows' open-file dialog from the Rust side (the `rfd` crate, on a thread of its own, modal to the window that asked), filtered to `.exe`, and resolves with the full path the user chose, or `null` if they cancelled; a path that isn't valid Unicode rejects with `unusable_path`. It takes no argument, so the interface can't choose the dialog's folder, filter or title, and the interface gets no dialog or file system permission of its own (`capabilities/` is unchanged, and `@tauri-apps/plugin-dialog` isn't used). The interface checks the path as the service would (a drive path to an `.exe`, at most `MAX_APP_ID_LEN` bytes) before it offers it, and the service validates it again inside the blocklist it is sent.
- **Connections.** Each request opens a connection of its own and closes it once answered, so a lost connection loses only that request, which is never sent again. At most 4 requests are open at once. A busy pipe is tried again for 2 seconds.
- **Events.** When the app starts, a task subscribes on a connection of its own and re-emits every event `keitora-ipc` decodes, in order, as the Tauri event `service-event` with the protocol's flat payload; frames it rejects are dropped. When the connection ends or can't be made, it tries again after 0.5 seconds, doubling up to 5. The main window may listen to events but never emit them.
- **Tray (T-3.11).** Built in Rust (Tauri's `tray-icon` feature) with a native menu: a disabled status line, Open Keitora, Stop session and Quit Keitora. Rust keeps the latest state: `GetState` each time the event subscription connects, then every `state_changed`, forgotten when the subscription ends. A thread updates the tooltip and the status line once a second, counting the time down locally. All the words come from the interface (`set_tray_texts`, sent at startup and on a language change), as Rust has no translations. Stop is enabled only for an active session whose lock kind is `none`, re-checked when picked, and sends `StopSession` with no text; the service still decides. Quit ends the app, not the session. Closing the main window hides it, handled in the app's plugin `on_event`; the capability is unchanged (no tray, menu or window-show permission for the interface).
- **Whose pipe.** Before writing anything, the client reads the owner of the pipe it opened (`keitora_sys::security::object_owner`). A release build trusts only the installed service: owner `SYSTEM` or Administrators, which no standard user's process can set, and primary group `SYSTEM`, which an elevated administrator's process doesn't set by default. A debug build trusts the pipe of `keitora-service --console` run by the same user. Anything else is refused with `service_untrusted` and sent nothing (#7).

### Why native messaging instead of a local WebSocket

A local port can be reached by any process and needs its own authentication. A native messaging host is launched by the browser itself, only for extension IDs listed in its manifest, and it reaches the service over the DACL-protected pipe ([ADR-0004](adr/0004-native-messaging-bridge.md)).

The host trusts the extension no more than the service does. It connects once, checks who serves the pipe with the desktop app's rule ([ADR-0021](adr/0021-desktop-ipc-client-server-identity-and-generated-bindings.md)), and forwards only `get_state`, `get_blocklist`, `subscribe` and `report_extension`, each decoded and re-encoded by `keitora-ipc`; it answers every other request with `not_permitted`. The service's frames reach the browser unchanged, except those over the browser's 1 MiB limit: a response becomes `frame_too_large` under its id, and an event is dropped.

The extension's service worker (T-4.2) reads the session and its blocklist through the host and redirects the blocklist's sites to the block page with persistent `declarativeNetRequest` rules, one shared by every domain. It fails closed: a failed or missing answer, or a lost host, keeps the rules in place until a valid state says nothing blocks ([ADR-0027](adr/0027-extension-service-worker-rules-and-block-state.md)). It also reads the state again every 30 seconds and ignores an answer older than the last `state_changed` it received.

### Extension heartbeat

The worker reports whether it has site access (T-4.6): `report_extension { site_access }`, true only if `chrome.permissions.contains` grants `http://*/*` and `https://*/*`; a failed check reports false. It reports on every connection, whenever a permission is added or removed, and every 30 seconds.

- **Which browser.** The message names none: the service reads the pipe client's process id and walks up at most 3 ancestors from a process snapshot, each created no later than its child, to the first whose image's file name is exactly `chrome.exe` (Chrome), `msedge.exe` (Edge) or `brave.exe` (Brave, T-4.7), running as the same user as the pipe client. Anything else gets `not_permitted` (`keitora_service::extension::identify`).
- **Status.** Reports are kept per connection, `keitora_service::extension::Extensions`: a browser is `active` if one of its connections reported site access, `no_site_access` if its connections reported only without, and `inactive` otherwise. A report expires after 90 seconds, checked on every tick, and closing its connection drops it at once. `GetExtensionStatus` answers `ExtensionStatus { browsers }`, Chrome, Edge, then Brave, also while the engine is down, and `ExtensionStatusChanged` is published only when a status changes. The host doesn't forward `get_extension_status`; the desktop app shows it.
- **Development.** Debug builds of `keitora-service --console` read `KEITORA_DEV_BROWSER_EXE_PREFIX` (a prefix of every browser's file name, supported or not, so tests run a copy named `<prefix>chrome.exe` or `<prefix>firefox.exe`), `KEITORA_DEV_BROWSER_GRACE_MS` and `KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS`; release builds ignore them.

## Data model (summary)

```text
Blocklist      { id, name, color, targets: [Target], exceptions: [SitePattern], block_during_breaks: bool }
Target         = Site { pattern }                    // "youtube.com", "*.reddit.com", "youtube.com/shorts"
               | App  { name, ids: AppIdentifiers }
AppIdentifiers { windows_exe?, windows_path?, android_package?, ios_token? }
PomodoroPreset { focus_min, short_break_min, long_break_min, cycles }
Session        { id, blocklist_id, preset, lock: LockKind, started_at, phase, cycle, remaining, session_remaining }
LockKind       = None | UntilTimerEnds | RandomText { len }
```

Only `UntilTimerEnds` makes a session strict. `RandomText` adds friction: typing the text stops the session, so it isn't a guarantee against a determined user or a script.

Sites are platform-independent. Apps are logical entities with one identifier per platform ([ADR-0005](adr/0005-cross-platform-app-identity.md)); on iOS the identifier is an opaque, device-local token that is never synced. How sites and apps are matched against a blocklist is in [ADR-0009](adr/0009-textual-rule-matching.md). How a session keeps time is in [ADR-0010](adr/0010-session-time-as-active-time.md), and how it is persisted and restored in [ADR-0011](adr/0011-validated-engine-snapshot.md).

## Session lifecycle

1. The UI sends `StartSession`; the service validates it and persists a snapshot, bound to the session's blocklist by id. A strict session starts only once that snapshot is on disk.
2. **Focus:** the process monitor enforces the blocklist, also while the session is paused; the extension receives site rules and redirects.
3. **Break:** blocking is lifted unless the blocklist sets `block_during_breaks`.
4. Every transition is persisted, and a running session is checkpointed every 15 seconds; after a restart or a reboot the service restores the session with the remaining time it had, its blocklist and the user who started it, before it serves any client ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md)).
5. After the last cycle the service emits `SessionEnded` and writes the history entry.

## Service engine

`keitora_service::engine::ServiceEngine` is the single owner of the session: `keitora-core`'s engine, the store and the service's one clock, behind one lock. The pipe server hands it every request but `Subscribe`, and the service's main loop ticks it once a second; it has no thread of its own. Each request and tick first observes the clock, so a phase change or the end of a session is published, recorded and saved exactly once, before the next request is applied. Changes answer `Ok` and publish `StateChanged`, `SessionEnded` or `BlocklistChanged`; refusals publish nothing. A strict session refuses stop, pause, skip, a new start and every blocklist edit with `strict_session_locked`; settings only hold the preset of later sessions, so they can change. A `RandomText` session stops only with its text, generated from the operating system's secure random source and compared in constant time. When and how snapshots are saved is in [ADR-0011](adr/0011-validated-engine-snapshot.md)'s T-2.5 addendum, and the engine's design, its one lock and what T-2.6 must keep off it, in [ADR-0017](adr/0017-service-engine-one-owner-under-one-lock.md). At the end of every request and tick the engine publishes what must be blocked as an immutable copy (`ServiceEngine::enforcement`), read without its lock. `ListInstalledApps` is the one request answered without the lock and without observing the clock: it reads nothing the lock guards ([ADR-0020](adr/0020-list-installed-and-running-apps-for-the-picker.md)).

Creating the engine restores the stored session ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md)): from exactly the active time it holds (time while the service was down never counts, and a paused session stays paused), with its blocklist loaded again by id and its starter's stored SID, all read in one read transaction; a `RandomText` session gets a new text. The stored SID is trusted only if `keitora.db` and its journal are owned by `SYSTEM` or Administrators, no other account may change them, and neither they nor the data folder is a reparse point, checked both before the store is opened and after; otherwise the restored session keeps its lock and enforces nothing, except under `--console` for the console's own user. It fails closed: a strict session whose blocklist can't be used stays strict and enforces every usable stored blocklist together; a session whose snapshot names no starter enforces nothing; a snapshot the core engine refuses is logged and the engine starts idle without overwriting it; and a snapshot that can't be read, or a store that can't be read for the blocklist, gives no engine at all.

## Process monitor

`keitora_service::monitor::ProcessMonitor` ends the programs the session's blocklist blocks ([ADR-0018](adr/0018-process-monitor-published-snapshot-and-recorder.md)):

- **What and when.** It reads only the copy the engine publishes right after every change to the session, before its save: a clone of the core engine, the blocklist and the session's owner. From the service's clock it computes the phase itself, so a phase change applies at the next scan even while a save holds the engine: the blocklist during focus, paused or not, and during a break when the blocklist sets `block_during_breaks`; nothing otherwise. An edit of an unlocked session's blocklist reaches it at once. It never waits on the engine's lock, SQLite or the logs.
- **How.** Every 500 ms, on a thread of its own, while an app can be blocked, it lists process ids (`K32EnumProcesses`), opens each with `PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE` and keeps that handle while it decides, so the id can't be reused; it ends a process through a second handle with `PROCESS_TERMINATE` only. A process whose inspection panics is skipped, a scan that panics is logged and the next one runs, and the main loop logs a scan stuck for about ten ticks.
- **Whose.** Only processes whose token is the SID of the user who started the session, as the pipe server read it from the client's token (#152), in every Windows session of that user, so signing out and in again doesn't escape a session; never another user's, a service account's or a protected (PPL) process. Elevated processes of that user are ended too. Under `--console` the starter must be the console's own user, and only that session is enforced.
- **Which.** The image path comes from `QueryFullProcessImageNameW` (flags 0); a `~` path on a local drive is also expanded, by opening the image's kernel path with `NtCreateFile` and `OBJ_DONT_REPARSE` (no link is ever followed) and reading its normalized name, and protected wins over blocked in either form ([ADR-0009](adr/0009-textual-rule-matching.md), `keitora_core::app`). `explorer.exe` and the `System32` list in the Windows directory (`GetSystemWindowsDirectoryW`) and Keitora's own executables, next to the service's module, are never ended.
- **Browsers without the extension (T-4.6, [ADR-0028](adr/0028-extension-heartbeat-and-browsers-without-it.md)).** While the blocklist that applies has a site target, a Chrome, Edge or Brave process of the starter is ended like a blocked app when that browser hasn't been `active` for 15 seconds and the monitor has seen the process for 15 seconds, so a browser just opened, or open when the session starts, has time to report. It is recorded as a blocked app named `Google Chrome`, `Microsoft Edge` or `Brave`. A blocklist of apps only never touches a browser, and the scan reads the heartbeat registry, never the engine's lock.
- **Unsupported browsers (T-4.7, [ADR-0029](adr/0029-brave-and-unsupported-browsers.md)).** In the same sessions, a process of the starter whose image's file name is on the fixed list `keitora_service::extension::UNSUPPORTED_BROWSERS` (Firefox, Opera, Vivaldi, Waterfox, LibreWolf, Floorp, Zen, Pale Moon, Mullvad Browser, Thorium, Arc, SeaMonkey, Internet Explorer; any folder, any case) is ended as soon as the monitor sees it, with no grace, under the same owner, protected and PPL rules, and recorded as a blocked app with the browser's display name. `msedgewebview2.exe`, which runs the desktop app, is never on it.
- **Records.** Each block goes, without waiting, through a bounded queue (1,024) to a recorder thread that stores what is queued as block events, in one transaction per batch (the app's name, never a path), and publishes `TargetBlocked`; a full queue drops and counts. Logs hold neither the program nor the blocklist.

## App picker

`ListInstalledApps` lists what the **Add application** dialog offers (`keitora_service::apps`, [ADR-0020](adr/0020-list-installed-and-running-apps-for-the-picker.md)):

- **Whose.** The pipe identifies the client from its token, as for `StartSession`. Its list holds the shortcuts of the common Start Menu (`%ProgramData%\Microsoft\Windows\Start Menu\Programs`) and of its own (below its profile folder from `HKLM`'s `ProfileList`, at the default place, never a redirected one), and the programs its processes run (token user = its SID, every session; never `SYSTEM`'s, a service account's or another user's). An unidentified client gets the common Start Menu only.
- **How.** Folders are walked by handle with `NtCreateFile` and `OBJ_DONT_REPARSE`, so no junction, symbolic link or mount point is followed, within bounds (10,000 entries, 8 levels, 64 KiB per shortcut, 16 MiB in all), and a held or oplocked file is skipped without waiting. Shortcuts are parsed from their bytes (MS-SHLLINK: the `LinkInfo`'s local path, Unicode when present, otherwise the system's ANSI code page), never resolved through the shell. No icon or version resource is read.
- **What.** One entry per program by its path ignoring case, running ones first, then by name and path ignoring case; only local `.exe` paths, no uninstallers, nothing Keitora never blocks, and every entry a valid app target. Built afresh for each page, outside the engine's lock; nothing logs a program's name or path.

## Service binary

- `keitora-service` with no arguments runs as a Windows service, started by the Service Control Manager. Development builds also have `keitora-service --console [--data-dir <DIR>]`, which runs it in a terminal until standard input closes or Ctrl+C, with its files in `<DIR>` or else `%LOCALAPPDATA%\Keitora-dev`, so by default not in the installed service's `%ProgramData%\Keitora` (#190); release builds reject it.
- The first thing it does is restrict DLL loading to `System32` (`SetDefaultDllDirectories`); if that fails, it refuses to run.
- Its one clock reads the unbiased interrupt time, so time asleep or hibernated doesn't count toward a session ([ADR-0010](adr/0010-session-time-as-active-time.md)).
- It claims the pipe's name first. Until the first attempt to start the engine has finished, a request waits for it, up to 10 seconds; after a failed attempt, every request gets `internal` until the engine exists. `Subscribe` is answered by the pipe server itself, `Subscribed` even with no engine, and its events start once there is one. Then it opens the store and creates the engine, which restores the stored session, hands the engine to the pipe's handler (the same pipe server goes on, so the name is never free) and starts the process monitor on it. If it can't claim the pipe's name, it keeps running and tries again every 5 seconds: what it enforces never depends on the pipe. If the store can't be opened, or its snapshot or the restored session's blocklists read, it runs without the engine, logs why, and tries again after 1 second, then a delay that doubles up to 30 seconds; meanwhile nothing overwrites the stored session, nothing is enforced, and every client gets `internal` ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md)).

## Storage

- SQLite at `%ProgramData%\Keitora\keitora.db`, migrations with `rusqlite_migration` (`keitora_service::store`): blocklists, settings, session history, block events and the engine snapshot. Blocklists are validated when stored and again when read; stored data that fails a check is an error, never replaced by a default. A damaged file, one from a newer schema, or one whose schema, root pages or format aren't exactly the store's, is refused and never reset. No SQL stored in the file runs (triggers and views are off), and the bundled SQLite is built without WAL (`.cargo/config.toml`), so a planted `keitora.db-wal` is never read; a build whose SQLite has WAL refuses to open the store.
- The engine snapshot is overwritten in place in a fixed-size slot, with a persistent rollback journal and every commit flushed, so checkpoints need no new disk space and a full disk can't erase a strict session ([ADR-0013](adr/0013-store-snapshot-in-place-and-never-reset.md)). The slot also holds the id of the session's blocklist, the SID of the user who started it and its wall start time, written in the same update; never a `RandomText` session's text. The longest is 552 bytes, so this needed no migration ([ADR-0019](adr/0019-restore-a-session-after-a-restart-and-fail-closed.md)).
- Lists are served a page at a time, read with SQL `LIMIT`/`OFFSET`: blocklists in the order they were first stored, from their id, name and color only; history and block events newest first. `GetHistory`'s `today` starts at local midnight, in the system's time zone. The store keeps at most 1000 blocklists; a new one beyond that is refused with `validation`. It keeps at most 100,000 block events and 10,000 history entries, dropping the oldest when one more is recorded, and cuts a block event's target to 512 bytes ([ADR-0018](adr/0018-process-monitor-published-snapshot-and-recorder.md)).
- Directory ACL: write for `SYSTEM` and Administrators only, read for users: a protected DACL that inherits nothing from `C:\ProgramData`, which lets every user create files in its subfolders. Until T-5.3 sets it, any standard user can plant files in `Keitora` and `logs` ([threat-model.md](threat-model.md)).
- Logs with `tracing`, through a writer thread of their own that drops records rather than make a thread wait, to `%ProgramData%\Keitora\logs`, one file per day (`keitora.YYYY-MM-DD.log`, UTC), the last 14 kept, never blocklists or other user data. If the folder can't be used, logs go to stderr and the service keeps running.

## Open questions

- Event-driven process detection (ETW) instead of 500 ms polling — revisit if polling cost is measurable.
- Whether to block during breaks by default (current proposal: no, configurable per blocklist).
