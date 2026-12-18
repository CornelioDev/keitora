# 0021 — Desktop IPC client: trust the pipe by its owner and group, one connection per request, bindings from mirror types

- **Status:** Accepted
- **Date:** 2026-12-11

## Context

T-3.1 gives the desktop app (`apps/desktop/src-tauri`, crate `keitora-desktop`) its client of the service's named pipe: one Tauri command per protocol request ([ADR-0016](0016-desktop-data-layer-and-tauri-command-contract.md)), the service's events re-emitted to the frontend, and TypeScript types generated with `tauri-specta`.

Three questions had answers that are costly to change once more clients exist:

1. **Whom the client trusts to serve `\\.\pipe\keitora`.** A standard user can create a pipe with that name while the service is stopped (#7). The client must refuse such a server before it sends anything. The obvious check, opening the server process's token (`GetNamedPipeServerProcessId`, `OpenProcessToken`), doesn't work: a standard user can't open the token of a `SYSTEM` process, and `WTSEnumerateProcessesEx` returns no user for one either. Development needs the opposite: `keitora-service --console` serves the same pipe as the developer's own user.
2. **How the client uses connections.** The protocol answers requests by id on one connection ([ADR-0014](0014-ipc-protocol-wire-format.md)); a subscription keeps its connection for events ([ADR-0015](0015-named-pipe-server-design-and-limits.md)).
3. **Where the `specta` types come from.** `keitora-ipc` and `keitora-core` hold the protocol types, but `LockKind`, `Target` and `PomodoroPreset` have hand-written serde impls that `specta`'s derive can't see, and the pure crates are shared by every client.

## Decision

### Trust the pipe by its owner and primary group, chosen at build time

- After `CreateFileW` opens the pipe and **before anything is written to it**, the client reads the owner and primary group from the opened handle (`keitora_sys::security::object_owner`, `GetSecurityInfo`). Reading from the handle leaves no gap between the check and the connection that is used. Connections keep `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`, and `open_client` refuses anything that isn't a pipe.
- **Release builds** (`ServerIdentity::LocalSystem`) accept owner `SYSTEM` or Administrators **and** primary group `SYSTEM`. Windows only lets a process own a new object as its own user or a group it may own objects as, unless it holds `SeRestorePrivilege`, so no standard user's process, nor an administrator's unelevated one, can produce that owner (tested: `O:SY` fails with error 1307). The group tells the service apart from an elevated administrator's process, which doesn't stamp `SYSTEM` by default. An administrator could forge both, and is out of scope ([threat model](../threat-model.md)).
- **Debug builds** (`ServerIdentity::CurrentUser`) accept a pipe owned by the app's user or by its token's default owner (Administrators for an elevated app), which is what `keitora-service --console` creates.
- The choice is `ClientConfig::for_build(cfg!(debug_assertions))`: nothing at runtime (no command, argument or environment variable) picks a pipe name or an identity, so a release build can't be pointed at a user-owned pipe.
- A server that fails the check is closed and the command rejects with `{ code: "service_untrusted" }`; nothing is sent to it, not even a subscription.

### One connection per request; one long-lived subscription

- Every command opens its own connection, sends one request, reads the answer with the request's id and closes it. At most 4 requests are in flight; a busy pipe is retried for about 2 s; an answer that doesn't come within 20 s (more than the service's 10 s wait for its engine) rejects with `service_unavailable`. A request whose outcome is unknown is **never sent again**.
- A task started in Tauri's `setup` subscribes on its own connection and re-emits every event `keitora-ipc` decodes as the Tauri event `service-event`, serialized by the protocol's own types, so unknown fields never reach the frontend. Invalid frames and frames over the size limit are skipped. A lost subscription is re-made with a delay of 0.5 s doubling up to 5 s.
- Every frame from the pipe goes through `keitora-ipc`'s `FrameReader` and `decode`; an answer that isn't a valid response to the request's id rejects with `invalid_response`.
- Before sending, each command rebuilds its request from typed arguments, so fields the frontend adds are dropped, and runs it through `keitora_ipc::decode`, so an out-of-range value gets the service's own `validation` error without reaching the pipe.

### Bindings from mirror types in the desktop crate

- `apps/desktop/src-tauri/src/wire.rs` describes each protocol shape for `specta`; `tauri-specta` writes `apps/desktop/src/services/bindings.ts`, which is committed and kept exactly as generated (out of ESLint and Prettier). `services/types.ts` re-exports the generated types; `Blocklist`, `Target` and `ServiceError` stay hand-written for now.
- Unit tests check that every `wire` type reads and writes its protocol type's JSON unchanged, and a test fails while the committed bindings are stale. Regenerate with `cargo test -p keitora-desktop --lib -- --ignored regenerate_bindings`.
- `keitora-ipc` and `keitora-core` gain no `specta` dependency, and the wire format is unchanged.
- `specta` and `tauri-specta` are release candidates, pinned with `=`.

### Tauri permissions

The `main` window's capability adds only `core:event:allow-listen` and `core:event:allow-unlisten` to T-3.3's four window permissions. It never grants `allow-emit` or `allow-emit-to`, so the frontend can't forge a `service-event`. App commands need no per-command permission, as the window loads only local content.

## Alternatives considered

- **Check the server process's token** (`GetNamedPipeServerProcessId` + `OpenProcessToken`): what #7 proposed, but a standard user can't open a `SYSTEM` process's token.
- **Compare the server's process id with the one the Service Control Manager reports** (`QueryServiceStatusEx`), plus server session 0: can't be steered through the user's DosDevices map, and needs no assumption about token defaults. Not done in T-3.1; it is the suggested hardening in #195, shared with the native messaging host (T-4.1).
- **Owner only, without the group**: an elevated administrator's development server would pass as the service.
- **A runtime switch for the development pipe** (argument or environment variable): a release build could then be pointed at a user-owned pipe.
- **One multiplexed connection** for requests and events: fewer connections, but a dropped connection loses every request in flight, and the client must route answers by id. Not needed at the UI's request rate.
- **Derive `specta::Type` in `keitora-ipc`** (behind a feature): one description of each type, but the hand-written serde impls would generate wrong types, and every client crate would pull in `specta`.
- **Hand-written TypeScript types**: what T-3.2 started with; nothing would catch them drifting from the Rust types.

## Consequences

- A standard user, or another account, serving `\\.\pipe\keitora` while the service is down is refused by release builds. A process already running as the same user can still steer the name through its DosDevices map to another `SYSTEM` pipe that lets users create instances (#195); such a process can already read the app's memory.
- The release rule is reasoned from `SYSTEM` token defaults and measured pipes, not yet measured on the service installed by the MSI (#196, T-6.6). The service's `pipe_sddl` names no owner or group today; naming `O:SYG:SY` would make the rule independent of token defaults.
- Developers must run `--console` and `pnpm tauri dev` at the same elevation, or every command answers `service_untrusted`.
- Events sent while the subscription is down are lost; screens should refetch state after a reconnect (T-3.4, T-3.5).
- A later `.setup(...)` on the Tauri builder after `configure` replaces the subscription's setup; T-3.11 and T-3.13 must compose with it. (Settled in T-3.11: the startup is now a plugin, [ADR-0025](0025-tray-owned-by-rust-with-texts-from-the-interface.md).)
- A new protocol request or event needs a `wire` mirror type and a regenerated `bindings.ts`.
- `keitora-sys` gains `security::object_owner` and `Token::default_owner_sid`.

## Addendum (T-4.1): the native messaging host shares the rule

- The rule moves to `keitora_sys::server_identity`: `ServerIdentity::serves(pipe)` reads the opened pipe's owner and primary group and applies the release or debug rule above, and a pipe whose owner can't be read is untrusted. It calls no Win32 function itself and holds no `unsafe` code; it lives in `keitora-sys` so that the desktop app and `keitora-nmh` apply one rule, not two copies. The desktop re-exports `ServerIdentity` and behaves as before.
- `keitora-nmh` connects once, at start, through `open_client` (identification level), and checks the server before writing anything; an untrusted or absent server ends it with a non-zero exit code, and it never reconnects. A release build always connects to `\\.\pipe\keitora` served by `SYSTEM`.
- A debug build of the host defaults to `\\.\pipe\keitora` served by its own user, like the desktop's, and reads two environment variables so that its tests can serve a pipe of their own: `KEITORA_NMH_PIPE` (the pipe's name) and `KEITORA_NMH_TRUST=system` (apply the release rule, which can only make the check stricter). Release builds ignore both (`Target::for_build`, unit-tested), so the statement above, that nothing at runtime picks a release build's pipe or identity, still holds.
