# 0018 — Enforce a published snapshot by polling, and record blocks off the enforcement path

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

T-2.6 adds the process monitor: during focus it ends the programs the session's blocklist blocks, and it records each block. [ADR-0017](0017-service-engine-one-owner-under-one-lock.md) leaves it one hard constraint: the engine's lock is held during SQLite calls, which wait up to SQLite's busy timeout (5 s) while any reader of `keitora.db` holds a lock, so enforcement must never wait on that lock, on SQLite or on logs. `keitora_core::app`'s contract ("What the service must do") and issue [#10](https://github.com/CornelioDev/keitora/issues/10) fix where its inputs come from and whose processes it may end. Finding L4 of the T-2.2 review asks that block events and the history not grow without bound, while the History page counts every attempt (T-3.10).

## Decision

### What to enforce: a snapshot the engine publishes

- `ServiceEngine` publishes an immutable `Enforcement` (`keitora_service::engine`): the session's blocklist, behind an `Arc`, or nothing. It is computed at the end of every request and tick, under the engine's lock, from the session and the phase last published, and replaced only when it changes, so the monitor tells a change by comparing pointers.
- Blocking applies during focus, paused or not (pausing is never a way out of enforcement, strict or unlocked), and during a break only when the blocklist sets `block_during_breaks`; with no session, nothing. An edit of the running session's blocklist, which only an unlocked session allows, publishes the new blocklist at once; deleting it leaves the session enforcing nothing.
- The copy sits behind a `Mutex` of its own that is only ever held to clone or swap an `Arc`: no I/O, no logging, no other lock under it. `ServiceEngine::enforcement` reads it without the engine's lock. Phase changes are published when a tick observes them, so a phase boundary reaches the monitor up to one tick (1 s) late.

### How processes are found and ended

- **Polling every 500 ms** on a thread of its own (`POLL_INTERVAL`), and only while something is blocked. Each scan lists process ids with `K32EnumProcesses` (kernel32, so no new DLL and no new dependency) instead of `sysinfo`, which the roadmap suggested: only ids are needed, and every fact about a process comes from a handle the monitor opens itself. A scan runs inside `catch_unwind`; one that panics is logged once and the next runs with its rules rebuilt.
- **Process identity.** The monitor opens each process with `PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE` and keeps that handle until it is done with it; Windows doesn't reuse a process id while a handle to its process is open. To end it, it opens the same id again with `PROCESS_TERMINATE` only, which therefore reaches the process it inspected. Each handle has the least rights its step needs.
- **Whose processes.** The token of the inspected handle must be in the owner's session and its user the owner's SID, never `SYSTEM`, `LOCAL SERVICE` or `NETWORK SERVICE`. The owner is `Owner::InteractiveUser` for the installed service (the active console session's user, from `WTSGetActiveConsoleSessionId` and `WTSQueryUserToken`, resolved on every scan; no one signed in means nothing is ended) and `Owner::current_process()` under `--console`.
- **What is blocked.** The image path comes from `QueryFullProcessImageNameW` with flags 0; if it can't be read, the process is left alone. A path with a `~` on a local drive (`GetDriveTypeW`: fixed, removable, CD or RAM disk; never a network drive or a UNC path) is expanded with `GetLongPathNameW`, and both forms are asked: protected if either is, else blocked if either is. A failed expansion checks the short form only and is logged once, without the path. Protected programs come from `GetSystemWindowsDirectoryW` (if it fails, nothing is blocked at all) and from Keitora's executables: the service's module path and `keitora-service.exe`, `keitora-nmh.exe`, `keitora-desktop.exe` and `Keitora.exe` next to it. A protected (PPL) process, or one whose protection can't be read, is never ended, nor is the service itself.
- Just before ending a process, the monitor checks that the published copy is still the one its scan started with; if a stop or a phase change came meanwhile, the scan ends there.

### Recording blocks off the enforcement path

- Each ended process is put, with `try_send`, on a bounded queue of 1,024 records: the app target's name (never a path) and the time of the service's clock. A full queue drops the record and counts it; the count is logged later. A recorder thread of its own drains the queue, takes the engine's lock, stores the block event and publishes `TargetBlocked`. So a reader holding `keitora.db`, or a busy engine, delays the record, never the termination.
- `ProcessMonitor::shutdown` stops the scanning thread and waits for it, so nothing is ended after it returns; records still queued are dropped, so it waits for one store write at most.

### Retention in the store

- Every block and every ended session is recorded; the store bounds the total, in the same transaction as each insert: at most `MAX_BLOCK_EVENTS` = **100,000** block events and `MAX_HISTORY_ENTRIES` = **10,000** history entries, the oldest by time dropped first. A block event's target is cut to `MAX_BLOCK_EVENT_TARGET_LEN` = **512** bytes on a character boundary: the longest site pattern, so every valid target is stored whole.
- 100,000 events is almost three years at a hundred blocks a day, and keeps the table at a few MiB, so `quick_check` at open stays fast; 10,000 sessions is almost three years at ten a day. Opening the store never trims, as it never writes the file.

## Alternatives considered

- **`sysinfo` to enumerate processes** — a new dependency tree for a list of ids, and its process data would have to be ignored anyway in favour of the monitor's own handle queries.
- **Event-driven detection (ETW or WMI process-start events)** — lower latency and cost, but more code and privileges; polling meets "under 1 s" and stays an open question in `docs/architecture.md`.
- **One handle with `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE` for every process** — simpler, but asks every process for the right to end it on every scan; holding the inspect handle gives the same identity guarantee with least rights.
- **Reading the enforcement through the engine's lock with `try_lock`** — would skip scans exactly while the store is held, which is when an attacker would hold it.
- **A rate limit on block events instead of retention** — would undercount attempts for T-3.10.
- **Recording on the monitor's thread** — a reader holding `keitora.db` would delay the next termination by the busy timeout.

## Consequences

- A blocked program lives up to about 500 ms plus one scan; a phase change reaches enforcement up to one tick later.
- Each scan opens every process once while something is blocked; ETW stays the path if that cost becomes measurable.
- Under a sustained flood of blocks while the store is held, some block events are dropped and only counted in the logs.
- Sessions on other Terminal Services sessions (RDP) are not enforced by the installed service, only the console session's.
- `GetLongPathNameW` runs as `SYSTEM` on a path a user's process was started from. A user who can create symbolic links (Developer Mode or the privilege) could name a link like an 8.3 alias so that the expansion follows it to a remote share, which would make `SYSTEM` authenticate there; expanding while impersonating the process's user would close that, and is a follow-up.
- `Keitora.exe` is protected by name in the service's folder ahead of T-6.1, which decides the installed names.
