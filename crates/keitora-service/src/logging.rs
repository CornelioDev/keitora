// SPDX-License-Identifier: MIT OR Apache-2.0

//! Logging: `tracing` records written to daily files in
//! `<data dir>\logs`, which is `%ProgramData%\Keitora\logs` in service mode.
//!
//! - A file is named after its day, in UTC: `keitora.2026-11-10.log`. A new
//!   file starts at midnight UTC; starting again on the same day appends to
//!   that day's file, and an earlier day's file is never written to again.
//! - At most [`MAX_LOG_FILES`] files are kept: when a new one is opened, the
//!   oldest ones are deleted, so the folder can't grow without limit.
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

use std::path::Path;
use std::{fs, io};

use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::{NonBlockingBuilder, WorkerGuard};
use tracing_appender::rolling::{InitError, RollingFileAppender, Rotation};

use crate::{error_chain, print_error};

/// How every log file's name starts.
pub const LOG_FILE_PREFIX: &str = "keitora";

/// How every log file's name ends, after a dot.
pub const LOG_FILE_SUFFIX: &str = "log";

/// How many daily log files are kept, today's included: two weeks.
pub const MAX_LOG_FILES: usize = 14;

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

/// The writer of daily log files in `logs_dir`, which it creates if needed,
/// with its parents. It opens today's file, and deletes the oldest files
/// beyond [`MAX_LOG_FILES`].
///
/// # Errors
///
/// Returns a [`LogFilesError`] if the folder can't be created or today's
/// file can't be opened.
pub fn daily_files(logs_dir: &Path) -> Result<RollingFileAppender, LogFilesError> {
    // Created here, not left to `build`, which looks for old files to delete
    // before it creates the folder, and prints an error on stderr when it
    // isn't there yet.
    fs::create_dir_all(logs_dir).map_err(LogFilesError::CreateFolder)?;
    // `build` returns an error where `tracing_appender::rolling::daily`
    // would panic.
    RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(logs_dir)
        .map_err(LogFilesError::OpenFile)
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
}
