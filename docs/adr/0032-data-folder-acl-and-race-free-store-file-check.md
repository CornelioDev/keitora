# 0032 — Lock the data folder to SYSTEM and Administrators, and check the store's files by handle

- **Status:** Accepted, extended by [ADR-0038](0038-judge-a-found-data-folder-and-report-refusals-in-the-event-log.md) (a refusal also goes to the event log, and the installer uses the store's check)
- **Date:** 2026-12-23

## Context

The service keeps its database, its rollback journal and its logs in `%ProgramData%\Keitora`. `C:\ProgramData` grants `BUILTIN\Users:(CI)(WD,AD,WEA,WA)` and `(OI)(CI)(RX)`, which a folder created in it inherits, even by `SYSTEM`. Until this task any standard user could therefore, at any time ([threat model](../threat-model.md)):

- plant `keitora.db` before the service created it, or `keitora.db-journal` before the database existed and keep it open, so that `journal_mode = PERSIST` kept it as the store's journal; `SYSTEM` would then play back whatever hot journal its owner wrote, at any read, while the service runs (T-2.2 review M2 and N3, [ADR-0013](0013-store-snapshot-in-place-and-never-reset.md));
- name another user's SID as a restored session's starter in such a file ([ADR-0019](0019-restore-a-session-after-a-restart-and-fail-closed.md));
- read `keitora.db`, and so hold SQLite's `SHARED` or `PENDING` lock, which keeps the store from writing or the engine from starting (T-2.7 review M2);
- point `Keitora` or `logs` elsewhere with a junction, or plant and lock log files (#9, #14).

ADR-0019 added an interim check of the store's files, before and after the store opens, that read each file by its path (`GetNamedSecurityInfoW`): a file swapped between the check and the open, a hard link to a file elsewhere, and a data folder a user owns weren't caught (T-2.7 review N1 and L3). A console run could also leave a `%ProgramData%\Keitora` owned by a user, which an installed service must not adopt silently (#190).

## Decision

### The data folder's DACL

`keitora_service::data_dir::DATA_DIR_DACL` is `D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`: protected, so nothing is inherited from `C:\ProgramData`; full control for `SYSTEM` and Administrators on the folder, inherited by its files and subfolders; **no access for anyone else, not even to read**, so no user can hold a lock on the database. It names no owner: whoever creates the folder owns it, `SYSTEM` for the service. No account but `SYSTEM` and Administrators gets write access, so the store's file check keeps trusting only those two (`ADMIN_ACCOUNTS` is unchanged, #177), and the files the folder hands down pass it.

### Securing the folder at every start

Service mode calls `secure_data_dir` in `service_main`, before logging is set up and before the store opens. Console mode never calls it and changes no ACL.

- **Missing:** created with `CreateDirectoryW` and that descriptor. Nothing else can be in it yet.
- **Existing:** opened as itself (`FILE_FLAG_OPEN_REPARSE_POINT`, without `FILE_SHARE_DELETE`, so it can't be renamed or replaced while held) and judged from the handle: a reparse point is refused (`DataDirRefused::ReparsePoint`), then anything that isn't a directory (`NotADirectory`), then an owner other than `SYSTEM` or Administrators (`Owner`). `logs`, if present, is judged the same way, and held. Only when everything passes is anything changed:
  - the folder's DACL is set from the handle with `SetKernelObjectSecurity`, which writes the descriptor exactly as given and propagates nothing;
  - so the service propagates it itself: each file and folder directly in `Keitora`, opened as itself, gets exactly what it inherits from the folder (the same ACEs flagged `ID`, with `OI` and `CI` kept for a folder). It doesn't go into subfolders, but for `logs`, whose own DACL is set as a required step and whose files are reset the same way. A child that can't be opened is left as it is, and so is a file with more than one hard link, whose other names may be anywhere, such as a system file whose DACL `SYSTEM` must not replace. The service uses none of them but the store's files, which the check below judges as they are, and log files;
  - `logs` is judged again after the reset, as one could have been created between the check and the reset, while users could still add to the folder.
- **Refused:** nothing is changed, the reason goes to stderr only, never to files in that folder, and the runtime runs without a data folder: no engine, every request answered `internal`. The text names the folder and what an administrator should do, and no account. A failure to create, open, read or change the folder is refused the same way (`DataDirRefused::Io`): the service fails closed. It never takes over a folder a user owns (#190): an administrator moves it away or takes ownership, then restarts the service.

`SetKernelObjectSecurity` was chosen over `SetSecurityInfo`/`SetNamedSecurityInfoW` because its effect is exact: no inheritance computed from the parent and no propagation that the service doesn't control, so no tree walk that could follow a junction. Measured on Windows 11: the folder keeps `P`, and the children keep their `ID` flags (not the descriptor's `AI` flag, which changes nothing the service or a later propagation relies on).

### The race-free check of the store's files

`keitora_service::store::StoreFiles` replaces ADR-0019's path-based check:

- `StoreFiles::hold(data_dir)` opens the data folder and each of `keitora.db`, `keitora.db-journal`, `keitora.db-wal` and `keitora.db-shm` that exists, as themselves, sharing reading and writing (so SQLite can open them) but not deleting. The handles include `FILE_READ_DATA`, though nothing is read: Windows applies a handle's share mode to others only while it holds a right to the data, so a handle with `READ_CONTROL` and `FILE_READ_ATTRIBUTES` alone wouldn't keep a file from being deleted or renamed (measured on Windows 11). Who owns them doesn't matter here. If the folder is a reparse point or not a directory, nothing in it is opened.
- `StoreFiles::check()` reads everything from the handles (`GetFileInformationByHandle`, `GetSecurityInfo`): the folder must be a directory, not a reparse point, owned by `SYSTEM` or Administrators, and no other account may add files or subfolders, delete what is in it (`FILE_DELETE_CHILD`) or change it; each file a regular file, not a reparse point, with exactly one link, owned by `SYSTEM` or Administrators and writable by no other account (`check_security`, the decision ADR-0019 introduced). The folder's own DACL is checked, beyond its owner, because the next point relies on it.
- The runtime holds them, checks, then releases only the journal's handle just before `Store::open`, and keeps the folder's and the others until the open has returned. The journal is released because SQLite plays back a hot journal at the first read in its default `DELETE` mode, before the store can set `PERSIST`, and then deletes it, which a held journal would refuse: the service's own crash recovery would fail. That leaves no gap in service mode: the folder, held and judged, lets only `SYSTEM` and Administrators create, delete or rename a file in it, so no one else can put another journal in its place between the release and the open.
- The files are checked again after the open, as opening may create the database or a new journal.

### What each mode does with the verdict

- **Service mode** (`Owner::InteractiveUser`): if either check fails, the store isn't used: before the open, it isn't opened at all, so a foreign journal is never played back nor kept; after it, it is closed again. There is no engine; the runtime retries as for any store it can't open (1 s, doubling up to 30 s), logs the reason once at `ERROR` and the retries at `DEBUG`, naming no account and no path. A restored session therefore always keeps its starter in service mode: ADR-0019's `OwnerTrust::Nobody` no longer happens there.
- **Console mode** (`Owner::User`): nothing is refused, and ADR-0019's rule stands: from files that fail, a restored session keeps its starter only if it is the console's own user.

This amends ADR-0019's "The stored starter is trusted only from files only admins can write": the same decision on an owner and a DACL, made race-free and extended to the WAL files, link counts and the folder, and refusing the files instead of only dropping the starter in service mode.

## Alternatives considered

- **Users read-only on the folder and its files** (the earlier plan in the threat model): a reader can still hold SQLite's `SHARED` or `PENDING` lock on the database, and the logs hold nothing users need. No access is simpler and closes the lock.
- **Take ownership of a folder a user owns and reset it.** Silent adoption of a user's files, a console run's store included, would make the service trust data a user wrote (#190); refusing is visible and leaves the choice to an administrator.
- **`SetNamedSecurityInfoW` on the folder, letting Windows propagate.** It walks the tree by path, and the service would depend on how it treats reparse points inside a folder a user could write until a moment ago. A walk of one level, by handle, is enough and bounded.
- **Reset the whole tree below the folder.** A user could have planted a deep tree before the first secured start; the service only uses the folder's own files and `logs`, so one level, plus `logs`' files, keeps every start bounded.
- **Keep the journal held during the open.** SQLite couldn't delete a hot journal after playing it back, and the store wouldn't open after a crash; holding the folder covers the gap.
- **Check only the folder's owner, as the roadmap's minimum.** The release of the journal relies on no one else being able to create a file in the folder, which an Administrators-owned folder with an inherited Users ACE would still allow; checking the DACL makes that guarantee checked where it is used.
- **Keep ADR-0019's behavior in service mode (open the files, trust no starter).** Opening is exactly what plays back a planted journal and keeps it as the store's; nothing short of not opening the files protects the database.

## Consequences

- No user can plant, replace, read or lock the store's files or logs of the installed service, and a planted journal is never played back; a refused folder or file leaves the machine without enforcement, visibly (every client gets `internal`), until an administrator fixes it.
- Upgrading from a build before T-5.3 resets the existing folder at the first start. A store file a user owns, planted before then, makes the service run without its engine until an administrator removes it. A user process that opened a file there before keeps its handle's access until it closes it; a reboot ends it.
- A console run with `--data-dir %ProgramData%\Keitora`, usually not elevated, leaves a folder the installed service refuses (#190).
- The store's checks of what it reads (ADR-0011, ADR-0013) stay: console mode's files are its user's.
- T-6.1's installer may create the folder itself; it must give it this DACL or leave it to the service, and must not give users access.
- The tests that create Administrators-owned files need an elevated process; CI runs them elevated, and a local, non-elevated run skips them.
