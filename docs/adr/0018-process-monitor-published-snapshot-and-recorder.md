# 0018 — Enforce a published snapshot by polling, and record blocks off the enforcement path

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

T-2.6 adds the process monitor: during focus it ends the programs the session's blocklist blocks, and it records each block. [ADR-0017](0017-service-engine-one-owner-under-one-lock.md) leaves it one hard constraint: the engine's lock is held during SQLite calls, which wait up to SQLite's busy timeout (5 s) while any reader of `keitora.db` holds a lock, so enforcement must never wait on that lock, on SQLite or on logs. `keitora_core::app`'s contract ("What the service must do") and issue [#10](https://github.com/CornelioDev/keitora/issues/10) fix where its inputs come from and whose processes it may end. Finding L4 of the T-2.2 review asks that block events and the history not grow without bound, while the History page counts every attempt (T-3.10). The security review of T-2.6's first version added: bind the session to the client that starts it ([#152](https://github.com/CornelioDev/keitora/issues/152)), never let `SYSTEM` follow a user's link while expanding a short name, and keep the store's wait out of a phase change.

## Decision

### What to enforce: a snapshot the engine publishes

- `ServiceEngine` publishes an immutable `Enforcement` (`keitora_service::engine`): a clone of the core engine, the session's blocklist behind an `Arc`, and the session's owner; or nothing. It is published under the engine's lock **right after every change to the session**, before the change's events, its save and its answer: a start (before the save that a strict start waits for), a pause or a resume, a skipped break, the end of a session, and an edit or deletion of an unlocked session's blocklist. A strict start whose save fails publishes the idle engine again.
- **Phase changes need no publication.** `Enforcement::blocking_at(clock)` computes the phase from the cloned engine's schedule and the service's clock, so a phase boundary reaches the monitor at its next scan, even while a tick that observed it waits on the store with the engine's lock held. A session whose schedule ran out blocks nothing from that instant, before a tick records its end.
- Blocking applies during focus, paused or not (pausing is never a way out of enforcement, strict or unlocked), and during a break only when the blocklist sets `block_during_breaks`; with no session, nothing. Deleting the running session's blocklist, which only an unlocked session allows, leaves it enforcing nothing.
- The copy sits behind a `Mutex` of its own that is only ever held to clone or swap an `Arc`: no I/O, no logging, no other lock under it. `ServiceEngine::enforcement` reads it without the engine's lock; `ServiceEngine::clock` gives the one clock without any lock.

### Whose processes: the session's starter

- **The session is bound to the client that starts it (#152).** For `StartSession` only, the pipe server reads the client's token: on a short-lived thread of its own it calls `ImpersonateNamedPipeClient`, opens the thread's token (`OpenThreadToken`, as itself) and reverts (`RevertToSelf`) before the thread ends, so no pool thread ever runs impersonating. Clients connect at the identification level, which allows exactly that. The user SID and the Terminal Services session id of that token, never anything in the message, become the session's owner (`ClientIdentity`), stored with the session and published in `Enforcement`. If the client can't be identified, the start is refused with `ProtocolError::Internal` (fail closed; `keitora-ipc` doesn't change). A request handled in the process without a pipe (tests, and nothing else today) comes from the service process itself.
- The monitor ends only processes whose token user is the owner's SID and whose session is the owner's session, never `SYSTEM`, `LOCAL SERVICE` or `NETWORK SERVICE`. `Owner` narrows that further: `Owner::InteractiveUser`, which the installed service uses, takes the starter as they are; `Owner::User { sid, session_id }`, which `--console` uses with its own user (`Owner::current_process()`), ends nothing unless the starter is that user in that session. The monitor no longer asks Remote Desktop Services who is at the console.
- **Elevated processes of the starter are ended too** (finding L1, maintainer decision, accepted): a process that runs as the same SID at high integrity, through "Run as administrator", is still the user's; not ending it would make elevation a way out of every session.
- **Not persisted yet.** The owner lives in memory with the session. T-2.7, which restores a session after a restart, must restore its owner too, and load its blocklist again from the store by id, or a restored session, strict ones included, enforces nothing.

### How processes are found and ended

- **Polling every 500 ms** on a thread of its own (`POLL_INTERVAL`), and only while something is blocked and the blocklist has an app target: a list of sites only reads no process at all. Each scan lists process ids with `K32EnumProcesses` (kernel32, so no new DLL and no new dependency) instead of `sysinfo`, which the roadmap suggested: only ids are needed, and every fact about a process comes from a handle the monitor opens itself.
- **Failures stay local.** Looking at each process runs inside `catch_unwind`: one that panics is logged once and the scan goes on with the next process. A whole scan that panics is logged and the next runs with its rules rebuilt. Each finished scan moves a counter; the service's main loop checks it every tick (`ProcessMonitor::check_progress`), and after `STALL_CHECKS` = 10 ticks without a finished scan, as when a system call never returns, logs an error once, and again when scans resume.
- **Process identity.** The monitor opens each process with `PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE` and keeps that handle until it is done with it; Windows doesn't reuse a process id while a handle to its process is open. To end it, it opens the same id again with `PROCESS_TERMINATE` only, which therefore reaches the process it inspected. Each handle has the least rights its step needs.
- **What is blocked.** The image path comes from `QueryFullProcessImageNameW` with flags 0; if it can't be read, the process is left alone. Protected programs come from `GetSystemWindowsDirectoryW` (if it fails, nothing is blocked, and every scan tries again) and from Keitora's executables: the service's module path and `keitora-service.exe`, `keitora-nmh.exe`, `keitora-desktop.exe` and `Keitora.exe` next to it. A protected (PPL) process, or one whose protection can't be read, is never ended, nor is the service itself.
- **Short names, without following links.** A path with a `~` on a local drive (`GetDriveTypeW`: fixed, removable, CD or RAM disk; never a network drive or a UNC path) is expanded once per process, keyed by its id and creation time. The monitor reads the image's kernel path (`QueryFullProcessImageNameW` with `PROCESS_NAME_NATIVE`), requires it to be under a `\Device\HarddiskVolumeN\` device, and opens it with `NtCreateFile`: `OBJ_DONT_REPARSE`, so any symbolic link, junction or mount point on the way fails the open (`ERROR_REPARSE_POINT_ENCOUNTERED`, measured on Windows 11); `FILE_READ_ATTRIBUTES | SYNCHRONIZE` only, every share mode, `FILE_OPEN` of a non-directory, and `FILE_COMPLETE_IF_OPLOCKED`, so an oplock another process holds doesn't make it wait. The open file's name from `GetFinalPathNameByHandleW(FILE_NAME_NORMALIZED | VOLUME_NAME_DOS)` is the long form. Both forms are asked: protected if either is, else blocked if either is. Any failure checks the short form only and is logged once, without the path. `GetLongPathNameW`, which follows links, is no longer used: as `SYSTEM` it could be sent to a remote share and authenticate there with the machine account, and wait on the network.
- Just before ending a process, the monitor checks that the published copy is still the one its scan started with and that it still blocks at that instant; if not, the scan ends there.

### Recording blocks off the enforcement path

- Each ended process is put, with `try_send`, on a bounded queue of 1,024 records: the app target's name (never a path) and the time of the service's clock. A full queue drops the record and counts it; the count is logged later. A recorder thread of its own drains up to 64 queued records at a time, takes the engine's lock once, stores them in one transaction (`Store::record_block_events`) and publishes each as `TargetBlocked`. So a reader holding `keitora.db`, or a busy engine, delays the record, never the termination, and a program relaunched in a loop costs one flushed commit per batch.
- `ProcessMonitor::shutdown` stops the scanning thread and waits for it, so nothing is ended after it returns; records still queued are dropped, so it waits for one store write at most.

### Retention in the store

- Every block and every ended session is recorded; the store bounds the total in the same transaction as each insert: at most `MAX_BLOCK_EVENTS` = **100,000** block events and `MAX_HISTORY_ENTRIES` = **10,000** history entries, the oldest by time dropped first. A block event's target is cut to `MAX_BLOCK_EVENT_TARGET_LEN` = **512** bytes on a character boundary: the longest site pattern, so every valid target is stored whole.
- The store counts each table once, on its first record after opening or after a failed one, and keeps the count up to date; at the cap, a record deletes only the excess oldest rows through the time index. So no record counts 100,000 rows while holding the engine's lock.
- 100,000 events is almost three years at a hundred blocks a day, and keeps the table at a few MiB, so `quick_check` at open stays fast; 10,000 sessions is almost three years at ten a day. Opening the store never trims, as it never writes the file.

## Alternatives considered

- **`sysinfo` to enumerate processes** — a new dependency tree for a list of ids, and its process data would have to be ignored anyway in favour of the monitor's own handle queries.
- **Event-driven detection (ETW or WMI process-start events)** — lower latency and cost, but more code and privileges; polling meets "under 1 s" and stays an open question in `docs/architecture.md`.
- **One handle with `PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE` for every process** — simpler, but asks every process for the right to end it on every scan; holding the inspect handle gives the same identity guarantee with least rights.
- **Reading the enforcement through the engine's lock with `try_lock`** — would skip scans exactly while the store is held, which is when an attacker would hold it.
- **Publishing the blocklist at each phase change** (the first version) — a phase change then reached the monitor only when a tick observed it, and a tick waits on the store; publishing the schedule removes that wait at no cost.
- **The console session's user, from `WTSQueryUserToken`, as the owner** (the first version) — ended the processes of whoever was at the console, not of who started the session, and nothing in another Terminal Services session; binding to the starter fixes both.
- **Identifying the client by process id (`GetNamedPipeClientProcessId`)** — the id may already name another process by the time it is opened; the token captured at connection is the client's own.
- **Expanding while impersonating the process's user** — would still follow links, only with the user's credentials; refusing reparse points removes the link altogether.
- **A rate limit on block events instead of retention** — would undercount attempts for T-3.10.
- **Recording on the monitor's thread** — a reader holding `keitora.db` would delay the next termination by the busy timeout.

## Consequences

- A blocked program lives up to about 500 ms plus one scan, phase changes included.
- Each scan opens every process once while an app can be blocked; ETW stays the path if that cost becomes measurable.
- Under a sustained flood of blocks while the store is held, some block events are dropped and only counted in the logs.
- Only the starter's processes, in the session they started from, are ended: another account's programs in the same session (`runas`), and the starter's programs in another session, are left alone ([threat model](../threat-model.md)).
- A program whose short path crosses a reparse point, or lies on a volume that isn't a `HarddiskVolume` device, is matched on its short form only: such a link can still evade a path target, never make the service open a remote file.
- Until T-2.7, a restored session has no owner and enforces nothing.
- `Keitora.exe` is protected by name in the service's folder ahead of T-6.1, which decides the installed names; until then a manual install in a folder users can write to lets any program named `Keitora.exe` there be protected.
