# Threat model

Keitora has two very different kinds of "attack", and this project treats them differently.

| | Strict-mode bypass | Security vulnerability |
|---|---|---|
| Who | The user, against their own commitment | Anyone, against the user or their machine |
| Example | Killing the service as an administrator | A standard user gaining `SYSTEM` through the pipe |
| Severity | Feature limitation | Security issue |
| Report via | Public issue (label `strict-mode`) | Private report, see [SECURITY.md](../SECURITY.md) |

## Assets

- The integrity of an active strict session (the user's commitment).
- The machine itself: the service runs as `LocalSystem`, so it is a privilege boundary.
- The user's blocklists and history (personal, kept local).

## Security: the service as a privilege boundary

Because the service runs as `SYSTEM` and accepts input from user-level processes, it must never let that input reach a privileged action other than the ones it was designed for.

- Every IPC message is size-limited and validated before use; parsing is fuzzed (`cargo-fuzz`) post-MVP.
- Clients can never supply a path, command, or registry key that the service then executes or writes. Process blocking terminates matching processes; it never launches anything.
- The pipe is created with an explicit DACL: `SYSTEM` full access, the interactive user `0x12019b` (everything a client needs, without `FILE_CREATE_PIPE_INSTANCE`) and the account the service itself runs as; remote clients are rejected (`PIPE_REJECT_REMOTE_CLIENTS`).
- **Pipe instances (M1 and M1b), fixed in production for instance creation:** the pipe's DACL used to give the interactive user `FRFW`, which includes `FILE_APPEND_DATA`, that is `FILE_CREATE_PIPE_INSTANCE` on a pipe, so a process of that user could create extra instances of `\\.\pipe\keitora` and answer clients in the service's place (spoofed responses) or use up its instances. The interactive user's ACE is now `0x12019b`, which doesn't include that right (`keitora_service::pipe::pipe_sddl`), and clients open the pipe through `keitora_sys::named_pipe::open_client` with that explicit access mask (`CLIENT_ACCESS`) instead of tokio's `GENERIC_READ | GENERIC_WRITE` (issue #133). **Installed, the service runs as `SYSTEM`** and the DACL grants the right to create an instance to no user, so no process of the interactive user can serve the name in the service's place or fill the pipe's instances. That closes M1, and the instance-creation path of M1b, but not every way to deny service: a process of the same user can still open up to 64 legitimate client connections and hold them open, so the desktop app and the native messaging host can't connect, because the server has no idle timeout (T-2.4 behavior; tracked separately as connection exhaustion). Clients open the pipe at the *identification* impersonation level (`SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`, as tokio's `ClientOptions` did): while the service is stopped anyone may serve `\\.\pipe\keitora`, and that level keeps such a server, even one holding `SeImpersonatePrivilege`, from acting as the user whose client connects to it. **Under `--console`** (development) the service runs as the interactive user and needs an ACE of its own to create the instances it serves clients on, so that same user keeps the right and the development mode keeps the exposure by design; what is deployed to users does not. Measured on Windows 11 26200: Windows checks `FILE_CREATE_PIPE_INSTANCE` in `CreateNamedPipeW` only, not when a client opens the pipe's other end, so the narrow DACL is what closes both findings; asking for the narrow mask on the client side is defense in depth (every client asks for only what it needs) and a guard in case a future Windows build does check the right there. Impact where the exposure remains: a spoofing instance can read the contents of the requests of clients that connect to it (for example typed text or lock reasons the UI sends) and can show false state in the UI (for example "session ended"), but it cannot affect actual enforcement: blocking and strict mode live in the service and do not depend on the pipe, so this is not a strict-session bypass. Other mitigations, unchanged: the service creates the first instance with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so no one can take the name over before it, and it never trusts what clients send; the instance count is capped (`max_instances` = 72) and the service serves at most 64 connections. Filling the instances to deny new clients now needs the create right, which an installed service grants nobody; under `--console` a process of the same user can still fill the slots and make the service's own attempts to create the next instance fail (it retries every 500 ms). Administrators are out of scope either way: they can take ownership of any object and rewrite its DACL.
- `%ProgramData%\Keitora` is writable only by `SYSTEM`, preventing DLL planting and database tampering. This holds from T-5.3 on; until then any standard user can write there (see the logs below).
- **The process monitor (T-2.6, [ADR-0018](adr/0018-process-monitor-published-snapshot-and-recorder.md))** ends processes as `SYSTEM`, so it only ends the processes of the user who started the session, in every Windows session of that user; never another user's. The pipe server reads the starter's SID from the client's token when the session starts, never from the message (#152); a start whose client can't be identified is refused. It never ends a `SYSTEM`, `LOCAL SERVICE` or `NETWORK SERVICE` process, nor a protected (PPL) one, and never launches anything. Its residual exposure:
  - **Short names.** To expand an 8.3 path, the service opens the image file by its kernel path under a local `HarddiskVolume` device with `OBJ_DONT_REPARSE` and attributes-only access, and reads its normalized name; it never follows a symbolic link, junction or mount point, so a user can't send `SYSTEM` to a network share, where it would authenticate with the machine account and could wait on the network. A program whose short path crosses a reparse point is matched on its short form only, which a link named like an 8.3 alias can use to evade a path target; it is still caught by a name target that fits 8.3.
  - **Protected by name until T-6.1.** Keitora's own executables are protected by file name next to the service's module. Installed under `Program Files` that folder is admin-only; but until T-6.1 decides the installed names and folder, a manual install in a folder users can write to lets any program a user names `Keitora.exe` (or one of the other Keitora names) there be protected, and so never blocked.
- The service binary is installed under `Program Files` (admin-only write).
- `unsafe` code is confined to `crates/keitora-sys`, one safe wrapper per Win32 call, and reviewed with extra care; every other crate has `#![forbid(unsafe_code)]`, so the compiler enforces the boundary ([ADR-0012](adr/0012-isolate-unsafe-code-in-keitora-sys.md)).
- The first thing the service does is restrict DLL loading to `System32` (`SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)`), so a DLL planted in its folder, the working folder or `PATH` isn't loaded by name; if that fails, it refuses to run. DLLs in the executable's import table are resolved before that, which the `Program Files` install covers.
- Logs never hold blocklists or other user data. A log folder that can't be used doesn't stop the service: otherwise breaking it would switch off blocking. The service only appends to today's file in `logs` and deletes the oldest files whose names start with `keitora` and end with `log` beyond 14, oldest by creation time.
- **Open until T-5.3:** `C:\ProgramData` grants `BUILTIN\Users:(CI)(WD,AD,WEA,WA)`, which `Keitora` and `logs` inherit even when `SYSTEM` creates them. So any standard user can, at any time, not only before installation:
  - create files in `logs`, or with Developer Mode symbolic links, such as tomorrow's `keitora.<date>.log`, which the service would then open and append to;
  - hold an opportunistic lock on a planted file, so that the appender's open or delete hangs while it holds its lock. Records go through a writer thread of their own, so only that thread hangs: the threads that log go on, and once 16,384 records wait, new ones are dropped, so logging stops until the lock is released;
  - steer which files the retention deletes, through the creation times of planted files;
  - create `%ProgramData%\Keitora` before installation and point it or `logs` elsewhere with a junction;
  - plant `keitora.db`, the store's database, before the service creates it. Once `SYSTEM` has created it, Users can only read it and can't delete it. The store validates what it reads, refuses a schema, root pages or format other than its own, runs no SQL from the file, and refuses to run with an SQLite that has WAL, so a planted `keitora.db-wal` is never read ([ADR-0013](adr/0013-store-snapshot-in-place-and-never-reset.md)). But the data in a planted file, a strict session's snapshot included, is whatever its author chose;
  - plant `keitora.db-journal` before the database exists and keep it open without `FILE_SHARE_DELETE`. Under `journal_mode = PERSIST` it then stays the store's journal, so its owner can later write a hot journal into it, which `SYSTEM` plays back into the database at the next read on its running connection, so at any time while the service runs. That injects pages into a database `SYSTEM` created, after the store checked it.

  T-5.3 fixes this: the service creates `Keitora` with a protected, non-inherited DACL (`SYSTEM` and Administrators full control, Users read only), checks or resets the owner and DACL if the folder already exists, refuses `Keitora` or `logs` if either is a reparse point, and falls back to logging on stderr if any of that fails. Before opening the store, it checks that `keitora.db` and its `-journal`, `-wal` and `-shm` files are absent or are regular files owned by `SYSTEM` or Administrators, with no write access for users, not reparse points, and with a link count of 1, and it refuses a foreign journal.
- Release binaries are signed, and release artifacts carry build provenance attestations.

## Strict mode: bypass attempts and defenses

| Bypass attempt | Defense | Phase |
|---|---|---|
| Close the UI | Logic lives in the service | F2 |
| Kill the service | Runs as `SYSTEM`; automatic recovery | F2, F5 |
| Reboot | Persistent snapshot, restored on start | F2 |
| Fill the disk so that a strict session can't be saved | A strict session starts only once its first snapshot is on disk; later checkpoints overwrite it in place and need no new space, and a failed one keeps the session in memory and is retried ([ADR-0013](adr/0013-store-snapshot-in-place-and-never-reset.md), [#48](https://github.com/CornelioDev/keitora/issues/48)) | F2 |
| Edit, delete or add a blocklist during a strict session | The service refuses every blocklist change until the session's timer ends (`Engine::can_edit_blocklist`, T-1.6) | F2 |
| Change settings during a strict session | Settings hold only the preset of later sessions; `UpdateSettings` never touches the running session ([#18](https://github.com/CornelioDev/keitora/issues/18)) | F2 |
| Change the system clock | Remaining time uses a monotonic clock | F5 |
| Sleep or hibernate until the session is over | Time asleep doesn't count toward a session: the service's clock reads the unbiased interrupt time ([ADR-0010](adr/0010-session-time-as-active-time.md)) | F2 |
| Disable or remove the extension | `ExtensionInstallForcelist` policy + heartbeat | F4, F5 |
| Incognito / InPrivate | Browser policies | F5 |
| Use another browser | Browsers without the extension are blocked as apps | F4 |
| Rename the executable | Match by path as well as name (MVP); hash/signer post-MVP. Launching through an 8.3 alias of the file name (`EPICGA~1.EXE`) evades name and path rules in the pure matcher, so the service expands short names before matching (T-2.6), without following reparse points: a short path through a link is matched on its short form only | F1, F2 |
| Run the blocked program as administrator | Elevated processes of the user who started the session are ended like any other of theirs: same SID, whatever the integrity level (maintainer decision, T-2.6 review L1) | F2 |
| Run the blocked program as another account in the same session (`runas`, a second local account) | **Not covered.** Only the starter's own SID is enforced, so a program run under another account's credentials is left alone. It needs that account's password; a standard-user daily account with no other credentials closes it | — |
| Sign out and in again during a strict session (a new Windows session id) | The installed service enforces the starter's SID in every Windows session, so the new session's programs are ended like the first's (T-2.6 review H3) | F2 |
| Use it from another Windows session of the same user (Remote Desktop, fast user switching) | Enforced: the starter's processes are ended in every session of theirs. Another user's sessions are never touched ([#152](https://github.com/CornelioDev/keitora/issues/152)) | F2 |
| Restart the service to drop the session's owner | Until T-2.7 restores a session after a restart, with its starter's SID and its blocklist, a restored session enforces nothing | F2 (T-2.7) |
| Uninstall | MSI refuses while a strict session is active | F5 |
| Edit the database | `SYSTEM`-only ACL | F5 |
| Determined local administrator | **Out of scope.** The goal is to make bypassing costlier than waiting, not impossible. Users can run their daily account as a standard user for stronger guarantees. | — |

Because the code is public, defenses must not rely on obscurity: every mechanism above should hold even when the reader knows exactly how it works.
