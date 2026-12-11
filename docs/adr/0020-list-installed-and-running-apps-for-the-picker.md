# 0020 — List the picker's apps from the Start Menu and the client's processes, parsed structurally, outside the engine's lock

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

T-2.8 answers `ListInstalledApps`, which the desktop app's **Add application** dialog (T-3.8) searches. The roadmap asked for Start Menu shortcuts and running processes, "with icons where possible". Until now the engine answered an empty list.

The service runs as `SYSTEM`. A user controls every file of their own Start Menu, and can plant junctions in it, hold files open, take opportunistic locks on them and write any bytes into a `.lnk` file. The usual way to read a shortcut, `IShellLink` with `IPersistFile` and `Resolve`, loads shell extensions into the calling process, tracks links across volumes and can reach the network, where `SYSTEM` signs in with the machine account. Icons mean parsing PE resources and icon locations the user chose. Which processes run is also personal: another user's programs must not be shown to a client.

The engine answers every request under one lock, held during SQLite writes that wait up to the busy timeout while any reader holds `keitora.db` ([ADR-0017](0017-service-engine-one-owner-under-one-lock.md)). Walking the disk under that lock would hold up every request and tick; waiting for it would make the picker hang whenever a reader holds the store.

## Decision

### Protocol

- `InstalledApp` gains `path: Option<String>` and `running: bool`; `v` stays 1 ([ADR-0014](0014-ipc-protocol-wire-format.md)). `running` is required, so an item without it is malformed: before T-2.8 the service never sent an item, and no client reads one yet. `path` may be absent or `null`, like `windows_exe`. No icon is sent; an `icon` field a later peer adds is ignored as every unknown field is.
- **No icons from the service.** They become a desktop-app concern in F3, with the mockup's letter avatar as the fallback. No version resource is read either: a running program without a shortcut is named after its file name.

### Sources, by who asks

- **The pipe identifies the client of `ListInstalledApps`** as it does for `StartSession` ([ADR-0015](0015-named-pipe-server-design-and-limits.md), [ADR-0018](0018-process-monitor-published-snapshot-and-recorder.md)): from the token Windows captured at connection, never from the message, and passes it to `RequestHandler::handle_from`. `None` is a client it couldn't identify.
- **Shortcuts** of the common Start Menu (`%ProgramData%\Microsoft\Windows\Start Menu\Programs`, the same variable as the data folder) and, for an identified client, of its own `Programs` folder at its default place below its profile: `ProfileImagePath` of `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\<SID>` (admin-only, through `keitora_sys::registry::local_machine_string`), then `AppData\Roaming\Microsoft\Windows\Start Menu\Programs`. A SID without a profile, or a text that isn't a SID, adds nothing. A redirected `AppData` (`HKCU\…\User Shell Folders`, which the user controls and which can be a network share) is never read: its shortcuts are missed rather than sending `SYSTEM` to a path the user chose.
- **Running programs:** the image paths (`QueryFullProcessImageNameW`, flags 0) of processes whose token user is the client's SID, in every Windows session, as the process monitor's rule (#10, #152). Never `SYSTEM`, `LOCAL SERVICE` or `NETWORK SERVICE`, even for a client that is one of them, and none for an unidentified client.

### Reading shortcuts as `SYSTEM`

- **Walking a folder tree without following links.** `keitora_sys::file_system::Directory` opens the root by its NT path (`\??\C:\…`, a drive path on a local drive only) and every folder and file below it relative to its parent's handle, all with `NtCreateFile` and `OBJ_DONT_REPARSE`. A junction, symbolic link or mount point is never followed: not the root, not a folder on the way to it, not one swapped in while the walk runs. So a user can't point their `Start Menu` at another user's, or at a network share. Entries flagged as reparse points are skipped without an open. Entries are listed with `GetFileInformationByHandleEx(FileFullDirectoryInfo)`, parsed from bytes.
- **Never waiting for another process.** Opens share everything and use `FILE_COMPLETE_IF_OPLOCKED`; an open that broke someone's opportunistic lock is closed and the file skipped, so its holder can't make the walk wait. A file held without read sharing fails at once and is skipped.
- **Bounds** (`apps::ScanLimits::DEFAULT`): at most 10,000 entries per folder tree, 8 levels deep, 64 KiB per shortcut (a larger one isn't read) and 16 MiB read in all. Real shortcuts are a few KiB, up to about 20 KiB with a property store.
- **Parsing (MS-SHLLINK) from the bytes alone**, never COM, `IShellLink`, `IPersistFile` or `Resolve`: the header (size `0x4C` and the class id), the `LinkTargetIDList` skipped by its size, the `LinkInfo` with every offset checked to lie past its header and inside it, `StringData` skipped by its counts, and every extra data block skipped by its size whatever its signature, up to the terminal block, which is required. The target is `LocalBasePath` followed by `CommonPathSuffix`: their Unicode forms when the `LinkInfo` has them, otherwise their ANSI forms in the system's ANSI code page (`MultiByteToWideChar(CP_ACP, MB_ERR_INVALID_CHARS)`), because Windows writes no Unicode form when that code page holds every character (`é` in code page 1252). A network-only `LinkInfo`, `ForceNoLinkInfo`, or anything that doesn't fit gives nothing. It never panics; its work is linear in the file's size.

### The list

- **One entry per program**, keyed by its full path ignoring letter case. Installed and running is one entry, running, with the shortcut's name; among several shortcuts to one program, the first by name ignoring case, then name, then path, so the result doesn't depend on the order of the sources.
- **What is offered:** local drive paths (`C:\…`) to a file whose name ends in `.exe`, any case. Left out: uninstallers (a shortcut name containing `uninstall`, or a file name containing `uninstall` or starting with `unins`), and every program `keitora_core::app::ProtectedProcesses` protects, found as the monitor finds them (`explorer.exe` and the `System32` list in `GetSystemWindowsDirectoryW`, Keitora's executables next to the service's module): a target naming one would never block anything. If the Windows directory can't be read, the request answers `internal`.
- **Every entry makes a valid app target** (`Blocklist::validate`): `windows_exe` is the file name of `path`; a name over `MAX_NAME_LEN` is cut on a character boundary; a name that isn't usable (empty, a control or bidirectional character) is replaced by the file name's; a path over `MAX_APP_ID_LEN` is left out rather than offered by file name alone, which would block every program of that name.
- **Order:** running first, then name ignoring case (`str::to_lowercase`), then path ignoring case. Pages as every other list (`PageRequest`, `next_offset`).

### Outside the engine's lock

`ServiceEngine::handle_from` answers `ListInstalledApps` before it takes the lock, and so doesn't observe the clock first, an exception to [ADR-0017](0017-service-engine-one-owner-under-one-lock.md)'s "every request observes": the request reads nothing the lock guards and changes nothing, so there is nothing to order it against. The list is built afresh for every page; each page is consistent on its own, as programs start and end between two pages. Nothing logs a program's name or path.

## Alternatives considered

- **`IShellLink` / `IPersistFile` to read shortcuts** — the documented API, but it loads shell extensions into a `SYSTEM` process, tracks links and can reach the network.
- **`SHGetKnownFolderPath` for the folders** — follows the user's folder redirection, which they control and which may point to a network share, and loads `shell32` into the service.
- **Walking with `std::fs`** — follows junctions unless every entry is checked first, which leaves a window between the check and the open, and has no way to skip a file under an opportunistic lock without waiting.
- **Icons extracted by the service** — parsing user-controlled PE and icon resources as `SYSTEM`; the desktop app can render them as the user.
- **Listing shortcuts in the desktop app, as the user** — keeps user-controlled `.lnk` files out of a `SYSTEM` process altogether, which is what issue #12 proposed; not evaluated in T-2.8, whose roadmap entry placed the endpoint in the service. Accepted at the F2 phase review with the residual exposure tracked in #179, #180 and #181; T-3.8 may revisit it.
- **A cached list across pages** — fewer walks while paging, but a stale `running` flag right after a program ends, and a cache to bound per client; a walk takes well under a second.
- **Answering under the engine's lock** — the picker would wait for the store's busy timeout, and a slow walk would hold up every request and tick.

## Consequences

- The picker shows shortcuts of the common and the client's own Start Menu and the client's running programs, without icons; the desktop app draws them (F3).
- A user whose `AppData` is redirected sees only the common Start Menu and their running programs. Shortcuts whose path crosses a reparse point, or whose files are held or oplocked, are skipped silently.
- Each `ListInstalledApps` walks both Start Menus and lists the processes: bounded by `ScanLimits`, off the engine's lock, but on the pipe server's blocking pool, so a flood of such requests from one user can keep that pool busy within the pipe's rate limits.
- `keitora-sys` gains `Directory` (`NtCreateFile` relative opens, `GetFileInformationByHandleEx`), `globalization::decode_ansi` and `registry::local_machine_string`, with the `Win32_Globalization` and `Win32_System_Registry` features of `windows-sys`.
