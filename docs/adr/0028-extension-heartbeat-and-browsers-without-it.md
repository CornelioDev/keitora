# 0028 — Name the browser from the process tree, and end a browser without an active extension

- **Status:** Accepted
- **Date:** 2026-12-22

## Context

The extension enforces sites only while it runs and has site access (ADR-0027). The user can disable it, remove it, withhold its site access (#241) or open a browser where it isn't installed, and the service, which is the single source of truth, otherwise can't tell. T-4.6 adds a heartbeat so that, during a session, a supported browser without an active extension is treated as a blocked app, and the desktop app shows each browser's extension status.

Four constraints shaped it:

- **The extension and its host are untrusted clients.** Nothing a client says about which browser it runs in can be believed, and a connected host is not proof that the real extension is active (#238).
- **The service sees only a pipe client.** The browser starts the host, on Windows through `cmd.exe /d /s /c`, so the browser is an ancestor of the pipe client, not the client itself.
- **A browser needs a moment to start its extension**, and the extension's worker sleeps and reconnects; ending a browser the instant it appears would make it unusable.
- **The process monitor reads only published state** and never takes the engine's lock (ADR-0017, ADR-0018).

## Decision

- **Messages** (`keitora-ipc`, protocol version unchanged). `report_extension { site_access: bool }`, the only new request the host forwards, re-encoded; `get_extension_status`, answered with `extension_status { browsers }` (always Chrome then Edge, each `active`, `no_site_access` or `inactive`); and `extension_status_changed { browsers }` for subscribers, sent only on a change. The host refuses `get_extension_status` with `not_permitted`.
- **Naming the browser.** For each report the service reads the pipe client's process id (`GetNamedPipeClientProcessId`) and walks at most 3 ancestors (Toolhelp32 parent ids), holding a handle on each so that no id is reused during the walk, refusing a parent created after its child, and accepting the first ancestor whose kernel image file name is exactly `chrome.exe` or `msedge.exe` and that runs as the pipe token's user, like the client. Anything else is `not_permitted` and changes nothing. The message itself names no browser.
- **Status per connection.** A browser is `active` while at least one open connection from it last reported `site_access: true`; `no_site_access` if its connections report only false; `inactive` with none. A report expires 90 s after it arrived (the extension repeats it every 30 s), and closing the connection drops it at once; the host exits when the extension's port closes, so disabling the extension clears its status immediately.
- **Extension.** The worker reports `chrome.permissions.contains({ origins: ["http://*/*", "https://*/*"] })` on every connection, on `permissions.onAdded` and `onRemoved`, and every 30 s; a check that fails reports false. No new permission.
- **Ending browsers.** While what the session blocks now includes a website target, the monitor ends the session starter's `chrome.exe` and `msedge.exe` processes (any folder; owner, protected and PPL rules unchanged) once that browser has gone a whole 15 s grace without being `active`, and only processes it has seen for at least that grace. Each ending is a block event of kind app, target "Google Chrome" or "Microsoft Edge". Sessions with only app targets, breaks that don't block and idle never touch browsers. The monitor reads the status from the heartbeat's own registry, whose lock is held only for short map updates, never under the engine's lock.
- **Development.** Debug builds of `--console` read `KEITORA_DEV_BROWSER_EXE_PREFIX` (browser names become `<prefix>chrome.exe` / `<prefix>msedge.exe`), `KEITORA_DEV_BROWSER_GRACE_MS` and `KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS`; release builds and service mode never read them. Every test harness that starts the console service sets the prefix, so tests never end a real browser.

## Alternatives considered

- **Trust the host or the extension to name the browser**: any process of the user could then claim that Chrome is active.
- **Liveness from the connection alone**: a connected host running an extension that has lost site access, or an old build that sends nothing, would count as active.
- **No grace, or a grace from the session's start**: a browser would be ended before its extension can connect, or a browser opened later would get no time at all.
- **End browsers in every session**: a session that blocks only apps has no reason to require the extension.
- **A fallback `block` rule in the extension** (ADR-0027): keeps sites blocked with withheld access, but shows the browser's error page and widens the install warning; the heartbeat covers it instead.

## Consequences

- Disabling or removing the extension, withholding its site access or opening a browser without it closes that browser 15 s into a website-blocking session. After an update of an unpacked extension, the browser must reload it, or the old build's silence counts as inactive.
- The process tree is not a boundary against the user (`docs/threat-model.md`): a program started from the browser can report for it (#258); browsers are matched by file name only, so every channel counts as one browser and a renamed copy is neither identified nor ended (#259); each relaunch gets the grace again. A host registered under HKCU (#238), other profiles, guest and InPrivate stay open until F5's policies.
- Each report takes a process snapshot (#260), and an ended browser records one block event per process (#262).
