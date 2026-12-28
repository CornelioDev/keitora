// SPDX-License-Identifier: MIT OR Apache-2.0

//! Logging: `tracing` records written to daily files in
//! `<data dir>\logs`, which is `%ProgramData%\Keitora\logs` in service mode.
//!
//! - A file is named after its day, in UTC: `keitora.2026-11-10.log`. A new
//!   file starts at midnight UTC; starting again on the same day appends to
//!   that day's file, and an earlier day's file is never written to again.
//! - At most [`MAX_LOG_FILES`] files are kept: when a new one is opened, the
//!   oldest ones are deleted.
//! - A day's file stops growing at [`MAX_LOG_FILE_BYTES`], what earlier runs
//!   wrote that day included: one last line says that logging is suspended,
//!   and later records are dropped until the next day. So the folder can't grow
//!   without limit, although a client can cause records and only an
//!   administrator can delete the files (#191). A warning that a client can
//!   cause as often as it likes also goes through a [`RepeatedWarning`], so
//!   that it doesn't push the useful records out.
//! - Records are handed to a writer thread of their own
//!   (`tracing_appender::non_blocking`), so no thread that logs ever waits
//!   on the disk, stderr or a lock someone holds on a file. If that thread
//!   falls [`BUFFERED_LINES`] behind, new records are dropped rather than
//!   waited for. The caller holds the [`LogGuard`] until the process ends;
//!   dropping it writes what is still buffered, waiting about a second at
//!   most, so a clean stop loses nothing.
//! - If the folder can't be created or a file can't be opened, records go to
//!   stderr instead, and the problem is reported there. The service keeps
//!   running: refusing to run would let anyone who can break the log folder
//!   switch off blocking and strict mode. In service mode stderr goes
//!   nowhere, so those records are lost.
//! - In service mode the data folder is secured before logging starts
//!   ([`crate::data_dir::secure_data_dir`], T-5.3): before that, any
//!   standard user could create files in the log folder, plant a day's file
//!   before the service opened it, hold an opportunistic lock on one so that
//!   opening or deleting it hung, along with every thread that logs, or steer
//!   which files the retention deletes through their creation times. If the
//!   folder is refused, logs go to stderr instead ([`init_without_files`]).
//!
//! # What may be logged
//!
//! Logs must never hold blocklists, URLs, window titles or other user data,
//! and values are never logged with `{:?}`, which prints every field of a
//! type, present or added later. Log what happened and, where needed, a
//! value chosen on purpose and printed with `Display`
//! (`docs/architecture.md`, "Storage").

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io};

use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::{FormatTime as _, SystemTime};

use crate::{error_chain, print_error};

/// How every log file's name starts.
pub const LOG_FILE_PREFIX: &str = "keitora";

/// How every log file's name ends, after a dot.
pub const LOG_FILE_SUFFIX: &str = "log";

/// How many daily log files are kept, today's included: two weeks.
pub const MAX_LOG_FILES: usize = 14;

/// How long a day's log file may get, but for the line that says that logging
/// is suspended: 50 MiB.
pub const MAX_LOG_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// How often a [`RepeatedWarning`] is logged at most.
pub const REPEATED_WARNING_INTERVAL: Duration = Duration::from_secs(60);

/// How the last line of a full file ends, after its time.
const SUSPENDED: &str = "  WARN keitora_service::logging: today's log file is full, so logging is \
                         suspended until tomorrow (UTC)\n";

/// The most detailed level that is logged.
const MAX_LEVEL: LevelFilter = LevelFilter::INFO;

/// How many records may wait for the writer thread; beyond that, new ones
/// are dropped.
pub const BUFFERED_LINES: usize = 16_384;

/// Keeps the log writer thread running. Hold it until the process ends:
/// dropping it writes the records still buffered, waiting about a second at
/// most, and stops the thread, after which nothing more is logged.
#[must_use = "dropping the guard stops logging"]
#[derive(Debug)]
pub struct LogGuard {
    /// Only held: dropping it is what flushes and stops the writer.
    _worker: WorkerGuard,
}

/// Sends this process's `tracing` records to daily files in `logs_dir`,
/// creating the folder if needed. If that fails, sends them to stderr and
/// logs why there.
///
/// Call it once, as soon as the process may write to disk, and hold the
/// guard it returns until the process ends; later calls change nothing and
/// print an error on stderr.
pub fn init(logs_dir: &Path) -> LogGuard {
    match daily_files(logs_dir) {
        Ok(files) => install(files),
        Err(error) => {
            let guard = install(io::stderr());
            tracing::error!(
                "can't write log files to {}, logging to stderr instead: {}",
                logs_dir.display(),
                error_chain(&error)
            );
            guard
        }
    }
}

/// Sends this process's `tracing` records to stderr, when there is no
/// folder for log files, and logs `reason` there.
///
/// Call it instead of [`init`], once, and hold the guard it returns until
/// the process ends.
pub fn init_without_files(reason: &dyn std::error::Error) -> LogGuard {
    let guard = install(io::stderr());
    tracing::error!(
        "no folder for log files, logging to stderr instead: {}",
        error_chain(reason)
    );
    guard
}

/// Why [`daily_files`] can't write to a log folder.
#[derive(Debug, thiserror::Error)]
pub enum LogFilesError {
    /// The folder, or one of its parents, can't be created; for example,
    /// because a file has its name.
    #[error("can't create the log folder")]
    CreateFolder(#[source] io::Error),
    /// Today's file can't be opened.
    #[error("can't open today's log file")]
    OpenFile(#[source] InitError),
}

/// [`daily_files_with_cap`] of [`MAX_LOG_FILE_BYTES`].
///
/// # Errors
///
/// As [`daily_files_with_cap`].
pub fn daily_files(
    logs_dir: &Path,
) -> Result<impl io::Write + Send + 'static + use<>, LogFilesError> {
    daily_files_with_cap(logs_dir, MAX_LOG_FILE_BYTES)
}

/// The writer of daily log files in `logs_dir`, which it creates if needed,
/// with its parents. It opens today's file, and deletes the oldest files
/// beyond [`MAX_LOG_FILES`].
///
/// Each write is one record. One that would take the day's file beyond
/// `max_file_bytes` is dropped, as is every later one that day, and the file
/// says so in its last line. To the caller, those writes succeed.
///
/// # Errors
///
/// Returns a [`LogFilesError`] if the folder can't be created or today's
/// file can't be opened.
pub fn daily_files_with_cap(
    logs_dir: &Path,
    max_file_bytes: u64,
) -> Result<impl io::Write + Send + 'static + use<>, LogFilesError> {
    // Created here, not left to `build`, which looks for old files to delete
    // before it creates the folder, and prints an error on stderr when it
    // isn't there yet.
    fs::create_dir_all(logs_dir).map_err(LogFilesError::CreateFolder)?;
    // `build` returns an error where `tracing_appender::rolling::daily`
    // would panic.
    let files = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)
        .map_err(LogFilesError::OpenFile)?;
    Ok(CappedFiles::new(files, logs_dir, max_file_bytes, utc_now))
}

/// Now, in UTC, as the records show it: `2026-11-10T09:30:00.123456Z`.
fn utc_now() -> String {
    let mut now = String::new();
    // Writing to a `String` can't fail.
    let _ = SystemTime.format_time(&mut Writer::new(&mut now));
    now
}

/// The day of `now`, which [`utc_now`] returned: `2026-11-10`. Later days
/// compare greater.
fn day_of(now: &str) -> &str {
    now.get(.."2026-11-10".len()).unwrap_or_default()
}

/// Daily files, `files`, that stop growing at a size.
#[derive(Debug)]
struct CappedFiles<W, N> {
    /// Writes each record to its day's file.
    files: W,
    /// Tells the time, as [`utc_now`] does.
    now: N,
    /// The folder of the files.
    logs_dir: PathBuf,
    /// How long each file may get.
    max_file_bytes: u64,
    /// The day of the file being written. It never goes back, as `files`
    /// doesn't either when the clock does.
    day: String,
    /// How long that file is.
    written: u64,
    /// Whether that file is full and says so.
    suspended: bool,
}

impl<W: io::Write, N: Fn() -> String> CappedFiles<W, N> {
    /// Caps `files`, the daily files of `logs_dir`.
    fn new(files: W, logs_dir: &Path, max_file_bytes: u64, now: N) -> Self {
        let mut capped = Self {
            files,
            now,
            logs_dir: logs_dir.to_path_buf(),
            max_file_bytes,
            day: String::new(),
            written: 0,
            suspended: false,
        };
        let day = day_of(&(capped.now)()).to_owned();
        capped.start_day(day);
        capped
    }

    /// Goes on to the file of `day`, counting what is already in it. What
    /// can't be read counts as empty: logging matters more than the cap.
    fn start_day(&mut self, day: String) {
        let name = format!("{LOG_FILE_PREFIX}.{day}.{LOG_FILE_SUFFIX}");
        (self.written, self.suspended) =
            length_and_suspended(&self.logs_dir.join(name)).unwrap_or_default();
        self.day = day;
    }
}

/// How long the log file `path` is, and whether it ends saying that logging is
/// suspended.
fn length_and_suspended(path: &Path) -> io::Result<(u64, bool)> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    let end = u64::try_from(SUSPENDED.len()).unwrap_or(u64::MAX);
    let mut last = Vec::new();
    file.seek(SeekFrom::Start(length.saturating_sub(end)))?;
    file.take(end).read_to_end(&mut last)?;
    Ok((length, last == SUSPENDED.as_bytes()))
}

impl<W: io::Write, N: Fn() -> String> io::Write for CappedFiles<W, N> {
    fn write(&mut self, record: &[u8]) -> io::Result<usize> {
        let now = (self.now)();
        let day = day_of(&now);
        if day > self.day.as_str() {
            self.start_day(day.to_owned());
        }
        if self.suspended {
            return Ok(record.len());
        }
        let length = u64::try_from(record.len()).unwrap_or(u64::MAX);
        let written = self.written.saturating_add(length);
        if written > self.max_file_bytes {
            self.suspended = true;
            self.files
                .write_all(format!("{now}{SUSPENDED}").as_bytes())?;
        } else {
            self.written = written;
            self.files.write_all(record)?;
        }
        Ok(record.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.files.flush()
    }
}

/// Keeps a warning that a client can cause over and over from filling the
/// logs (#191): it is logged at most once every
/// [`REPEATED_WARNING_INTERVAL`]. One per kind of warning, in a `static`, so
/// that a client can't start over with a new connection.
#[derive(Debug, Default)]
pub struct RepeatedWarning {
    /// When it was last logged, and how many were suppressed since.
    last: Mutex<Option<(Instant, u64)>>,
}

impl RepeatedWarning {
    /// A warning that was never logged.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            last: Mutex::new(None),
        }
    }

    /// Whether to log the warning now, at `now`: `Some` with how many were
    /// suppressed since it was last logged, or `None` to suppress this one.
    pub fn allow(&self, now: Instant) -> Option<u64> {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        match last.as_mut() {
            Some((logged, suppressed))
                if now.saturating_duration_since(*logged) < REPEATED_WARNING_INTERVAL =>
            {
                *suppressed = suppressed.saturating_add(1);
                None
            }
            _ => {
                let suppressed = last.map_or(0, |(_, suppressed)| suppressed);
                *last = Some((now, 0));
                Some(suppressed)
            }
        }
    }
}

/// Makes a subscriber that hands formatted records to a writer thread,
/// which writes them to `writer`, the global default.
fn install<W>(writer: W) -> LogGuard
where
    W: io::Write + Send + 'static,
{
    let (writer, guard) = NonBlockingBuilder::default()
        .lossy(true)
        .buffered_lines_limit(BUFFERED_LINES)
        .thread_name("keitora-log")
        .finish(writer);
    let installed = tracing_subscriber::fmt()
        .with_writer(writer)
        .with_max_level(MAX_LEVEL)
        .try_init();
    if let Err(error) = installed {
        print_error(&format!(
            "couldn't set up logging: {}",
            error_chain(error.as_ref())
        ));
    }
    LogGuard { _worker: guard }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// An empty folder for one test, in the system's temporary folder.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("keitora-service-unit-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("couldn't create the scratch folder");
        dir
    }

    #[test]
    fn daily_files_creates_the_folder_and_a_file_named_after_the_day() {
        let dir = scratch("daily-files");
        let logs = dir.join("missing").join("logs");

        let files = daily_files(&logs).expect("the log folder can be created");
        drop(files);

        let names: Vec<String> = fs::read_dir(&logs)
            .expect("the log folder exists")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let name = &names[0];
        // keitora.YYYY-MM-DD.log
        assert!(
            name.starts_with("keitora.") && name.ends_with(".log"),
            "{name}"
        );
        assert_eq!(name.len(), "keitora.2026-11-10.log".len(), "{name}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_files_fails_instead_of_panicking_when_the_folder_is_a_file() {
        let dir = scratch("logs-is-a-file");
        let logs = dir.join("logs");
        fs::write(&logs, b"not a folder").expect("couldn't plant the file");

        assert!(matches!(
            daily_files(&logs),
            Err(LogFilesError::CreateFolder(_))
        ));
        assert_eq!(
            fs::read(&logs).expect("the file is still there"),
            b"not a folder"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_files_beyond_the_limit_are_deleted() {
        let dir = scratch("retention");
        let logs = dir.join("logs");
        fs::create_dir_all(&logs).expect("couldn't create the log folder");
        for day in 1..=20 {
            fs::write(logs.join(format!("keitora.2020-01-{day:02}.log")), b"old\n")
                .expect("couldn't write an old file");
        }

        drop(daily_files(&logs).expect("the log folder is usable"));

        let count = fs::read_dir(&logs).expect("the log folder exists").count();
        assert_eq!(count, MAX_LOG_FILES);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_capped_log_resumes_the_next_day() {
        use std::cell::RefCell;
        use std::io::Write as _;

        const RECORD: &[u8] = b"123456789\n";
        let dir = scratch("resumes");
        // An earlier run left room for one record that day.
        fs::write(dir.join("keitora.2026-12-30.log"), [b'x'; 15]).expect("writes a log file");
        let now = RefCell::new("2026-12-28T23:59:59.9Z");
        let mut files = CappedFiles::new(Vec::new(), &dir, 25, || (*now.borrow()).to_owned());
        let mut log = |time: &'static str, records: usize| {
            now.replace(time);
            files.files.clear();
            for _ in 0..records {
                files
                    .write_all(RECORD)
                    .expect("a dropped record is no error");
            }
            String::from_utf8(files.files.clone()).expect("text")
        };
        let record = std::str::from_utf8(RECORD).expect("text");
        let full =
            |time: &str, records: usize| format!("{}{time}{SUSPENDED}", record.repeat(records));

        let late = "2026-12-28T23:59:59.9Z";
        assert_eq!(log(late, 5), full(late, 2));
        assert_eq!(log(late, 5), "", "said once");
        let next = "2026-12-29T00:00:00.0Z";
        assert_eq!(log(next, 2), record.repeat(2), "the next day");
        assert_eq!(
            log(late, 1),
            full(late, 0),
            "a clock set back opens no file"
        );
        let third = "2026-12-30T00:00:00.0Z";
        assert_eq!(log(third, 5), full(third, 1), "what is there counts");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_time_starts_with_the_day_of_the_file() {
        let day = day_of(&utc_now()).to_owned();
        assert_eq!(day.len(), "2026-11-10".len(), "{day}");
        assert!(
            day.bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'-'),
            "{day}"
        );
        assert_eq!(day_of(""), "");
    }
}
