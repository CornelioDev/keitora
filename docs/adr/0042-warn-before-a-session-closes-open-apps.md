# 0042 — Warn before a session closes open apps, with the service's own answer

- **Status:** Accepted
- **Date:** 2026-12-30

## Context

When a session starts, the process monitor ends the open programs its blocklist blocks, and they don't get to save anything. T-6.18 asks the desktop app to name them first and let the user start or cancel.

Something has to work out which programs those are. The monitor's rules are not simple: both forms of an 8.3 path, the protected programs, service accounts, PPL processes and the browsers the extension can't run in ([ADR-0018](0018-process-monitor-published-snapshot-and-recorder.md), [ADR-0029](0029-brave-and-unsupported-browsers.md)).

## Decision

- **The service answers.** A new request, `ListAppsToClose { blocklist_id }`, gets `AppsToClose { names }`. It adds to protocol v1, so `v` stays 1.
- **With the monitor's own code.** Both open, filter and name a process with `monitor::scan::Programs`, and decide with the same `Rules` and the same list of unsupported browsers. There is no second copy of the rules to keep in step.
- **What it lists:** each app target with a program running, once, by the name the user gave it and in the blocklist's order. Then, if the blocklist has a website, the unsupported browsers that are running; one that an app target blocks goes only under that target's name.
- **What it doesn't list:** a supported browser without its extension, which has a grace and may never be closed, and the system tools of a strict session ([ADR-0033](0033-block-system-tools-in-strict-sessions.md)), which hold no work to save.
- **It is a notice, not a rule.** The service closes the apps whether or not anyone asked. The app waits for the answer 2 seconds at most, and without one it starts the session as before. If a session started or the choices changed while it waited, it sends nothing, and what the user confirms is what the warning was about.
- **Strict mode keeps its one dialog.** The strict confirmation shows the names and the same notice when it has them, and never waits for them.
- **Privacy.** The pipe identifies the client, as for `ListInstalledApps` ([ADR-0020](0020-list-installed-and-running-apps-for-the-picker.md)), and only its own programs are named; a client that can't be identified gets `internal`. The answer holds names the blocklist or Keitora already has, never a path, and nothing is logged. The native messaging host doesn't forward the request.
- **It has no side effect.** Processes are opened for inspection only, and nothing is ended, recorded or published. The engine's lock is held only to read the blocklist, so a slow look at the processes holds up neither a request nor the monitor.

## Alternatives considered

- **The desktop app looks at the processes itself**: no new request, but a second copy of the rules and of the code that reads the processes, which would drift from what the service closes.
- **The app compares `ListInstalledApps`' running programs with the blocklist**: that list leaves out programs on purpose, walks the Start Menu, and would still need the rules in the interface.
- **The service refuses to start until the user confirms**: it would turn a notice into a rule, and a failure to list the programs into a session that can't start.
- **Ask the apps to close, so that they can save**: it changes what a session does; the maintainer left it for after the first beta.

## Consequences

- An app opened between the answer and the start is closed without having been named, and one closed meanwhile was named in vain.
- An older service answers `malformed`, and the app starts the session without the warning.
- Each request looks at every process once. Like `ListInstalledApps`, it runs on the pipe server's blocking pool and is bounded by the pipe's limits: one request at a time and 50 a second per connection, 64 connections, 16 threads. It costs less than that request, as it walks no folder.
