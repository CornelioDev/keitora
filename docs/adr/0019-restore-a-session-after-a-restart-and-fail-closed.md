# 0019 — Restore the session before serving, and fail closed on anything that can't be used

- **Status:** Accepted
- **Date:** 2026-12-09

## Context

T-2.7 makes the service resume its session after a restart or a reboot, strict ones included, with the right timing. The pieces exist: the core engine restores from a validated snapshot of its active time ([ADR-0010](0010-session-time-as-active-time.md), [ADR-0011](0011-validated-engine-snapshot.md)), the store keeps that snapshot in a fixed slot that a full disk can't erase ([ADR-0013](0013-store-snapshot-in-place-and-never-reset.md)), and the snapshot names the session's blocklist by id (ADR-0011's T-2.5 addendum, [#49](https://github.com/CornelioDev/keitora/issues/49)). What was missing:

- The process monitor enforces a session for the user who started it, whose SID the pipe read from the client's token ([ADR-0018](0018-process-monitor-published-snapshot-and-recorder.md), #152). That SID lived in memory only, so a restored session ended nobody's programs: restarting the service dropped the session's owner.
- A snapshot can come back without a usable blocklist: no id (written by `Store::save_snapshot` or by a build before T-2.5), an id whose blocklist is gone, or one that fails validation. Until T-5.3 any user can write the database, so any of these may be planted on purpose.
- A store that can't be opened, or a snapshot that can't be read, left the service with no engine and no pipe ([ADR-0017](0017-service-engine-one-owner-under-one-lock.md)): nothing enforced, and the pipe's name free for any process to serve (security review M4).
- A `RandomText` session's text is never stored, and the history needs the session's start time, which wasn't stored either.

## Decision

### What is saved with the snapshot

- The slot's JSON gets three optional top-level fields next to `session` and `blocklist_id`, written by `Store::save_bound_snapshot` in the same `UPDATE` of the same fixed-size slot as the engine state, so they can never disagree or be saved apart: `owner_sid` (the starter's SID in the text form `ConvertSidToStringSidW` writes), `owner_session_id` (the Terminal Services session they started it from, for information only), and `started_at_ms` (the wall start time, in milliseconds since the Unix epoch, for the history). `EngineState` skips them, as it skips every unknown field, so `Store::load_snapshot` and ADR-0011's contract are unchanged.
- **No migration.** The slot is a text column whose value is padded to `MAX_SNAPSHOT_BYTES` (2048); the schema doesn't change, so the store's exact schema check is untouched. The longest bound snapshot (the longest preset, a 256-character text lock, a 64-byte id, a SID with 15 sub-authorities and a 48-bit authority, the largest session id and a 20-digit time) is 552 bytes.
- **Checked like everything the store reads.** A SID must be `S-1-`, an identifier authority (decimal up to 48 bits, or `0x` and 12 hexadecimal digits) and at most 15 decimal `u32` sub-authorities. The store refuses to save, and reads as `StoreError::Corrupt`, a malformed SID, an owner with only one of its two fields, a time that isn't one, and any of the fields on a snapshot with no session. A malformed SID is never read as "no owner" or as "anyone".
- The `RandomText` text is still never stored.

### How the engine restores

`ServiceEngine::new(store, clock, events)` restores before it returns, so the first request that reaches the engine already sees the restored session. It only reads the store:

- **Timing.** `Engine::restore` continues from exactly the active time stored: time while the service was stopped, asleep or the machine off is never counted ([#19](https://github.com/CornelioDev/keitora/issues/19) may change that), a paused session stays paused, and after a crash a session resumes from its last checkpoint, up to 15 seconds longer and never shorter. The first tick saves a checkpoint of the restored session.
- **Starter and start time** come from the snapshot. A session whose snapshot names no starter enforces nothing, as no SID can be guessed without ending another user's processes ([#10](https://github.com/CornelioDev/keitora/issues/10)); it keeps its lock all the same. A missing start time becomes the restore's time.
- **The blocklist is loaded again by id.** If it can't be used (no id, nothing stored with that id, or a stored one that can't be read or fails validation):
  - a **strict** session stays strict, refusing stop, pause, skip, a new start and every blocklist edit until its timer ends, and **fails closed**: it enforces, for its stored starter, every stored blocklist that can be read and passes validation, together (`Store::usable_blocklists`). Their union has no exceptions, so that one list's exception never unblocks another's site, and blocks during breaks if any of them does. With no usable blocklist it enforces nothing, and still stays strict. It never becomes idle, nor "no blocklist";
  - any other session enforces nothing, as when an unlocked session's blocklist is deleted while it runs: it can be stopped anyway.
  - A session that names no blocklist ends without a history entry, as the history names every session's blocklist.
- **`RandomText`** gets a new text from the secure random source, so the text from before the restart no longer stops it. If that source fails, there is no engine (`EngineStartError::StopText`): a restored session without a text would stop without one.
- **A `RestoreError`** (a paused strict session, a strict session counting from a cycle after the first, a first cycle out of range, an invalid lock, a session that had already ended) can only come from a changed or damaged file, and whoever can write the file could as well write an idle snapshot. It is logged at `WARN`, with the error's numbers only, and the engine starts idle; neither creating the engine nor its idle ticks and checkpoints overwrite the stored value, which only a new session replaces.
- Every failure is logged at `WARN` or `ERROR`, never with a blocklist's name or targets, a SID or a text; a store error is logged by its own message, never SQLite's text.

### What the service does meanwhile

- **The pipe first.** The service claims `\\.\pipe\keitora` before it opens the store, with a handler that answers every request with `internal` until the engine exists. The engine is then handed to that same handler, set once and never replaced, so the pipe server that answered `internal` goes on to serve it, and the name is never free, not even while switching.
- **No engine without a readable snapshot.** Any `StoreError` from `Store::open` or from reading the snapshot, or the random source failing, gives no engine, idle or not, and nothing writes the store. The service retries, opening the store again each time, after 1 s, then a delay that doubles after each failure, up to 30 s; the first failure of a row is logged at `ERROR`, later ones at `DEBUG`, and the recovery at `INFO`. A damaged snapshot keeps failing until a person repairs it; retrying it costs one `quick_check` every 30 s.
- Opening the store runs on the service's main loop, so while SQLite waits for a lock another process holds on the database (its busy timeout, 5 s), a stop request waits too.

## Alternatives considered

- **Store the starter in a new column, or a new table.** It needs a migration, and a second write or a second row could disagree with the snapshot; the slot's JSON is written in one `UPDATE` and has room for it.
- **Treat a malformed stored SID as no starter, and restore the session.** Both enforce nothing; refusing it as corrupt keeps one rule for every field of the slot (a bad blocklist id was already corrupt) and lets the logs name the damage.
- **Restore a strict session whose blocklist can't be used as idle, or with no blocklist.** That turns deleting or damaging one row into the end of a strict session (#49).
- **Enforce only the stored lists the snapshot's id could have meant**, or the last list edited: nothing in the file can tell which, and guessing wrong lets the real targets run.
- **Keep the stored list's exceptions in the union.** An exception of one list (`docs.example.org`) would unblock a target of another (`example.org`).
- **Answer clients with the idle state while the store can't be opened.** A client would see "no session" during a strict one, and could start or edit things the store then can't keep.
- **Stop the pipe server and start a new one with the engine.** The name would be free between the two; replacing the handler behind one server avoids it.
- **Retry the store at a fixed interval.** A short one hammers a database held by another process; a long one delays recovery from a brief lock. Doubling up to 30 s does both.
- **Run the store's retries on a thread of their own.** Stops wouldn't wait on SQLite's busy timeout, but the engine would then appear from another thread; the main loop already waits up to that timeout in every tick that saves.

## Consequences

- Restarting the service no longer drops a session's owner or its blocklist: the installed service enforces the restored session for the same SID ([threat model](../threat-model.md)).
- Until T-5.3, a user who can write the database can still change a stored session's SID, lock or active time; nothing in the file can tell an edited value from a real one (ADR-0011). Fail-closed rules only keep damage from turning into "no session".
- A planted or damaged snapshot that can't be read, or a store that can't be opened, leaves the machine unenforced and every client answered `internal` until the file is repaired; that failure is visible, and nothing is overwritten meanwhile.
- A strict session restored without its blocklist may block more than it did before the restart, every usable list at once, until its timer ends.
- A reboot still extends a session by the time the machine was off, until #19 decides otherwise.
- The slot has 1,496 bytes left for later fields.
