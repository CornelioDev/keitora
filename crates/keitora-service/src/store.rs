// SPDX-License-Identifier: MIT OR Apache-2.0

//! The service's database: blocklists, settings, session history, block
//! events and the engine snapshot, in one SQLite file,
//! `<data dir>\keitora.db` ([`DB_FILE_NAME`]).
//!
//! [`Store::open`] creates the file if needed and brings its schema up to
//! date with the migrations of `rusqlite_migration`. Every value is stored
//! as plain UTF-8 text or an integer, with no compression or encryption: its
//! integrity rests on who may write the data folder, which service mode
//! restricts to `SYSTEM` and Administrators (ADR-0011, T-5.3).
//!
//! # Who may have written the files
//!
//! Before the service opens the store, [`StoreFiles`] holds the data folder
//! and the store's files and checks, from those handles, that only `SYSTEM`
//! and Administrators can have written them ([`check_security`]); in
//! service mode, files that fail aren't opened at all (`crate::runtime`,
//! ADR-0032).
//!
//! # Stored data is untrusted
//!
//! Console mode's files are its user's own, and before T-5.3 any standard
//! user could plant the file before the service created it, or inject pages
//! into it through a planted journal, so the store checks everything it
//! reads as it checks what it is given:
//!
//! - A blocklist passes [`Blocklist::validate`] before it is stored and
//!   again whenever it is read; one that fails on reading is
//!   [`StoreError::InvalidStoredBlocklist`], never skipped or returned.
//! - Settings, presets, locks and the engine snapshot go through the same
//!   checked deserializers as everywhere else; a value that fails is
//!   [`StoreError::Corrupt`], never replaced by a default.
//! - The engine snapshot's length is checked, in SQL, before it is read or
//!   parsed ([`MAX_SNAPSHOT_BYTES`]); no other value longer than 8 MiB is
//!   read at all.
//! - When the store opens, the file must be exactly what it writes: schema,
//!   root pages and format ([`StoreError::UnexpectedSchema`]), with no
//!   damage `PRAGMA quick_check` can find ([`StoreError::Corrupt`]). SQL
//!   stored in the file never runs: triggers and views are off, and so is
//!   WAL, which SQLite would otherwise take from a `keitora.db-wal` file
//!   planted next to the database; a build whose SQLite has WAL refuses to
//!   open ([`StoreError::SqliteWithWal`]).
//! - A file that isn't a database, is damaged, or comes from a newer schema
//!   is refused with an error and **never deleted, reset or downgraded**:
//!   that would also erase a strict session.
//!
//! # A full disk can't erase a strict session (#48, ADR-0013)
//!
//! - Opening an up-to-date database never writes the database file, so a
//!   store whose file can't be written still opens and reads, and the
//!   service can restore a session; every write then fails with
//!   [`StoreError::Database`]. Opening does write the rollback journal, see
//!   below.
//! - [`Store::save_snapshot`] returns `Ok` only once the snapshot is on
//!   disk (`PRAGMA synchronous = FULL`), and is atomic: on error, the
//!   snapshot stored before is still the one stored.
//! - Once a snapshot has been saved, saving another needs no new disk
//!   space: the snapshot is padded to a fixed length and overwrites the same
//!   page, and the rollback journal is kept between writes
//!   (`journal_mode = PERSIST`) at the size those writes need. A crash
//!   during a write leaves a journal that the next open plays back and, as
//!   SQLite does that before it can keep the journal, deletes; opening then
//!   grows it back to that size, which may fail on a full disk.
//!
//! # Bounded growth (finding L4 of the T-2.2 review)
//!
//! Every block and every ended session is recorded, and the store bounds
//! the total instead of the rate: recording one beyond
//! [`MAX_BLOCK_EVENTS`] or [`MAX_HISTORY_ENTRIES`] drops the oldest in the
//! same transaction, and a block event's target is cut to
//! [`MAX_BLOCK_EVENT_TARGET_LEN`] bytes. Opening the store never trims, as
//! it never writes the database file.
//!
//! # No user data in logs
//!
//! The store never logs a blocklist, a setting or a block event, and neither
//! [`Store`]'s `Debug` nor [`StoreError`] contains one.
//!
//! [`Blocklist::validate`]: keitora_core::model::Blocklist::validate

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use keitora_core::engine::{EngineState, LockKind, PomodoroPreset};
use keitora_core::model::{Blocklist, MAX_ID_LEN};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

mod connection;
mod error;
mod file_trust;
mod schema;
mod wall_time;

pub use error::StoreError;
pub(crate) use file_trust::{ADMINISTRATORS, HoldError, is_admin_account};
pub use file_trust::{Distrust, StoreFiles, check_security};

/// The database's file name inside the data folder
/// ([`crate::data_dir`]).
pub const DB_FILE_NAME: &str = "keitora.db";

/// The longest engine snapshot the store saves or loads, in bytes of its
/// JSON.
///
/// The longest snapshot the service writes, bound to its blocklist's id,
/// its starter, its start time and its system tools
/// ([`Store::save_bound_snapshot`]), is 578 bytes, so this leaves room for fields later versions may add (ADR-0011,
/// ADR-0019). Every snapshot
/// is padded with spaces to exactly this length, which keeps each save in
/// the same place on disk (#48), and fits in one 4 KiB SQLite page, so a
/// save rewrites a single page of the table. A stored value longer than
/// this is refused without being parsed.
pub const MAX_SNAPSHOT_BYTES: usize = 2048;

/// The most blocklists the store keeps. A new one beyond this is refused
/// ([`StoreError::TooManyBlocklists`]); replacing a stored one is always
/// allowed. It bounds what a client can make the service store and list,
/// far beyond what a person curates by hand.
pub const MAX_BLOCKLISTS: usize = 1000;

/// The longest `target` a block event is stored with, in bytes: 512, the
/// longest valid site pattern (`MAX_PATTERN_LEN`), and twice the longest
/// app name (`MAX_NAME_LEN`), so every target a valid blocklist holds is
/// stored whole. A longer one is cut to at most this many bytes, on a
/// character boundary ([`Store::record_block_event`]).
pub const MAX_BLOCK_EVENT_TARGET_LEN: usize = 512;

/// The most block events the store keeps: 100,000. Recording one more drops
/// the oldest, in the order [`Store::block_events_page`] lists them, so a
/// blocked app relaunched in a loop can't grow the database without bound
/// (finding L4 of the T-2.2 review). At a hundred blocks a day that is
/// almost three years of statistics, and the table stays a few MiB, so
/// `quick_check` at open stays fast. ADR-0018 records the choice.
pub const MAX_BLOCK_EVENTS: usize = 100_000;

/// The most history entries (ended sessions) the store keeps: 10,000.
/// Recording one more drops the oldest, in the order
/// [`Store::history_page`] lists them, so a client that starts and stops
/// unlocked sessions in a loop can't grow the database without bound. At
/// ten sessions a day that is almost three years of history. ADR-0018
/// records the choice.
pub const MAX_HISTORY_ENTRIES: usize = 10_000;

/// What the service remembers between runs, apart from blocklists.
///
/// It may gain fields, so outside this crate it is built from
/// [`Settings::default`] and then changed field by field.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Settings {
    /// The preset a new session starts with unless the user picks another.
    pub default_preset: PomodoroPreset,
    /// Whether the next strict sessions also end Task Manager and the
    /// service management tools (T-5.6). Off by default, and off when read
    /// from settings stored before it existed. A strict session reads it
    /// when it starts and keeps that value in its snapshot
    /// ([`BoundSnapshot::block_system_tools`]), so a change applies to later
    /// sessions only.
    #[serde(default)]
    pub block_system_tools: bool,
}

/// A session that ended, as kept in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// When it started, by the wall clock. Kept to the millisecond, rounded
    /// down.
    pub started_at: SystemTime,
    /// The id of the blocklist it used.
    pub blocklist_id: String,
    /// Its durations and cycles.
    pub preset: PomodoroPreset,
    /// How it was locked.
    pub lock: LockKind,
    /// How it ended.
    pub outcome: SessionOutcome,
    /// The focus time actually spent, outside pauses and breaks.
    pub focus: Duration,
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOutcome {
    /// It ran until its last phase ended.
    Completed,
    /// The user stopped it early.
    Stopped,
}

impl SessionOutcome {
    /// Its value in the `outcome` column.
    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Stopped => "stopped",
        }
    }

    /// The outcome stored as `text`, if it is one.
    fn parse(text: &str) -> Option<Self> {
        match text {
            "completed" => Some(Self::Completed),
            "stopped" => Some(Self::Stopped),
            _ => None,
        }
    }
}

/// A site or an application that was blocked, as kept in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEvent {
    /// When it was blocked, by the wall clock. Kept to the millisecond,
    /// rounded down.
    pub at: SystemTime,
    /// Whether a site or an application was blocked.
    pub kind: TargetKind,
    /// The rule that matched: a site pattern or an application's name,
    /// never the visited URL.
    pub target: String,
}

/// Whether a [`BlockEvent`] is about a site or an application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// A website, blocked by the browser extension.
    Site,
    /// An application, blocked by the service.
    App,
}

impl TargetKind {
    /// Its value in the `kind` column.
    fn as_str(self) -> &'static str {
        match self {
            Self::Site => "site",
            Self::App => "app",
        }
    }

    /// The kind stored as `text`, if it is one.
    fn parse(text: &str) -> Option<Self> {
        match text {
            "site" => Some(Self::Site),
            "app" => Some(Self::App),
            _ => None,
        }
    }
}

/// The engine snapshot together with what the service needs to restore its
/// session: the id of the blocklist it enforces (#49), who started it and
/// when (T-2.7), as [`Store::save_bound_snapshot`] writes them.
///
/// Every field but `state` is `None` (or `false`) when the snapshot has no
/// session, and may be `None` for a session too: a snapshot saved by
/// [`Store::save_snapshot`], or by a build before T-2.5 (no id), T-2.7 (no
/// starter, no start time) or T-5.6 (no system tools), has none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundSnapshot {
    /// The engine's snapshot.
    pub state: EngineState,
    /// The id of the blocklist the session enforces.
    pub blocklist_id: Option<String>,
    /// Who started the session: the SID of their token, in text form
    /// (`S-1-5-21-…`), and the Terminal Services session they ran in. The
    /// SID's format is checked when it is saved and read.
    pub owner: Option<StoredOwner>,
    /// When the session started, by the wall clock, for its history entry.
    /// Kept to the millisecond, rounded down.
    pub started_at: Option<SystemTime>,
    /// Whether the session also ends Task Manager and the service
    /// management tools: [`Settings::block_system_tools`] as it was when the
    /// session started (T-5.6). Stored only when true, so a snapshot with
    /// it off is what it was before T-5.6; read as false when absent.
    pub block_system_tools: bool,
}

/// Who started a session, as a [`BoundSnapshot`] keeps them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOwner {
    /// The SID of the user, in text form, such as `S-1-5-21-…-1001`.
    pub sid: String,
    /// The Terminal Services session they started it from, for
    /// information: enforcement doesn't use it (ADR-0018).
    pub session_id: u32,
}

/// What `ListBlocklists` shows of a blocklist, read without decoding its
/// targets ([`Store::blocklist_summaries_page`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlocklistSummary {
    /// The blocklist's id.
    pub id: String,
    /// The name shown to the user.
    pub name: String,
    /// The color shown next to the name, `#rrggbb`.
    pub color: String,
}

/// One page of a list read from the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    /// The items of the page, at most as many as asked for.
    pub items: Vec<T>,
    /// Whether at least one item follows the page.
    pub more: bool,
}

/// The open database. Writing methods take `&mut self` and reading ones
/// `&self`; it can be moved to another thread, but not shared between
/// threads.
///
/// See the [module documentation](self) for what is stored and how it is
/// checked.
pub struct Store {
    /// The connection to `keitora.db`.
    connection: Connection,
    /// The database file's path, for `Debug`.
    path: PathBuf,
    /// How many block events the table holds, once counted: counted on the
    /// first record after opening or after a failed one, then kept up to
    /// date, so recording never counts the whole table again (ADR-0018).
    block_event_rows: Option<usize>,
    /// How many history entries the table holds, once counted, like
    /// `block_event_rows`.
    history_rows: Option<usize>,
}

impl fmt::Debug for Store {
    /// Shows the file's path only, never stored data.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// Opens `<data_dir>\keitora.db`, creating the folder (with any missing
    /// parents) and the file if they don't exist, and applies the
    /// migrations the file lacks.
    ///
    /// An up-to-date database file is only read, so this works even when
    /// the file can't be written, as on a full disk. The rollback journal is
    /// written, to keep room for the next checkpoint
    /// (`connection::reserve_journal`); if that fails, opening still
    /// succeeds.
    ///
    /// # Errors
    ///
    /// - [`StoreError::SqliteWithWal`] if this build's SQLite has
    ///   write-ahead logging; nothing on disk is touched.
    /// - [`StoreError::CreateFolder`] if the folder can't be created.
    /// - [`StoreError::SchemaTooNew`] if the file's schema is newer than this
    ///   build's, [`StoreError::Corrupt`] if its schema version is negative
    ///   or `quick_check` finds damage, and [`StoreError::UnexpectedSchema`]
    ///   if its schema, format or root pages aren't what the store writes.
    ///   The file is left as it was.
    /// - [`StoreError::Database`] if the file isn't a database, is damaged,
    ///   or can't be migrated, for instance because it can't be written.
    ///   The file is never deleted or reset.
    /// - [`StoreError::Migration`] if a migration fails for another reason.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        connection::check_sqlite_build()?;
        let data_dir = data_dir.as_ref();
        fs::create_dir_all(data_dir).map_err(|source| StoreError::CreateFolder { source })?;
        // Absolute, so that SQLite never reads the name as a URI.
        let path = std::path::absolute(data_dir.join(DB_FILE_NAME))
            .map_err(|source| StoreError::CreateFolder { source })?;
        let mut connection = connection::open(&path)?;

        // The first read. It plays back the journal of a transaction a
        // crash interrupted, if any; nothing else before the checks below
        // can write.
        let found: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if found > schema::SCHEMA_VERSION {
            return Err(StoreError::SchemaTooNew {
                found,
                supported: schema::SCHEMA_VERSION,
            });
        }
        if found < 0 {
            return Err(StoreError::Corrupt {
                what: "schema version",
            });
        }

        schema::verify(&connection, found)?;

        connection::set_durability(&connection)?;
        if found < schema::SCHEMA_VERSION {
            schema::migrations().to_latest(&mut connection)?;
            tracing::info!(
                from = found,
                to = schema::SCHEMA_VERSION,
                "migrated the database schema"
            );
        }
        connection::reserve_journal(&mut connection);
        Ok(Self {
            connection,
            path,
            block_event_rows: None,
            history_rows: None,
        })
    }

    // -----------------------------------------------------------------------
    // Blocklists
    // -----------------------------------------------------------------------

    /// Stores `blocklist`, keyed by its `id`: a new id is added after every
    /// stored blocklist, and an existing one is replaced, keeping its place.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidBlocklist`] if `blocklist` fails
    /// [`Blocklist::validate`]; nothing is stored, and a blocklist stored
    /// with that id stays. [`StoreError::TooManyBlocklists`] if its id is
    /// new and [`MAX_BLOCKLISTS`] are stored already. [`StoreError::Database`]
    /// if it can't be written.
    pub fn put_blocklist(&mut self, blocklist: &Blocklist) -> Result<(), StoreError> {
        blocklist.validate().map_err(StoreError::InvalidBlocklist)?;
        let (stored, exists): (i64, bool) = self.connection.query_row(
            "SELECT count(*), coalesce(sum(id = ?1), 0) > 0 FROM blocklist",
            [&blocklist.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let max = i64::try_from(MAX_BLOCKLISTS).unwrap_or(i64::MAX);
        if !exists && stored >= max {
            return Err(StoreError::TooManyBlocklists {
                max: MAX_BLOCKLISTS,
            });
        }
        let json = encode(blocklist, "blocklist")?;
        let changed = self.connection.execute(
            "INSERT INTO blocklist (id, json) VALUES (?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET json = excluded.json",
            params![blocklist.id, json],
        )?;
        one_row_changed(changed, "blocklist")
    }

    /// Every stored blocklist, in the order they were first stored.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidStoredBlocklist`] or [`StoreError::Corrupt`] if
    /// any stored blocklist is invalid or can't be decoded: the whole list
    /// fails, it is never returned shorter. [`StoreError::Database`] if the
    /// file can't be read.
    pub fn blocklists(&self) -> Result<Vec<Blocklist>, StoreError> {
        let mut query = self
            .connection
            .prepare("SELECT id, json FROM blocklist ORDER BY position")?;
        let mut rows = query.query([])?;
        let mut blocklists = Vec::new();
        while let Some(row) = rows.next()? {
            blocklists.push(decode_blocklist(row)?);
        }
        Ok(blocklists)
    }

    /// Every stored blocklist that can be decoded and passes
    /// [`Blocklist::validate`], in the order they were first stored, and how
    /// many others were skipped. Unlike [`Store::blocklists`], one bad
    /// blocklist doesn't fail the rest: a restored strict session whose own
    /// blocklist can't be used enforces all of these (ADR-0019).
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if the table can't be read.
    pub fn usable_blocklists(&self) -> Result<(Vec<Blocklist>, usize), StoreError> {
        let mut query = self
            .connection
            .prepare("SELECT id, json FROM blocklist ORDER BY position")?;
        let mut rows = query.query([])?;
        let mut blocklists = Vec::new();
        let mut skipped: usize = 0;
        while let Some(row) = rows.next()? {
            match decode_blocklist(row) {
                Ok(blocklist) => blocklists.push(blocklist),
                Err(_) => skipped = skipped.saturating_add(1),
            }
        }
        Ok((blocklists, skipped))
    }

    /// A page of the stored blocklists' summaries, in the order they were
    /// first stored: `limit` of them at most, after skipping `offset`. Any
    /// `offset` works: past the end, the page is empty.
    ///
    /// Only each blocklist's id, name and color are read, by SQLite, so a
    /// page never decodes targets. They are checked as
    /// [`Blocklist::validate`] checks them, and the JSON's `id` must be the
    /// row's.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidStoredBlocklist`] or [`StoreError::Corrupt`] if
    /// a blocklist of the page is invalid or can't be decoded.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn blocklist_summaries_page(
        &self,
        offset: u32,
        limit: u32,
    ) -> Result<Page<BlocklistSummary>, StoreError> {
        // `json_valid` first, so that a damaged value is `Corrupt` rather
        // than an SQL error from `json_extract`.
        let mut query = self.connection.prepare(
            "SELECT id, \
                    CASE WHEN json_valid(json) THEN json_extract(json, '$.id') END, \
                    CASE WHEN json_valid(json) THEN json_extract(json, '$.name') END, \
                    CASE WHEN json_valid(json) THEN json_extract(json, '$.color') END \
             FROM blocklist ORDER BY position LIMIT ?1 OFFSET ?2",
        )?;
        let mut rows = query.query(params![one_more(limit), offset])?;
        let mut summaries = Vec::new();
        while let Some(row) = rows.next()? {
            summaries.push(decode_summary(row)?);
        }
        Ok(page(summaries, limit))
    }

    /// The stored blocklist whose id is exactly `id`, if any.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidStoredBlocklist`] or [`StoreError::Corrupt`] if
    /// it is invalid or can't be decoded. [`StoreError::Database`] if the
    /// file can't be read.
    pub fn blocklist(&self, id: &str) -> Result<Option<Blocklist>, StoreError> {
        let mut query = self
            .connection
            .prepare("SELECT id, json FROM blocklist WHERE id = ?1")?;
        let mut rows = query.query([id])?;
        rows.next()?.map(decode_blocklist).transpose()
    }

    /// Deletes the blocklist whose id is exactly `id`. Returns whether there
    /// was one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if the file can't be written.
    pub fn delete_blocklist(&mut self, id: &str) -> Result<bool, StoreError> {
        let deleted = self
            .connection
            .execute("DELETE FROM blocklist WHERE id = ?1", [id])?;
        Ok(deleted > 0)
    }

    // -----------------------------------------------------------------------
    // Settings
    // -----------------------------------------------------------------------

    /// The stored settings, or [`Settings::default`] if none were ever
    /// stored.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if the stored settings can't be decoded or
    /// are out of range: they are never replaced by the defaults.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let json: Option<String> = self
            .connection
            .query_row("SELECT json FROM settings WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        match json {
            Some(json) => decode(&json, "settings"),
            None => Ok(Settings::default()),
        }
    }

    /// Stores `settings`, replacing the stored ones.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if the file can't be written.
    pub fn put_settings(&mut self, settings: &Settings) -> Result<(), StoreError> {
        let json = encode(settings, "settings")?;
        let changed = self.connection.execute(
            "INSERT INTO settings (id, json) VALUES (1, ?1) \
             ON CONFLICT (id) DO UPDATE SET json = excluded.json",
            [json],
        )?;
        one_row_changed(changed, "settings")
    }

    // -----------------------------------------------------------------------
    // Session history
    // -----------------------------------------------------------------------

    /// Adds `record` to the history, and drops the oldest entries beyond
    /// [`MAX_HISTORY_ENTRIES`], in the same transaction.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRecord`] if its blocklist id isn't a valid id
    /// (as [`Blocklist::validate`] checks one) or its lock fails
    /// [`LockKind::validate`]; nothing is stored. Its preset is always
    /// valid, as [`PomodoroPreset`] can only hold valid values.
    /// [`StoreError::OutOfRange`] if its start time or focus time doesn't
    /// fit in the database's integers, which no time Windows can hold and
    /// no session's focus reaches. [`StoreError::Database`] if the file
    /// can't be written.
    pub fn record_session(&mut self, record: &SessionRecord) -> Result<(), StoreError> {
        if !is_valid_blocklist_id(&record.blocklist_id) {
            return Err(StoreError::InvalidRecord {
                what: "blocklist id",
            });
        }
        record
            .lock
            .validate()
            .map_err(|_| StoreError::InvalidRecord { what: "lock" })?;
        let started_at_ms = wall_time::to_millis(record.started_at)
            .ok_or(StoreError::OutOfRange { what: "wall time" })?;
        let focus_ns = i64::try_from(record.focus.as_nanos())
            .map_err(|_| StoreError::OutOfRange { what: "focus time" })?;
        let preset = encode(&record.preset, "preset")?;
        let lock = encode(&record.lock, "lock")?;
        // Unknown until the transaction commits, so a failure recounts.
        let known = self.history_rows.take();
        let transaction = self.connection.transaction()?;
        let changed = transaction.execute(
            "INSERT INTO session_history \
               (started_at_ms, blocklist_id, preset, lock, outcome, focus_ns) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                started_at_ms,
                record.blocklist_id,
                preset,
                lock,
                record.outcome.as_str(),
                focus_ns,
            ],
        )?;
        one_row_changed(changed, "session record")?;
        let rows = Retained::History.trim(&transaction, known, 1)?;
        transaction.commit()?;
        self.history_rows = Some(rows);
        Ok(())
    }

    /// The sessions that started in `[from, to)`, oldest first; sessions
    /// that started at the same millisecond in the order they were
    /// recorded. Times are compared to the millisecond, each rounded down.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if a record in the range can't be decoded.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn history(
        &self,
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<SessionRecord>, StoreError> {
        let mut query = self.connection.prepare(
            "SELECT started_at_ms, blocklist_id, preset, lock, outcome, focus_ns \
             FROM session_history \
             WHERE started_at_ms >= ?1 AND started_at_ms < ?2 \
             ORDER BY started_at_ms, seq",
        )?;
        let mut rows = query.query(range(from, to))?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            records.push(decode_session(row)?);
        }
        Ok(records)
    }

    /// A page of the sessions that started at `since` or later (all of them
    /// if `None`), newest first: `limit` of them at most, after skipping
    /// the `offset` newest. Sessions that started at the same millisecond
    /// come latest recorded first.
    ///
    /// Any `offset` works: past the end, the page is empty.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if a record of the page can't be decoded.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn history_page(
        &self,
        since: Option<SystemTime>,
        offset: u32,
        limit: u32,
    ) -> Result<Page<SessionRecord>, StoreError> {
        let since = since.map_or(i64::MIN, wall_time::to_millis_saturating);
        let mut query = self.connection.prepare(
            "SELECT started_at_ms, blocklist_id, preset, lock, outcome, focus_ns \
             FROM session_history \
             WHERE started_at_ms >= ?1 \
             ORDER BY started_at_ms DESC, seq DESC \
             LIMIT ?2 OFFSET ?3",
        )?;
        let mut rows = query.query(params![since, one_more(limit), offset])?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            records.push(decode_session(row)?);
        }
        Ok(page(records, limit))
    }

    // -----------------------------------------------------------------------
    // Block events
    // -----------------------------------------------------------------------

    /// Adds `event` to the block events, and drops the oldest events beyond
    /// [`MAX_BLOCK_EVENTS`], in the same transaction. See
    /// [`Store::record_block_events`].
    ///
    /// # Errors
    ///
    /// As [`Store::record_block_events`].
    pub fn record_block_event(&mut self, event: &BlockEvent) -> Result<(), StoreError> {
        self.record_block_events(std::slice::from_ref(event))
    }

    /// Adds `events`, in order, to the block events, and drops the oldest
    /// events beyond [`MAX_BLOCK_EVENTS`], all in one transaction: one
    /// flushed commit for the whole batch. Nothing is stored if one of them
    /// can't be.
    ///
    /// The table is counted once, on the first record after the store
    /// opens or after a record failed; later ones keep that count up to
    /// date, so a full table costs one indexed delete of the oldest rows,
    /// never a count of all of them (ADR-0018).
    ///
    /// A `target` longer than [`MAX_BLOCK_EVENT_TARGET_LEN`] bytes is stored
    /// cut to its longest prefix of at most that many bytes that ends on a
    /// character boundary.
    ///
    /// # Errors
    ///
    /// [`StoreError::OutOfRange`] if its time doesn't fit in the database's
    /// integers, which no time Windows can hold. [`StoreError::Database`]
    /// if the file can't be written.
    pub fn record_block_events(&mut self, events: &[BlockEvent]) -> Result<(), StoreError> {
        if events.is_empty() {
            return Ok(());
        }
        let mut rows = Vec::with_capacity(events.len());
        for event in events {
            let at_ms = wall_time::to_millis(event.at)
                .ok_or(StoreError::OutOfRange { what: "wall time" })?;
            rows.push((at_ms, event.kind.as_str(), capped_target(&event.target)));
        }
        // Unknown until the transaction commits, so a failure recounts.
        let known = self.block_event_rows.take();
        let transaction = self.connection.transaction()?;
        {
            let mut insert = transaction
                .prepare("INSERT INTO block_event (at_ms, kind, target) VALUES (?1, ?2, ?3)")?;
            for (at_ms, kind, target) in &rows {
                let changed = insert.execute(params![at_ms, kind, target])?;
                one_row_changed(changed, "block event")?;
            }
        }
        let count = Retained::BlockEvents.trim(&transaction, known, rows.len())?;
        transaction.commit()?;
        self.block_event_rows = Some(count);
        Ok(())
    }

    /// The block events that happened in `[from, to)`, oldest first; events
    /// at the same millisecond in the order they were recorded. Times are
    /// compared to the millisecond, each rounded down.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if an event in the range can't be decoded.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn block_events(
        &self,
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<BlockEvent>, StoreError> {
        let mut query = self.connection.prepare(
            "SELECT at_ms, kind, target FROM block_event \
             WHERE at_ms >= ?1 AND at_ms < ?2 \
             ORDER BY at_ms, seq",
        )?;
        let mut rows = query.query(range(from, to))?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push(decode_block_event(row)?);
        }
        Ok(events)
    }

    /// A page of every block event, newest first: `limit` of them at most,
    /// after skipping the `offset` newest. Events at the same millisecond
    /// come latest recorded first.
    ///
    /// Any `offset` works: past the end, the page is empty.
    ///
    /// # Errors
    ///
    /// [`StoreError::Corrupt`] if an event of the page can't be decoded.
    /// [`StoreError::Database`] if the file can't be read.
    pub fn block_events_page(
        &self,
        offset: u32,
        limit: u32,
    ) -> Result<Page<BlockEvent>, StoreError> {
        let mut query = self.connection.prepare(
            "SELECT at_ms, kind, target FROM block_event \
             ORDER BY at_ms DESC, seq DESC \
             LIMIT ?1 OFFSET ?2",
        )?;
        let mut rows = query.query(params![one_more(limit), offset])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push(decode_block_event(row)?);
        }
        Ok(page(events, limit))
    }

    // -----------------------------------------------------------------------
    // The engine snapshot
    // -----------------------------------------------------------------------

    /// Stores `state` as the engine snapshot, replacing the stored one.
    ///
    /// `Ok` means it is on disk, flushed. The write is atomic: on error, the
    /// snapshot stored before is still the one stored, whole. Once any
    /// snapshot has been saved, saving another overwrites it in place and
    /// needs no new disk space (#48, ADR-0013); only the first may.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if it can't be written, for instance on a
    /// full disk or a read-only file. [`StoreError::SnapshotTooLarge`] if
    /// its JSON is longer than [`MAX_SNAPSHOT_BYTES`], which no snapshot the
    /// engine writes is.
    pub fn save_snapshot(&mut self, state: &EngineState) -> Result<(), StoreError> {
        self.save_snapshot_json(encode(state, "engine snapshot")?)
    }

    /// Stores `snapshot` as the engine snapshot, replacing the stored one:
    /// the engine state with the id of the blocklist its session enforces
    /// (#49), who started it and when (T-2.7).
    ///
    /// Those are written inside the snapshot's own value, as the fields
    /// `blocklist_id`, `owner_sid`, `owner_session_id`, `started_at_ms` and
    /// `block_system_tools` (only when true) next to `session`, so all are saved by the same write and can never
    /// disagree; only the blocklist's id is stored, never the blocklist.
    /// [`Store::load_snapshot`] still reads the [`EngineState`], which skips
    /// them. Otherwise it is [`Store::save_snapshot`]: `Ok` means it is on
    /// disk, and the write is atomic and needs no new disk space once any
    /// snapshot was saved.
    ///
    /// # Errors
    ///
    /// [`StoreError::InvalidRecord`] if the blocklist id or the owner's SID
    /// isn't valid, if the start time doesn't fit, or if any of them, or
    /// `block_system_tools` on, is given for a snapshot with no session;
    /// nothing is stored. Otherwise
    /// those of [`Store::save_snapshot`].
    pub fn save_bound_snapshot(&mut self, snapshot: &BoundSnapshot) -> Result<(), StoreError> {
        let invalid = |what| Err(StoreError::InvalidRecord { what });
        let idle = snapshot.state.is_idle();
        if let Some(id) = &snapshot.blocklist_id
            && (idle || !is_valid_blocklist_id(id))
        {
            return invalid("blocklist id");
        }
        if let Some(owner) = &snapshot.owner
            && (idle || !is_valid_sid(&owner.sid))
        {
            return invalid("owner");
        }
        let started_at_ms = match snapshot.started_at {
            Some(_) if idle => return invalid("start time"),
            Some(time) => match wall_time::to_millis(time) {
                Some(millis) => Some(millis),
                None => return invalid("start time"),
            },
            None => None,
        };
        if snapshot.block_system_tools && idle {
            return invalid("system tools");
        }
        let slot = SnapshotSlot {
            state: &snapshot.state,
            blocklist_id: snapshot.blocklist_id.as_deref(),
            owner_sid: snapshot.owner.as_ref().map(|owner| owner.sid.as_str()),
            owner_session_id: snapshot.owner.as_ref().map(|owner| owner.session_id),
            started_at_ms,
            block_system_tools: snapshot.block_system_tools,
        };
        self.save_snapshot_json(encode(&slot, "engine snapshot")?)
    }

    /// Pads `json` to [`MAX_SNAPSHOT_BYTES`] and stores it in the
    /// snapshot's slot.
    fn save_snapshot_json(&mut self, mut json: String) -> Result<(), StoreError> {
        let padding =
            MAX_SNAPSHOT_BYTES
                .checked_sub(json.len())
                .ok_or(StoreError::SnapshotTooLarge {
                    len: u64::try_from(json.len()).unwrap_or(u64::MAX),
                    max: MAX_SNAPSHOT_BYTES,
                })?;
        // Trailing spaces are valid JSON whitespace, so the padded text
        // still parses as `state`.
        json.extend(std::iter::repeat_n(' ', padding));

        // Each statement is its own atomic transaction. The `UPDATE`
        // overwrites a row of the same length in place; only the very first
        // save inserts it.
        let updated = self
            .connection
            .execute("UPDATE engine_snapshot SET json = ?1 WHERE id = 1", [&json])?;
        let changed = if updated == 0 {
            self.connection.execute(
                "INSERT INTO engine_snapshot (id, json) VALUES (1, ?1)",
                [&json],
            )?
        } else {
            updated
        };
        one_row_changed(changed, "engine snapshot")
    }

    /// The stored engine snapshot, or `None` if none was ever saved.
    /// Restoring the engine from it, and checking it, is
    /// `Engine::restore`'s.
    ///
    /// # Errors
    ///
    /// [`StoreError::SnapshotTooLarge`] if the stored value is longer than
    /// [`MAX_SNAPSHOT_BYTES`]; its length is checked in SQL, before the
    /// value is read or parsed. [`StoreError::Corrupt`] if it isn't valid
    /// [`EngineState`] JSON. [`StoreError::Database`] if the file can't be
    /// read.
    pub fn load_snapshot(&self) -> Result<Option<EngineState>, StoreError> {
        self.load_snapshot_json()?
            .map(|json| decode(&json, "engine snapshot"))
            .transpose()
    }

    /// Runs `read` inside one read transaction, so that everything it reads
    /// comes from the same state of the database: no other connection's
    /// write lands between two of its reads. `read` must only read.
    ///
    /// # Errors
    ///
    /// [`StoreError::Database`] if the transaction can't begin or end; what
    /// `read` returns is then dropped.
    pub fn read_consistently<T>(&mut self, read: impl FnOnce(&Self) -> T) -> Result<T, StoreError> {
        // `BEGIN` takes no lock yet; the first read takes SQLite's shared
        // lock, which `COMMIT` releases. Nothing is written either way.
        self.connection.execute_batch("BEGIN DEFERRED")?;
        let found = read(self);
        if let Err(error) = self.connection.execute_batch("COMMIT") {
            let _ = self.connection.execute_batch("ROLLBACK");
            return Err(error.into());
        }
        Ok(found)
    }

    /// The stored engine snapshot with the id of the blocklist its session
    /// enforces, who started it and when, as [`Store::save_bound_snapshot`]
    /// wrote them, or `None` if no snapshot was ever saved. A snapshot saved
    /// by [`Store::save_snapshot`] has none of them. Restoring and checking
    /// the engine is `Engine::restore`'s, and what a session without them
    /// means is the service engine's (ADR-0019).
    ///
    /// # Errors
    ///
    /// Those of [`Store::load_snapshot`], and [`StoreError::Corrupt`] if the
    /// id isn't a valid blocklist id, the owner's SID isn't a SID, the owner
    /// is half stored, the start time is out of range, `block_system_tools`
    /// isn't a boolean, or any of them (`block_system_tools` on) comes with
    /// no session.
    pub fn load_bound_snapshot(&self) -> Result<Option<BoundSnapshot>, StoreError> {
        let Some(json) = self.load_snapshot_json()? else {
            return Ok(None);
        };
        let corrupt = || StoreError::Corrupt {
            what: "engine snapshot",
        };
        let state: EngineState = decode(&json, "engine snapshot")?;
        // Read apart from the state, which skips the fields. A plain struct
        // skips every other field without keeping it.
        let binding: SlotBinding = decode(&json, "engine snapshot")?;
        let has_any = binding.blocklist_id.is_some()
            || binding.owner_sid.is_some()
            || binding.owner_session_id.is_some()
            || binding.started_at_ms.is_some()
            || binding.block_system_tools;
        if state.is_idle() && has_any {
            return Err(corrupt());
        }
        if let Some(id) = &binding.blocklist_id
            && !is_valid_blocklist_id(id)
        {
            return Err(corrupt());
        }
        let owner = match (binding.owner_sid, binding.owner_session_id) {
            (Some(sid), Some(session_id)) if is_valid_sid(&sid) => {
                Some(StoredOwner { sid, session_id })
            }
            (None, None) => None,
            _ => return Err(corrupt()),
        };
        let started_at = match binding.started_at_ms {
            Some(millis) => Some(wall_time::from_millis(millis).ok_or_else(corrupt)?),
            None => None,
        };
        Ok(Some(BoundSnapshot {
            state,
            blocklist_id: binding.blocklist_id,
            owner,
            started_at,
            block_system_tools: binding.block_system_tools,
        }))
    }

    /// The stored snapshot's JSON, padding included, or `None` if none was
    /// ever saved. Its length is checked in SQL before it is read.
    fn load_snapshot_json(&self) -> Result<Option<String>, StoreError> {
        let max = i64::try_from(MAX_SNAPSHOT_BYTES).unwrap_or(i64::MAX);
        // `octet_length` reads the value's length from the record's header,
        // without loading the value; the value itself is only returned
        // when it is short enough.
        let stored: Option<(i64, Option<String>)> = self
            .connection
            .query_row(
                "SELECT octet_length(json), \
                        CASE WHEN octet_length(json) <= ?1 THEN json END \
                 FROM engine_snapshot WHERE id = 1",
                [max],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((len, json)) = stored else {
            return Ok(None);
        };
        let Some(json) = json else {
            return Err(StoreError::SnapshotTooLarge {
                len: u64::try_from(len).unwrap_or(0),
                max: MAX_SNAPSHOT_BYTES,
            });
        };
        Ok(Some(json))
    }
}

/// What the snapshot's slot holds when it is bound to its session: the
/// fields of the [`EngineState`], then each of the others that there is.
/// It is only written; serde buffers nothing to flatten when writing.
#[derive(Serialize)]
struct SnapshotSlot<'a> {
    /// The engine's snapshot, whose fields are written at the top level.
    #[serde(flatten)]
    state: &'a EngineState,
    /// The id of the blocklist the session enforces.
    #[serde(skip_serializing_if = "Option::is_none")]
    blocklist_id: Option<&'a str>,
    /// The SID of who started the session, in text form.
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_sid: Option<&'a str>,
    /// The Terminal Services session they started it from.
    #[serde(skip_serializing_if = "Option::is_none")]
    owner_session_id: Option<u32>,
    /// When the session started, in milliseconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    started_at_ms: Option<i64>,
    /// Whether the session ends the system tools; written only when true.
    #[serde(skip_serializing_if = "is_false")]
    block_system_tools: bool,
}

/// Whether `value` is false, so that serde leaves an off flag out.
/// Serde's `skip_serializing_if` passes the field by reference.
fn is_false(value: &bool) -> bool {
    !*value
}

/// The binding read back from the snapshot's slot; every other field is
/// skipped. Each field is `None` if it wasn't saved.
#[derive(Deserialize)]
struct SlotBinding {
    /// The id of the blocklist the session enforces.
    #[serde(default)]
    blocklist_id: Option<String>,
    /// The SID of who started the session.
    #[serde(default)]
    owner_sid: Option<String>,
    /// The Terminal Services session they started it from.
    #[serde(default)]
    owner_session_id: Option<u32>,
    /// When the session started, in milliseconds since the Unix epoch.
    #[serde(default)]
    started_at_ms: Option<i64>,
    /// Whether the session ends the system tools: false when absent, and
    /// anything but a JSON boolean (`null` included) is corrupt.
    #[serde(default)]
    block_system_tools: bool,
}

/// `target` cut to at most [`MAX_BLOCK_EVENT_TARGET_LEN`] bytes, on a
/// character boundary.
fn capped_target(target: &str) -> &str {
    let end = target.floor_char_boundary(MAX_BLOCK_EVENT_TARGET_LEN);
    target.get(..end).unwrap_or_default()
}

/// A table whose oldest rows the store drops beyond a maximum.
#[derive(Debug, Clone, Copy)]
enum Retained {
    /// `block_event`, up to [`MAX_BLOCK_EVENTS`].
    BlockEvents,
    /// `session_history`, up to [`MAX_HISTORY_ENTRIES`].
    History,
}

impl Retained {
    /// The most rows kept.
    fn max(self) -> usize {
        match self {
            Self::BlockEvents => MAX_BLOCK_EVENTS,
            Self::History => MAX_HISTORY_ENTRIES,
        }
    }

    /// Counts the rows. It reads only the time index, but all of it.
    fn count_sql(self) -> &'static str {
        match self {
            Self::BlockEvents => "SELECT count(*) FROM block_event",
            Self::History => "SELECT count(*) FROM session_history",
        }
    }

    /// Drops the `?1` oldest rows, in the order the pages list them from
    /// the end, through the time index.
    fn drop_oldest_sql(self) -> &'static str {
        match self {
            Self::BlockEvents => {
                "DELETE FROM block_event WHERE seq IN ( \
                     SELECT seq FROM block_event ORDER BY at_ms, seq LIMIT ?1)"
            }
            Self::History => {
                "DELETE FROM session_history WHERE seq IN ( \
                     SELECT seq FROM session_history ORDER BY started_at_ms, seq LIMIT ?1)"
            }
        }
    }

    /// Drops the oldest rows beyond [`Retained::max`], after `added` rows
    /// were inserted in `transaction` into a table that held `known` rows
    /// before, or an unknown number, which it then counts. Returns how many
    /// rows the table holds now.
    fn trim(
        self,
        transaction: &Connection,
        known: Option<usize>,
        added: usize,
    ) -> Result<usize, StoreError> {
        let count = match known.and_then(|known| known.checked_add(added)) {
            Some(count) => count,
            None => {
                let counted: i64 = transaction.query_row(self.count_sql(), [], |row| row.get(0))?;
                usize::try_from(counted).unwrap_or(usize::MAX)
            }
        };
        let excess = count.saturating_sub(self.max());
        if excess == 0 {
            return Ok(count);
        }
        let dropped = transaction.execute(self.drop_oldest_sql(), [sql_count(excess)])?;
        Ok(count.saturating_sub(dropped))
    }
}

/// A row count for SQL. The store's caps are far below `i64::MAX`.
fn sql_count(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// How many rows to read for a page of `limit` items: one more, to know
/// whether another follows.
fn one_more(limit: u32) -> i64 {
    i64::from(limit).saturating_add(1)
}

/// The page of at most `limit` items among `items`, which holds one more
/// when another follows.
fn page<T>(mut items: Vec<T>, limit: u32) -> Page<T> {
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = items.len() > limit;
    items.truncate(limit);
    Page { items, more }
}

/// Checks that a write changed exactly one row. With the store's own
/// schema it always does; anything else means the write may not have been
/// stored.
///
/// # Errors
///
/// [`StoreError::WriteNotApplied`] naming `what` otherwise.
fn one_row_changed(changed: usize, what: &'static str) -> Result<(), StoreError> {
    if changed == 1 {
        Ok(())
    } else {
        Err(StoreError::WriteNotApplied { what })
    }
}

/// Whether `id` is a valid blocklist id, by the rule of
/// [`Blocklist::validate`]: 1 to [`MAX_ID_LEN`] bytes, ASCII letters,
/// digits and `-` only.
fn is_valid_blocklist_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The most sub-authorities a SID has (`SID_MAX_SUB_AUTHORITIES`).
const MAX_SID_SUB_AUTHORITIES: usize = 15;

/// Whether `sid` is a SID in the canonical text form
/// `ConvertSidToStringSidW` writes: `S-1-`, the identifier authority in
/// decimal when it fits in 32 bits, otherwise `0x` and 12 uppercase
/// hexadecimal digits, then 1 to [`MAX_SID_SUB_AUTHORITIES`]
/// sub-authorities, each a decimal `u32`; no number has a leading zero. So
/// one SID has one text, and the longest is 183 bytes.
fn is_valid_sid(sid: &str) -> bool {
    let Some(rest) = sid.strip_prefix("S-1-") else {
        return false;
    };
    let mut parts = rest.split('-');
    let authority = parts.next().unwrap_or_default();
    let authority_fits = match authority.strip_prefix("0x") {
        Some(hex) => {
            hex.len() == 12
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
                && u64::from_str_radix(hex, 16).is_ok_and(|n| n > u64::from(u32::MAX))
        }
        None => canonical_u32(authority),
    };
    let mut sub_authorities: usize = 0;
    for part in parts {
        if !canonical_u32(part) {
            return false;
        }
        sub_authorities = sub_authorities.saturating_add(1);
    }
    authority_fits && (1..=MAX_SID_SUB_AUTHORITIES).contains(&sub_authorities)
}

/// Whether `text` is a `u32` in decimal as Windows writes one: digits only,
/// no leading zero but in `0` itself.
fn canonical_u32(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'))
        && text.parse::<u32>().is_ok()
}

/// The bounds of `[from, to)` in stored milliseconds.
fn range(from: SystemTime, to: SystemTime) -> [i64; 2] {
    [
        wall_time::to_millis_saturating(from),
        wall_time::to_millis_saturating(to),
    ]
}

/// `value` as JSON.
///
/// # Errors
///
/// [`StoreError::Encode`] if serde fails, which never happens for the types
/// the store keeps.
fn encode<T: Serialize + ?Sized>(value: &T, what: &'static str) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|_| StoreError::Encode { what })
}

/// The `T` whose JSON is `json`.
///
/// # Errors
///
/// [`StoreError::Corrupt`] naming `what`; serde's message is dropped, as it
/// may quote the stored value.
fn decode<T: DeserializeOwned>(json: &str, what: &'static str) -> Result<T, StoreError> {
    serde_json::from_str(json).map_err(|_| StoreError::Corrupt { what })
}

/// The blocklist in a row of `SELECT id, json FROM blocklist`, checked.
///
/// # Errors
///
/// [`StoreError::Corrupt`] if the JSON can't be decoded or its id isn't the
/// row's; [`StoreError::InvalidStoredBlocklist`] if it fails
/// [`Blocklist::validate`].
fn decode_blocklist(row: &Row<'_>) -> Result<Blocklist, StoreError> {
    let id: String = row.get(0)?;
    let json: String = row.get(1)?;
    let blocklist: Blocklist = decode(&json, "blocklist")?;
    blocklist
        .validate()
        .map_err(|source| StoreError::InvalidStoredBlocklist { source })?;
    if blocklist.id != id {
        return Err(StoreError::Corrupt { what: "blocklist" });
    }
    Ok(blocklist)
}

/// The summary in a row of [`Store::blocklist_summaries_page`]'s query,
/// checked.
///
/// # Errors
///
/// [`StoreError::Corrupt`] if a field isn't text or the JSON's id isn't
/// the row's; [`StoreError::InvalidStoredBlocklist`] if the id, name or
/// color fails [`Blocklist::validate`].
fn decode_summary(row: &Row<'_>) -> Result<BlocklistSummary, StoreError> {
    let corrupt = || StoreError::Corrupt { what: "blocklist" };
    let text = |index: usize| -> Result<String, StoreError> {
        match row.get::<_, rusqlite::types::Value>(index)? {
            rusqlite::types::Value::Text(text) => Ok(text),
            _ => Err(corrupt()),
        }
    };
    let id = text(0)?;
    if text(1)? != id {
        return Err(corrupt());
    }
    // The same checks as a whole blocklist's, on the fields shown.
    let shown = Blocklist {
        id,
        name: text(2)?,
        color: text(3)?,
        targets: Vec::new(),
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    shown
        .validate()
        .map_err(|source| StoreError::InvalidStoredBlocklist { source })?;
    Ok(BlocklistSummary {
        id: shown.id,
        name: shown.name,
        color: shown.color,
    })
}

/// The record in a row of `SELECT started_at_ms, blocklist_id, preset,
/// lock, outcome, focus_ns FROM session_history`, checked.
///
/// # Errors
///
/// [`StoreError::Corrupt`] if a value can't be decoded or is out of range.
fn decode_session(row: &Row<'_>) -> Result<SessionRecord, StoreError> {
    const WHAT: &str = "session record";
    let corrupt = || StoreError::Corrupt { what: WHAT };
    let started_at = wall_time::from_millis(row.get(0)?).ok_or_else(corrupt)?;
    let blocklist_id: String = row.get(1)?;
    if !is_valid_blocklist_id(&blocklist_id) {
        return Err(corrupt());
    }
    let preset: PomodoroPreset = decode(&row.get::<_, String>(2)?, WHAT)?;
    let lock: LockKind = decode(&row.get::<_, String>(3)?, WHAT)?;
    lock.validate().map_err(|_| corrupt())?;
    let outcome = SessionOutcome::parse(&row.get::<_, String>(4)?).ok_or_else(corrupt)?;
    let focus_ns = u64::try_from(row.get::<_, i64>(5)?).map_err(|_| corrupt())?;
    Ok(SessionRecord {
        started_at,
        blocklist_id,
        preset,
        lock,
        outcome,
        focus: Duration::from_nanos(focus_ns),
    })
}

/// The event in a row of `SELECT at_ms, kind, target FROM block_event`.
///
/// # Errors
///
/// [`StoreError::Corrupt`] if a value can't be decoded or is out of range.
fn decode_block_event(row: &Row<'_>) -> Result<BlockEvent, StoreError> {
    let corrupt = || StoreError::Corrupt {
        what: "block event",
    };
    Ok(BlockEvent {
        at: wall_time::from_millis(row.get(0)?).ok_or_else(corrupt)?,
        kind: TargetKind::parse(&row.get::<_, String>(1)?).ok_or_else(corrupt)?,
        target: row.get(2)?,
    })
}

#[cfg(test)]
mod tests {
    use keitora_core::engine::Engine;
    use keitora_core::model::{
        AppIdentifiers, MAX_APP_ID_LEN, MAX_EXCEPTIONS, MAX_NAME_LEN, MAX_PATTERN_LEN, MAX_TARGETS,
        SitePattern, Target,
    };
    use rusqlite::config::DbConfig;
    use rusqlite::limits::Limit;
    use rusqlite::types::Value;

    use super::*;
    use crate::clock::SystemClock;

    /// A fresh folder named after a test, under the system's temporary
    /// folder, deleted when dropped.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(test_name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-store-unit-tests")
                .join(format!("{test_name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }

        /// A folder `name` inside the sandbox, as a data folder.
        fn dir(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn db(&self, name: &str) -> PathBuf {
            self.dir(name).join(DB_FILE_NAME)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            // Never panic in `drop`; a leftover folder is cleared next run.
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A store in the data folder `data` of a fresh sandbox. Bind both, the
    /// sandbox first, so that the store closes before the folder goes.
    fn store(test_name: &str) -> (Sandbox, Store) {
        let sandbox = Sandbox::new(test_name);
        let store = Store::open(sandbox.dir("data")).expect("opens");
        (sandbox, store)
    }

    /// A connection to `path` that bypasses the store, as a tamperer has.
    fn raw(path: &Path) -> Connection {
        Connection::open(path).expect("opens the file directly")
    }

    /// The snapshot of a strict session that has run for `active`.
    fn strict(active_secs: u64) -> EngineState {
        let state = format!(
            r#"{{"session":{{"preset":{{"focus_min":25,"short_break_min":5,"long_break_min":15,"cycles":4}},"lock":{{"kind":"until_timer_ends"}},"first_cycle":1,"active":{{"secs":{active_secs},"nanos":999999999}},"paused":false}}}}"#
        );
        serde_json::from_str(&state).expect("a valid snapshot")
    }

    /// Every file in `dir`, by name, with its size.
    fn files_in(dir: &Path) -> Vec<(String, u64)> {
        let mut files: Vec<(String, u64)> = fs::read_dir(dir)
            .expect("lists")
            .map(|entry| entry.expect("reads an entry"))
            .filter(|entry| entry.metadata().expect("metadata").is_file())
            .map(|entry| {
                let len = entry.metadata().expect("metadata").len();
                (entry.file_name().into_string().expect("UTF-8"), len)
            })
            .collect();
        files.sort();
        files
    }

    fn blocklist(id: &str) -> Blocklist {
        Blocklist {
            id: id.to_owned(),
            name: "Work".to_owned(),
            color: "#112233".to_owned(),
            targets: vec![Target::Site {
                pattern: SitePattern::new("example.com"),
            }],
            exceptions: Vec::new(),
            block_during_breaks: false,
        }
    }

    fn record(lock: LockKind, focus: Duration) -> SessionRecord {
        SessionRecord {
            started_at: SystemTime::UNIX_EPOCH,
            blocklist_id: "work".to_owned(),
            preset: PomodoroPreset::default(),
            lock,
            outcome: SessionOutcome::Completed,
            focus,
        }
    }

    /// The first second after the Unix epoch, as a `[from, to)` range.
    fn first_second() -> (SystemTime, SystemTime) {
        let from = SystemTime::UNIX_EPOCH;
        (
            from,
            from.checked_add(Duration::from_secs(1)).expect("in range"),
        )
    }

    #[test]
    fn the_connection_keeps_its_journal_and_flushes_every_commit() {
        let (_sandbox, store) = store("pragmas");
        let pragma = |name: &str| -> String {
            match store
                .connection
                .pragma_query_value(None, name, |row| row.get::<_, Value>(0))
                .expect("reads")
            {
                Value::Text(text) => text,
                Value::Integer(number) => number.to_string(),
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(pragma("journal_mode"), "persist");
        // 2 is FULL.
        assert_eq!(pragma("synchronous"), "2");
        // 2 is MEMORY.
        assert_eq!(pragma("temp_store"), "2");
        assert_eq!(pragma("trusted_schema"), "0");
        assert_eq!(pragma("cell_size_check"), "1");
        assert_eq!(pragma("user_version"), schema::SCHEMA_VERSION.to_string());
    }

    #[test]
    fn the_connection_trusts_nothing_in_the_file() {
        let (_sandbox, store) = store("hardening");
        let config = |option| store.connection.db_config(option).expect("reads");
        assert!(!config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA));
        assert!(config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE));
        assert!(!config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER));
        assert!(!config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW));
        assert_eq!(
            store
                .connection
                .limit(Limit::SQLITE_LIMIT_LENGTH)
                .expect("reads"),
            connection::MAX_VALUE_BYTES
        );
    }

    // -- WAL is compiled out (security review M1) ---------------------------

    #[test]
    fn write_ahead_logging_is_compiled_out() {
        let (_sandbox, store) = store("no_wal");
        let options: Vec<String> = store
            .connection
            .prepare("PRAGMA compile_options")
            .expect("prepares")
            .query_map([], |row| row.get(0))
            .expect("lists")
            .collect::<Result<_, _>>()
            .expect("reads");
        assert!(
            options.iter().any(|option| option == "OMIT_WAL"),
            "LIBSQLITE3_FLAGS from .cargo/config.toml wasn't applied: {options:?}"
        );
        let mode: String = store
            .connection
            .pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))
            .expect("asks");
        assert_eq!(mode, "persist");
    }

    #[test]
    fn a_planted_wal_file_is_never_opened() {
        let sandbox = Sandbox::new("planted_wal");
        let dir = sandbox.dir("data");
        let mut store = Store::open(&dir).expect("opens");
        store.save_snapshot(&strict(60)).expect("saves");
        drop(store);

        // With WAL compiled in, SQLite would open any `-wal` file before a
        // read, create the `-shm` index next to it, and read pages from it.
        let wal = dir.join("keitora.db-wal");
        let planted = vec![0x37_u8; 64 * 1024];
        fs::write(&wal, &planted).expect("plants a WAL file");

        let store = Store::open(&dir).expect("opens");
        assert_eq!(store.load_snapshot().expect("loads"), Some(strict(60)));
        drop(store);
        assert_eq!(fs::read(&wal).expect("reads"), planted);
        assert!(!dir.join("keitora.db-shm").exists());
    }

    #[test]
    fn a_database_in_wal_mode_is_refused() {
        let sandbox = Sandbox::new("wal_header");
        let dir = sandbox.dir("data");
        drop(Store::open(&dir).expect("opens"));
        // Bytes 18 and 19 of the header are the file format's read and write
        // versions; 2 means WAL.
        let mut file = fs::read(sandbox.db("data")).expect("reads");
        for byte in file.get_mut(18..20).expect("a header") {
            *byte = 2;
        }
        fs::write(sandbox.db("data"), &file).expect("writes");

        let result = Store::open(&dir);
        assert!(
            matches!(result, Err(StoreError::Database { .. })),
            "{result:?}"
        );
        drop(result);
        assert_eq!(fs::read(sandbox.db("data")).expect("reads"), file);
    }

    // -- Planted schema objects (security review M3) ------------------------

    /// Opens a fresh store in `data`, closes it, runs `sql` on the file
    /// directly, and checks that opening it again is refused with the file
    /// left byte for byte as it was.
    fn assert_schema_change_is_refused(test_name: &str, sql: &str) {
        let sandbox = Sandbox::new(test_name);
        let mut store = Store::open(sandbox.dir("data")).expect("opens");
        store.save_snapshot(&strict(60)).expect("saves");
        drop(store);
        raw(&sandbox.db("data"))
            .execute_batch(sql)
            .expect("test setup");
        let before = fs::read(sandbox.db("data")).expect("reads");

        let result = Store::open(sandbox.dir("data"));
        assert!(
            matches!(result, Err(StoreError::UnexpectedSchema)),
            "{sql}: {result:?}"
        );
        drop(result);
        assert_eq!(
            fs::read(sandbox.db("data")).expect("reads"),
            before,
            "{sql}"
        );
    }

    #[test]
    fn a_view_planted_in_place_of_a_table_is_refused() {
        // The reproduction of the review: writes to the view vanish.
        assert_schema_change_is_refused(
            "planted_view",
            "DROP TABLE engine_snapshot;
             CREATE TABLE elsewhere (id INTEGER, json TEXT);
             CREATE VIEW engine_snapshot AS SELECT id, json FROM elsewhere;
             CREATE TRIGGER swallow INSTEAD OF UPDATE ON engine_snapshot BEGIN SELECT 1; END;",
        );
    }

    #[test]
    fn a_planted_trigger_or_virtual_table_is_refused() {
        assert_schema_change_is_refused(
            "planted_trigger",
            "CREATE TRIGGER rewrite AFTER UPDATE ON engine_snapshot \
             BEGIN UPDATE engine_snapshot SET json = '{}'; END;",
        );
        assert_schema_change_is_refused(
            "planted_fts",
            "CREATE VIRTUAL TABLE search USING fts5(text);",
        );
    }

    #[test]
    fn a_version_0_file_with_objects_is_refused_not_migrated() {
        let sandbox = Sandbox::new("version_0_objects");
        fs::create_dir_all(sandbox.dir("data")).expect("creates");
        raw(&sandbox.db("data"))
            .execute_batch("CREATE TABLE planted (x);")
            .expect("test setup");
        let before = fs::read(sandbox.db("data")).expect("reads");

        let result = Store::open(sandbox.dir("data"));
        assert!(matches!(result, Err(StoreError::UnexpectedSchema)));
        drop(result);
        assert_eq!(fs::read(sandbox.db("data")).expect("reads"), before);
    }

    #[test]
    fn two_tables_sharing_a_root_page_are_refused() {
        // The review's reproduction (N1): with `engine_snapshot` pointing at
        // the settings' B-tree, storing settings would overwrite the strict
        // session's snapshot.
        assert_schema_change_is_refused(
            "shared_root_page",
            "PRAGMA writable_schema = ON;
             UPDATE sqlite_schema
                SET rootpage = (SELECT rootpage FROM sqlite_schema WHERE name = 'settings')
              WHERE name = 'engine_snapshot';
             PRAGMA writable_schema = OFF;",
        );
    }

    #[test]
    fn a_database_in_another_format_is_refused() {
        for (name, pragma) in [
            ("page_size", "PRAGMA page_size = 8192;"),
            ("auto_vacuum", "PRAGMA auto_vacuum = FULL;"),
            ("encoding", "PRAGMA encoding = 'UTF-16le';"),
        ] {
            let sandbox = Sandbox::new(&format!("format_{name}"));
            fs::create_dir_all(sandbox.dir("data")).expect("creates");
            // The store's own schema and version, in a file of another
            // format, set before the first table is created.
            let mut planted = raw(&sandbox.db("data"));
            planted.execute_batch(pragma).expect("test setup");
            schema::migrations()
                .to_latest(&mut planted)
                .expect("test setup");
            drop(planted);
            let before = fs::read(sandbox.db("data")).expect("reads");

            let result = Store::open(sandbox.dir("data"));
            assert!(
                matches!(result, Err(StoreError::UnexpectedSchema)),
                "{name}: {result:?}"
            );
            drop(result);
            assert_eq!(fs::read(sandbox.db("data")).expect("reads"), before);
        }
    }

    #[test]
    fn a_damaged_page_is_found_when_opening_and_left_as_it_is() {
        let sandbox = Sandbox::new("damaged_page");
        let mut store = Store::open(sandbox.dir("data")).expect("opens");
        store.put_blocklist(&blocklist("work")).expect("stores");
        drop(store);
        let root: u32 = raw(&sandbox.db("data"))
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE name = 'blocklist'",
                [],
                |row| row.get(0),
            )
            .expect("reads");
        // Garbage over the blocklist page's cell pointers, past the header.
        let mut file = fs::read(sandbox.db("data")).expect("reads");
        let start = usize::try_from((root - 1) * 4096 + 8).expect("fits");
        for byte in file.get_mut(start..start + 16).expect("in the file") {
            *byte = 0xFF;
        }
        fs::write(sandbox.db("data"), &file).expect("damages");

        let result = Store::open(sandbox.dir("data"));
        assert!(
            matches!(
                result,
                Err(StoreError::Corrupt {
                    what: "database file"
                })
            ),
            "{result:?}"
        );
        drop(result);
        assert_eq!(fs::read(sandbox.db("data")).expect("reads"), file);
    }

    #[test]
    fn a_write_that_changes_no_row_or_several_is_an_error() {
        assert!(one_row_changed(1, "x").is_ok());
        for changed in [0, 2] {
            assert!(matches!(
                one_row_changed(changed, "engine snapshot"),
                Err(StoreError::WriteNotApplied {
                    what: "engine snapshot"
                })
            ));
        }
    }

    // -- The journal across a crash (QA F1) ---------------------------------

    #[test]
    fn reopening_writes_the_journal_but_never_the_database_file() {
        let sandbox = Sandbox::new("reopen_no_db_write");
        let mut store = Store::open(sandbox.dir("data")).expect("opens");
        store.save_snapshot(&strict(60)).expect("saves");
        drop(store);
        let before = fs::read(sandbox.db("data")).expect("reads");

        let store = Store::open(sandbox.dir("data")).expect("opens");
        assert_eq!(store.load_snapshot().expect("loads"), Some(strict(60)));
        drop(store);
        assert_eq!(fs::read(sandbox.db("data")).expect("reads"), before);
    }

    #[test]
    fn checkpoints_after_recovering_from_a_crash_need_no_new_disk_space() {
        let sandbox = Sandbox::new("crash_recovery");
        let mut store = Store::open(sandbox.dir("live")).expect("opens");
        store.save_snapshot(&strict(60)).expect("saves");
        drop(store);

        // A checkpoint is under way, its journal written, when the power
        // goes: copy the database and its hot journal as they are then.
        let live = raw(&sandbox.db("live"));
        // With `synchronous = OFF` SQLite writes the journal's header in
        // full at once; otherwise only when it syncs the journal, just
        // before it writes the database, which the copy would have to hit.
        live.execute_batch(
            "PRAGMA journal_mode = PERSIST;
             PRAGMA synchronous = OFF;
             BEGIN IMMEDIATE;
             UPDATE engine_snapshot SET json = upper(json) WHERE id = 1;",
        )
        .expect("starts a checkpoint");
        let crashed = sandbox.dir("crashed");
        fs::create_dir_all(&crashed).expect("creates");
        for name in [DB_FILE_NAME, "keitora.db-journal"] {
            fs::copy(sandbox.dir("live").join(name), crashed.join(name)).expect("copies");
        }
        drop(live);
        let journal = fs::read(crashed.join("keitora.db-journal")).expect("reads");
        assert_ne!(journal.first(), Some(&0), "test setup: the journal is hot");

        // The service starts again: opening plays the journal back, which
        // deletes it, and then grows it back.
        let mut store = Store::open(&crashed).expect("recovers");
        assert_eq!(store.load_snapshot().expect("loads"), Some(strict(60)));

        // From now on SQLite can't create a side file, as on a full disk.
        for name in ["keitora.db-journal", "keitora.db-wal", "keitora.db-shm"] {
            let path = crashed.join(name);
            if !path.exists() {
                fs::create_dir(&path).expect("blocks a side file");
            }
        }
        let before = files_in(&crashed);
        for minute in 2..=20 {
            store
                .save_snapshot(&strict(minute * 61))
                .expect("a checkpoint needs no new disk space");
            assert_eq!(files_in(&crashed), before, "checkpoint {minute}");
        }
        drop(store);
        for name in ["keitora.db-wal", "keitora.db-shm"] {
            let _ = fs::remove_dir(crashed.join(name));
        }
        let store = Store::open(&crashed).expect("opens");
        assert_eq!(store.load_snapshot().expect("loads"), Some(strict(20 * 61)));
    }

    // -- Value sizes (security review L1) -----------------------------------

    /// A valid blocklist at every maximum of `keitora_core::model`, with
    /// as many characters as validation allows that JSON escapes.
    fn worst_case_blocklist() -> Blocklist {
        let text = |prefix: &str, fill: &str, len: usize| -> String {
            let mut text = prefix.to_owned();
            while text.len() < len {
                text.push_str(fill);
            }
            text
        };
        let targets = (0..MAX_TARGETS)
            .map(|i| Target::App {
                name: text(&format!("{i}"), "\"", MAX_NAME_LEN),
                ids: AppIdentifiers {
                    windows_exe: Some(text(&format!("{i}"), "e", MAX_APP_ID_LEN)),
                    windows_path: Some(text(&format!("C:\\{i}"), "\\", MAX_APP_ID_LEN)),
                    android_package: Some(text("a", "\"", MAX_APP_ID_LEN)),
                    ios_token: Some(text("t", "\\", MAX_APP_ID_LEN)),
                },
            })
            .collect();
        let exceptions = (0..MAX_EXCEPTIONS)
            .map(|i| SitePattern::new(text(&format!("e{i}.example.org/"), "q", MAX_PATTERN_LEN)))
            .collect();
        let blocklist = Blocklist {
            id: text("big-", "a", MAX_ID_LEN),
            name: text("n", "\"", MAX_NAME_LEN),
            color: "#abcdef".to_owned(),
            targets,
            exceptions,
            block_during_breaks: true,
        };
        blocklist.validate().expect("test setup: valid");
        blocklist
    }

    #[test]
    fn the_largest_valid_blocklist_fits_under_the_value_limit() {
        let blocklist = worst_case_blocklist();
        let json = serde_json::to_string(&blocklist).expect("encodes");
        assert!(json.len() <= connection::MAX_BLOCKLIST_JSON_BYTES);

        let (_sandbox, mut store) = store("largest_value");
        store.put_blocklist(&blocklist).expect("stores");
        assert_eq!(
            store.blocklist(&blocklist.id).expect("reads"),
            Some(blocklist)
        );
    }

    #[test]
    fn a_stored_value_over_the_limit_is_an_error_not_read() {
        let sandbox = Sandbox::new("value_over_limit");
        let mut store = Store::open(sandbox.dir("data")).expect("opens");
        store.put_blocklist(&blocklist("work")).expect("stores");
        drop(store);
        // 9 000 000 bytes of text, through a connection without the limit.
        raw(&sandbox.db("data"))
            .execute_batch("UPDATE blocklist SET json = hex(zeroblob(4500000));")
            .expect("tampers");

        let store = Store::open(sandbox.dir("data")).expect("opens");
        assert!(matches!(
            store.blocklist("work"),
            Err(StoreError::Database { .. })
        ));
    }

    // -- Session records (QA F3) --------------------------------------------

    #[test]
    fn a_session_record_with_an_invalid_field_is_refused_and_not_stored() {
        let (_sandbox, mut store) = store("invalid_record");
        let mut bad_id = record(LockKind::None, Duration::ZERO);
        bad_id.blocklist_id = "not an id!".to_owned();
        let mut empty_id = record(LockKind::None, Duration::ZERO);
        empty_id.blocklist_id = String::new();
        let mut long_id = record(LockKind::None, Duration::ZERO);
        long_id.blocklist_id = "a".repeat(MAX_ID_LEN + 1);
        for invalid in [bad_id, empty_id, long_id] {
            assert!(matches!(
                store.record_session(&invalid),
                Err(StoreError::InvalidRecord {
                    what: "blocklist id"
                })
            ));
        }
        assert!(matches!(
            store.record_session(&record(LockKind::RandomText { len: 0 }, Duration::ZERO)),
            Err(StoreError::InvalidRecord { what: "lock" })
        ));
        let (from, to) = first_second();
        assert_eq!(store.history(from, to).expect("reads"), Vec::new());
    }

    #[test]
    fn a_stored_session_with_an_invalid_blocklist_id_is_corrupt() {
        let (_sandbox, mut store) = store("history_blocklist_id");
        store
            .record_session(&record(LockKind::None, Duration::ZERO))
            .expect("records");
        store
            .connection
            .execute("UPDATE session_history SET blocklist_id = 'x y'", [])
            .expect("tampers");
        let (from, to) = first_second();
        assert!(matches!(
            store.history(from, to),
            Err(StoreError::Corrupt {
                what: "session record"
            })
        ));
    }

    #[test]
    fn every_saved_snapshot_takes_exactly_the_fixed_length() {
        let (_sandbox, mut store) = store("padding");
        let clock = SystemClock::new();
        let mut engine = Engine::new();
        let idle = engine.snapshot(&clock);
        engine
            .start(PomodoroPreset::default(), LockKind::UntilTimerEnds, &clock)
            .expect("starts");
        let strict = engine.snapshot(&clock);

        for state in [&idle, &strict, &idle] {
            store.save_snapshot(state).expect("saves");
            let len: i64 = store
                .connection
                .query_row(
                    "SELECT octet_length(json) FROM engine_snapshot",
                    [],
                    |row| row.get(0),
                )
                .expect("reads");
            assert_eq!(len, i64::try_from(MAX_SNAPSHOT_BYTES).expect("small"));
            assert_eq!(store.load_snapshot().expect("loads").as_ref(), Some(state));
        }
        let rows: i64 = store
            .connection
            .query_row("SELECT count(*) FROM engine_snapshot", [], |row| row.get(0))
            .expect("counts");
        assert_eq!(rows, 1);
    }

    #[test]
    fn a_blocklist_stored_under_another_id_is_corrupt() {
        let (_sandbox, mut store) = store("id_mismatch");
        store.put_blocklist(&blocklist("work")).expect("stores");
        store
            .connection
            .execute("UPDATE blocklist SET id = 'play'", [])
            .expect("tampers");

        assert!(matches!(
            store.blocklist("play"),
            Err(StoreError::Corrupt { what: "blocklist" })
        ));
        assert!(matches!(
            store.blocklists(),
            Err(StoreError::Corrupt { what: "blocklist" })
        ));
    }

    #[test]
    fn a_stored_blocklist_that_isnt_json_is_corrupt() {
        let (_sandbox, mut store) = store("blocklist_not_json");
        store.put_blocklist(&blocklist("work")).expect("stores");
        store
            .connection
            .execute(r#"UPDATE blocklist SET json = '{"id":'"#, [])
            .expect("tampers");
        assert!(matches!(
            store.blocklist("work"),
            Err(StoreError::Corrupt { what: "blocklist" })
        ));
    }

    #[test]
    fn a_session_keeps_its_focus_time_to_the_nanosecond() {
        let (_sandbox, mut store) = store("focus_nanos");
        let exact = record(LockKind::None, Duration::new(1_500, 123_456_789));
        store.record_session(&exact).expect("records");
        let (from, to) = first_second();
        assert_eq!(store.history(from, to).expect("reads"), vec![exact]);
    }

    #[test]
    fn a_focus_time_beyond_the_database_is_refused_and_not_stored() {
        let (_sandbox, mut store) = store("focus_out_of_range");
        let result = store.record_session(&record(LockKind::None, Duration::MAX));
        assert!(matches!(
            result,
            Err(StoreError::OutOfRange { what: "focus time" })
        ));
        let (from, to) = first_second();
        assert_eq!(store.history(from, to).expect("reads"), Vec::new());
    }

    #[test]
    fn a_stored_session_with_an_invalid_lock_is_corrupt() {
        let (_sandbox, mut store) = store("history_lock");
        store
            .record_session(&record(LockKind::RandomText { len: 8 }, Duration::ZERO))
            .expect("records");
        store
            .connection
            .execute(
                r#"UPDATE session_history SET lock = '{"kind":"random_text","len":0}'"#,
                [],
            )
            .expect("tampers");
        let (from, to) = first_second();
        assert!(matches!(
            store.history(from, to),
            Err(StoreError::Corrupt {
                what: "session record"
            })
        ));
    }

    #[test]
    fn the_tables_refuse_unknown_outcomes_and_kinds() {
        let (_sandbox, store) = store("checks");
        let outcome = store.connection.execute(
            "INSERT INTO session_history \
               (started_at_ms, blocklist_id, preset, lock, outcome, focus_ns) \
             VALUES (0, 'a', '{}', '{}', 'abandoned', 0)",
            [],
        );
        assert!(outcome.is_err());
        let kind = store.connection.execute(
            "INSERT INTO block_event (at_ms, kind, target) VALUES (0, 'file', 'x')",
            [],
        );
        assert!(kind.is_err());
    }

    #[test]
    fn errors_name_what_failed_never_the_value() {
        let corrupt = StoreError::Corrupt { what: "settings" };
        assert_eq!(corrupt.to_string(), "the stored settings can't be decoded");
        let too_large = StoreError::SnapshotTooLarge {
            len: 4096,
            max: MAX_SNAPSHOT_BYTES,
        };
        assert_eq!(
            too_large.to_string(),
            "the engine snapshot is 4096 bytes long, more than the maximum of 2048"
        );
    }

    #[test]
    fn outcomes_and_kinds_read_back_as_written() {
        for outcome in [SessionOutcome::Completed, SessionOutcome::Stopped] {
            assert_eq!(SessionOutcome::parse(outcome.as_str()), Some(outcome));
        }
        for kind in [TargetKind::Site, TargetKind::App] {
            assert_eq!(TargetKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(SessionOutcome::parse("Completed"), None);
        assert_eq!(TargetKind::parse(""), None);
    }

    /// `state` bound to `blocklist_id` only.
    fn bound_to(state: EngineState, blocklist_id: Option<&str>) -> BoundSnapshot {
        BoundSnapshot {
            state,
            blocklist_id: blocklist_id.map(str::to_owned),
            owner: None,
            started_at: None,
            block_system_tools: false,
        }
    }

    /// `state` bound to `work`, a starter and a start time.
    fn bound_in_full(state: EngineState) -> BoundSnapshot {
        BoundSnapshot {
            state,
            blocklist_id: Some("work".to_owned()),
            owner: Some(StoredOwner {
                sid: "S-1-5-21-1-2-3-1001".to_owned(),
                session_id: 4,
            }),
            started_at: Some(
                SystemTime::UNIX_EPOCH
                    .checked_add(Duration::from_millis(1_800_000_000_123))
                    .expect("in range"),
            ),
            block_system_tools: true,
        }
    }

    #[test]
    fn a_bound_snapshot_reads_back_with_its_id_and_as_a_plain_state() {
        let (_sandbox, mut store) = store("bound-snapshot");
        let state = strict(600);
        store
            .save_bound_snapshot(&bound_to(state.clone(), Some("work")))
            .expect("saves");
        assert_eq!(
            store.load_bound_snapshot().expect("loads"),
            Some(bound_to(state.clone(), Some("work")))
        );
        assert_eq!(store.load_snapshot().expect("loads"), Some(state.clone()));
        let json: String = store
            .connection
            .query_row("SELECT json FROM engine_snapshot", [], |row| row.get(0))
            .expect("reads");
        assert_eq!(json.len(), MAX_SNAPSHOT_BYTES);
        assert!(
            json.trim_end().ends_with(r#""blocklist_id":"work"}"#),
            "{json}"
        );

        // An idle snapshot has no id, and a plain one reads back without.
        let idle = Engine::new().snapshot(&SystemClock::new());
        store
            .save_bound_snapshot(&bound_to(idle.clone(), None))
            .expect("saves");
        assert_eq!(
            store.load_bound_snapshot().expect("loads"),
            Some(bound_to(idle, None))
        );
        store.save_snapshot(&state).expect("saves");
        assert_eq!(
            store.load_bound_snapshot().expect("loads"),
            Some(bound_to(state, None))
        );
    }

    #[test]
    fn a_bound_snapshot_keeps_its_starter_and_start_time_in_the_same_value() {
        let (_sandbox, mut store) = store("bound-snapshot-owner");
        let bound = bound_in_full(strict(600));
        store.save_bound_snapshot(&bound).expect("saves");
        assert_eq!(store.load_bound_snapshot().expect("loads"), Some(bound));
        assert_eq!(store.load_snapshot().expect("loads"), Some(strict(600)));
        let json: String = store
            .connection
            .query_row("SELECT json FROM engine_snapshot", [], |row| row.get(0))
            .expect("reads");
        assert!(
            json.trim_end().ends_with(
                r#""blocklist_id":"work","owner_sid":"S-1-5-21-1-2-3-1001","owner_session_id":4,"started_at_ms":1800000000123,"block_system_tools":true}"#
            ),
            "{json}"
        );
    }

    #[test]
    fn the_longest_bound_snapshot_fits_its_slot() {
        let (_sandbox, mut store) = store("bound-snapshot-longest");
        // The longest preset, a 256-character text lock, and an active time
        // with every digit of a session's longest schedule.
        let state: EngineState = serde_json::from_str(
            r#"{"session":{"preset":{"focus_min":120,"short_break_min":30,"long_break_min":60,"cycles":8},"lock":{"kind":"random_text","len":256},"first_cycle":8,"active":{"secs":73799,"nanos":999999999},"paused":false}}"#,
        )
        .expect("a valid snapshot");
        let sid = format!("S-1-0x{}{}", "F".repeat(12), "-4294967295".repeat(15));
        assert_eq!(sid.len(), 183);
        assert!(is_valid_sid(&sid));
        let slot = SnapshotSlot {
            state: &state,
            blocklist_id: Some(&"a".repeat(MAX_ID_LEN)),
            owner_sid: Some(&sid),
            owner_session_id: Some(u32::MAX),
            // Longer than any time Windows can hold.
            started_at_ms: Some(i64::MIN),
            block_system_tools: true,
        };
        let json = encode(&slot, "engine snapshot").expect("encodes");
        assert_eq!(
            json.len(),
            578,
            "the figure in MAX_SNAPSHOT_BYTES's documentation"
        );
        assert!(json.len() <= MAX_SNAPSHOT_BYTES);
        store.save_snapshot_json(json).expect("saves");
        assert!(
            store.load_bound_snapshot().is_err(),
            "i64::MIN ms isn't a time"
        );
    }

    #[test]
    fn only_the_text_forms_windows_writes_are_sids() {
        let own = keitora_sys::security::current_process_sid().expect("reads this process's SID");
        assert!(is_valid_sid(&own), "{own}");
        for sid in [
            "S-1-5-18",
            "S-1-5-21-1004336348-1177238915-682003330-512",
            "S-1-0x123456789ABC-1",
            "S-1-0x000100000000-0",
            "S-1-4294967295-0",
            "S-1-5-0-10",
            &format!("S-1-5{}", "-4294967295".repeat(15)),
        ] {
            assert!(is_valid_sid(sid), "{sid}");
        }
        for not_a_sid in [
            "",
            "S-1",
            "S-1-",
            "S-2-5-18",
            "s-1-5-18",
            "S-1-5-",
            "S-1-5--18",
            "S-1-5-18 ",
            "S-1-5-+18",
            "S-1-5-4294967296",
            "S-1-281474976710656-0",
            "S-1-0x12345678ABC-1",
            "S-1-0x123456789ABG-1",
            "S-1-5-*",
            // Not canonical: one SID has one text.
            "S-1-5",
            "S-1-0x123456789abc-1",
            "S-1-0x00000000FFFF-1",
            "S-1-281474976710655-0",
            "S-1-5-021",
            "S-1-05-21",
            "S-1-5-00",
            &format!("S-1-5{}", "-1".repeat(16)),
            &format!("S-1-5-{}", "0".repeat(21)),
        ] {
            assert!(!is_valid_sid(not_a_sid), "{not_a_sid}");
        }
    }

    #[test]
    fn a_bound_snapshot_refuses_a_bad_id_and_keeps_the_stored_one() {
        let (_sandbox, mut store) = store("bound-snapshot-refused");
        let stored = bound_in_full(strict(1));
        store.save_bound_snapshot(&stored).expect("saves");
        let idle = Engine::new().snapshot(&SystemClock::new());
        for (state, id) in [(&strict(2), "not an id"), (&strict(2), ""), (&idle, "work")] {
            assert!(matches!(
                store.save_bound_snapshot(&bound_to(state.clone(), Some(id))),
                Err(StoreError::InvalidRecord {
                    what: "blocklist id"
                })
            ));
        }
        let mut bad_owner = bound_in_full(strict(2));
        if let Some(owner) = bad_owner.owner.as_mut() {
            owner.sid = "S-1-5-21-1-2-3-1001 or anyone".to_owned();
        }
        let mut idle_with_owner = bound_in_full(idle.clone());
        idle_with_owner.blocklist_id = None;
        idle_with_owner.started_at = None;
        let mut idle_with_start = bound_to(idle.clone(), None);
        idle_with_start.started_at = Some(SystemTime::UNIX_EPOCH);
        let mut idle_with_system_tools = bound_to(idle, None);
        idle_with_system_tools.block_system_tools = true;
        for (snapshot, what) in [
            (bad_owner, "owner"),
            (idle_with_owner, "owner"),
            (idle_with_start, "start time"),
            (idle_with_system_tools, "system tools"),
        ] {
            let result = store.save_bound_snapshot(&snapshot);
            assert!(
                matches!(&result, Err(StoreError::InvalidRecord { what: found }) if *found == what),
                "{what}: {result:?}"
            );
        }
        assert_eq!(store.load_bound_snapshot().expect("loads"), Some(stored));
    }

    #[test]
    fn a_stored_binding_that_is_invalid_or_has_no_session_is_corrupt() {
        let (_sandbox, mut store) = store("bound-snapshot-corrupt");
        store
            .save_bound_snapshot(&bound_in_full(strict(1)))
            .expect("saves");
        let session = r#""session":{"preset":{"focus_min":25,"short_break_min":5,"long_break_min":15,"cycles":4},"lock":{"kind":"until_timer_ends"},"first_cycle":1,"active":{"secs":1,"nanos":0},"paused":false}"#;
        for json in [
            r#"{"session":null,"blocklist_id":"work"}"#.to_owned(),
            r#"{"session":null,"blocklist_id":"no way"}"#.to_owned(),
            r#"{"session":null,"owner_sid":"S-1-5-18","owner_session_id":1}"#.to_owned(),
            r#"{"session":null,"started_at_ms":0}"#.to_owned(),
            format!(r#"{{{session},"blocklist_id":"no way"}}"#),
            format!(r#"{{{session},"owner_sid":"anyone","owner_session_id":1}}"#),
            format!(r#"{{{session},"owner_sid":"S-1-5-21-1-2-3-1001"}}"#),
            format!(r#"{{{session},"owner_session_id":1}}"#),
            format!(r#"{{{session},"owner_sid":"S-1-5-21-1-2-3-1001","owner_session_id":-1}}"#),
            format!(r#"{{{session},"started_at_ms":"yesterday"}}"#),
            format!(r#"{{{session},"started_at_ms":{}}}"#, i64::MAX),
            r#"{"session":null,"block_system_tools":true}"#.to_owned(),
            format!(r#"{{{session},"block_system_tools":null}}"#),
            format!(r#"{{{session},"block_system_tools":1}}"#),
            format!(r#"{{{session},"block_system_tools":"true"}}"#),
        ] {
            let padded = format!("{json:<width$}", width = MAX_SNAPSHOT_BYTES);
            store
                .connection
                .execute("UPDATE engine_snapshot SET json = ?1", [&padded])
                .expect("tampers");
            assert!(matches!(
                store.load_bound_snapshot(),
                Err(StoreError::Corrupt {
                    what: "engine snapshot"
                })
            ));
        }
    }

    #[test]
    fn usable_blocklists_skip_the_ones_that_cant_be_read_and_keep_the_rest() {
        let (_sandbox, mut store) = store("usable-blocklists");
        for id in ["a", "b", "c", "d"] {
            store.put_blocklist(&blocklist(id)).expect("stores");
        }
        // `b` fails validation, `c` doesn't decode.
        store
            .connection
            .execute_batch(
                "UPDATE blocklist SET json = replace(json, '#112233', '#11223g') WHERE id = 'b';
                 UPDATE blocklist SET json = '{' WHERE id = 'c';",
            )
            .expect("tampers");
        assert!(store.blocklists().is_err(), "the whole list fails");
        let (usable, skipped) = store.usable_blocklists().expect("reads");
        assert_eq!(usable, vec![blocklist("a"), blocklist("d")]);
        assert_eq!(skipped, 2);
    }

    #[test]
    fn history_pages_come_newest_first_from_the_given_time() {
        let (_sandbox, mut store) = store("history-pages");
        let at = |secs: u64| {
            SystemTime::UNIX_EPOCH
                .checked_add(Duration::from_secs(secs))
                .expect("in range")
        };
        for secs in [10, 30, 20, 30] {
            let mut entry = record(LockKind::None, Duration::from_secs(secs));
            entry.started_at = at(secs);
            store.record_session(&entry).expect("records");
        }
        let focus = |page: &Page<SessionRecord>| -> Vec<u64> {
            page.items
                .iter()
                .map(|entry| entry.focus.as_secs())
                .collect()
        };

        let first = store.history_page(None, 0, 2).expect("reads");
        assert_eq!((focus(&first), first.more), (vec![30, 30], true));
        let second = store.history_page(None, 2, 2).expect("reads");
        assert_eq!((focus(&second), second.more), (vec![20, 10], false));
        let since = store.history_page(Some(at(20)), 0, 10).expect("reads");
        assert_eq!((focus(&since), since.more), (vec![30, 30, 20], false));
        for offset in [4, u32::MAX] {
            let past = store.history_page(None, offset, 100).expect("reads");
            assert_eq!((past.items.len(), past.more), (0, false));
        }
    }

    #[test]
    fn targets_are_cut_on_a_character_boundary() {
        assert_eq!(capped_target("steam.exe"), "steam.exe");
        let exact = "a".repeat(MAX_BLOCK_EVENT_TARGET_LEN);
        assert_eq!(capped_target(&exact), exact);
        // `é` is two bytes: the cap falls inside the last one that would fit.
        let accents = format!("x{}", "é".repeat(MAX_BLOCK_EVENT_TARGET_LEN));
        let cut = capped_target(&accents);
        assert_eq!(cut.len(), MAX_BLOCK_EVENT_TARGET_LEN - 1);
        assert!(accents.starts_with(cut));
        assert_eq!(capped_target(""), "");
    }

    #[test]
    fn a_long_target_is_stored_cut() {
        let (_sandbox, mut store) = store("long-target");
        store
            .record_block_event(&BlockEvent {
                at: SystemTime::UNIX_EPOCH,
                kind: TargetKind::Site,
                target: "s".repeat(MAX_BLOCK_EVENT_TARGET_LEN * 3),
            })
            .expect("records");
        let stored = store.block_events_page(0, 1).expect("reads").items;
        assert_eq!(
            stored.first().map(|event| event.target.len()),
            Some(MAX_BLOCK_EVENT_TARGET_LEN)
        );
    }

    #[test]
    fn block_event_pages_come_newest_first() {
        let (_sandbox, mut store) = store("block-event-pages");
        for (secs, target) in [(1, "a.exe"), (3, "c.exe"), (2, "b.exe")] {
            store
                .record_block_event(&BlockEvent {
                    at: SystemTime::UNIX_EPOCH
                        .checked_add(Duration::from_secs(secs))
                        .expect("in range"),
                    kind: TargetKind::App,
                    target: target.to_owned(),
                })
                .expect("records");
        }
        let targets = |page: &Page<BlockEvent>| -> Vec<String> {
            page.items
                .iter()
                .map(|event| event.target.clone())
                .collect()
        };
        let first = store.block_events_page(0, 2).expect("reads");
        assert_eq!(targets(&first), vec!["c.exe", "b.exe"]);
        assert!(first.more);
        let last = store.block_events_page(2, 2).expect("reads");
        assert_eq!(targets(&last), vec!["a.exe"]);
        assert!(!last.more);
        let past = store.block_events_page(u32::MAX, 100).expect("reads");
        assert_eq!((past.items.len(), past.more), (0, false));
    }

    #[test]
    fn a_batch_of_block_events_is_recorded_in_order_and_counted_once() {
        let (sandbox, mut store) = store("block-event-batch");
        let event = |secs: u64, target: &str| BlockEvent {
            at: SystemTime::UNIX_EPOCH
                .checked_add(Duration::from_secs(secs))
                .expect("in range"),
            kind: TargetKind::App,
            target: target.to_owned(),
        };
        store.record_block_events(&[]).expect("nothing to record");
        assert_eq!(
            store.block_event_rows, None,
            "an empty batch counts nothing"
        );
        store
            .record_block_events(&[event(1, "a.exe"), event(2, "b.exe"), event(3, "c.exe")])
            .expect("records");
        assert_eq!(store.block_event_rows, Some(3));
        let page = store.block_events_page(0, 10).expect("reads").items;
        assert_eq!(
            page,
            vec![event(3, "c.exe"), event(2, "b.exe"), event(1, "a.exe")]
        );

        // A batch that fails stores nothing and forgets the count, so the
        // next one counts again.
        let lock = Connection::open(sandbox.db("data")).expect("opens the file directly");
        lock.execute_batch("BEGIN IMMEDIATE")
            .expect("takes the lock");
        assert!(store.record_block_events(&[event(4, "d.exe")]).is_err());
        assert_eq!(store.block_event_rows, None);
        lock.execute_batch("ROLLBACK").expect("releases the lock");
        store
            .record_block_events(&[event(5, "e.exe")])
            .expect("records");
        assert_eq!(store.block_event_rows, Some(4));
        assert_eq!(
            store.block_events_page(0, 10).expect("reads").items.len(),
            4
        );
    }

    #[test]
    fn blocklist_summaries_page_in_stored_order_without_targets() {
        let (_sandbox, mut store) = store("summaries");
        for id in ["c", "a", "b"] {
            store.put_blocklist(&blocklist(id)).expect("stores");
        }
        let ids = |page: &Page<BlocklistSummary>| -> Vec<String> {
            page.items
                .iter()
                .map(|summary| summary.id.clone())
                .collect()
        };
        let first = store.blocklist_summaries_page(0, 2).expect("reads");
        assert_eq!(
            (ids(&first), first.more),
            (vec!["c".to_owned(), "a".to_owned()], true)
        );
        assert_eq!(first.items[0].name, "Work");
        assert_eq!(first.items[0].color, "#112233");
        let last = store.blocklist_summaries_page(2, 2).expect("reads");
        assert_eq!((ids(&last), last.more), (vec!["b".to_owned()], false));
        let past = store
            .blocklist_summaries_page(u32::MAX, 100)
            .expect("reads");
        assert_eq!((past.items.len(), past.more), (0, false));
    }

    #[test]
    fn a_tampered_summary_is_an_error_not_listed() {
        for (test_name, json, corrupt) in [
            ("summary-not-json", "not json", true),
            (
                "summary-other-id",
                r##"{"id":"x","name":"W","color":"#112233"}"##,
                true,
            ),
            (
                "summary-name-number",
                r##"{"id":"a","name":5,"color":"#112233"}"##,
                true,
            ),
            (
                "summary-bad-color",
                r##"{"id":"a","name":"W","color":"red"}"##,
                false,
            ),
        ] {
            let (_sandbox, mut store) = store(test_name);
            store.put_blocklist(&blocklist("a")).expect("stores");
            store
                .connection
                .execute("UPDATE blocklist SET json = ?1", [json])
                .expect("tampers");
            let result = store.blocklist_summaries_page(0, 10);
            if corrupt {
                assert!(
                    matches!(result, Err(StoreError::Corrupt { what: "blocklist" })),
                    "{test_name}: {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(StoreError::InvalidStoredBlocklist { .. })),
                    "{test_name}: {result:?}"
                );
            }
        }
    }

    #[test]
    fn a_new_blocklist_beyond_the_cap_is_refused_but_a_stored_one_can_change() {
        let (_sandbox, mut store) = store("blocklist-cap");
        store.put_blocklist(&blocklist("b0")).expect("stores");
        // The rest in one transaction, which is much faster than one each.
        let transaction = store.connection.transaction().expect("begins");
        for n in 1..MAX_BLOCKLISTS {
            let id = format!("b{n}");
            let json = serde_json::to_string(&blocklist(&id)).expect("encodes");
            transaction
                .execute(
                    "INSERT INTO blocklist (id, json) VALUES (?1, ?2)",
                    params![id, json],
                )
                .expect("inserts");
        }
        transaction.commit().expect("commits");

        assert!(matches!(
            store.put_blocklist(&blocklist("one-too-many")),
            Err(StoreError::TooManyBlocklists {
                max: MAX_BLOCKLISTS
            })
        ));
        assert_eq!(store.blocklist("one-too-many").expect("reads"), None);
        let mut renamed = blocklist("b0");
        renamed.name = "Renamed".to_owned();
        store
            .put_blocklist(&renamed)
            .expect("replaces a stored one");
        assert_eq!(store.blocklist("b0").expect("reads"), Some(renamed));
    }

    #[test]
    fn a_consistent_read_sees_one_state_of_the_database() {
        let (sandbox, mut store) = store("consistent_read");
        store.save_snapshot(&strict(60)).expect("saves");
        let writer = raw(&sandbox.db("data"));
        writer
            .busy_timeout(Duration::ZERO)
            .expect("sets the timeout");
        // The store's own journal mode: in the default one, the writer would
        // try to delete the journal the store keeps open.
        let mode: String = writer
            .query_row("PRAGMA journal_mode = PERSIST", [], |row| row.get(0))
            .expect("sets the journal mode");
        assert_eq!(mode, "persist");
        let (first, write) = store
            .read_consistently(|store| {
                let first = store.load_snapshot().expect("reads");
                // Another process's write can't commit while the read runs.
                let write = writer.execute("UPDATE engine_snapshot SET json = '{}'", []);
                (first, write)
            })
            .expect("the transaction begins and ends");
        assert_eq!(first, Some(strict(60)));
        assert!(write.is_err(), "the write waits for the read: {write:?}");
        assert_eq!(store.load_snapshot().expect("reads"), Some(strict(60)));
        writer
            .execute(
                "UPDATE engine_snapshot SET json = ?1",
                [serde_json::to_string(&strict(61)).expect("encodes")],
            )
            .expect("writes once the read has ended");
    }
}
