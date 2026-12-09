// SPDX-License-Identifier: MIT OR Apache-2.0

//! The process monitor: ends the programs the session's blocklist blocks,
//! and records each block. ADR-0018 records its design.
//!
//! # What it enforces, and when
//!
//! The [`ServiceEngine`] publishes an immutable [`Enforcement`](crate::engine::Enforcement) whenever what
//! must be blocked changes: the session's blocklist during focus, paused or
//! not, and during a break when the blocklist sets `block_during_breaks`;
//! nothing otherwise. The monitor reads only that copy
//! ([`ServiceEngine::enforcement`]), never the engine's lock, the store or
//! the logs, so a client or a reader holding `keitora.db` can't delay a
//! termination (ADR-0017).
//!
//! Every [`POLL_INTERVAL`], on a thread of its own, it reads the copy, and
//! if something is blocked, looks at every running process once. A program
//! already running when focus starts is ended at the next scan, as is one
//! started later. A scan that panics is logged, and the next one runs as
//! usual, with its rules built again.
//!
//! # Which processes it ends (`keitora_core::app`, "What the service must do")
//!
//! For each process id (`K32EnumProcesses`), it:
//!
//! 1. opens the process with `PROCESS_QUERY_LIMITED_INFORMATION` and
//!    `SYNCHRONIZE` only, and keeps that handle until it is done with the
//!    process, so that its id can't be reused meanwhile;
//! 2. reads its token: the process must run in the [`Owner`]'s session and
//!    as the owner's SID, never as `SYSTEM`, `LOCAL SERVICE` or `NETWORK
//!    SERVICE` (#10);
//! 3. reads its image path from the kernel (`QueryFullProcessImageNameW`
//!    with flags 0), never from its memory; if that fails, it is left alone;
//! 4. if the path holds a `~` and is on a local drive (`GetDriveTypeW`;
//!    never a network drive or a UNC path), expands it with
//!    `GetLongPathNameW`, and asks the matcher about both forms: blocked if
//!    either is, protected if either is, and protected wins. If the
//!    expansion fails, only the short form is checked, and the first
//!    failure is logged, without the path;
//! 5. leaves it alone unless it is blocked, isn't a protected (PPL)
//!    process, hasn't exited, and the published copy is still the one the
//!    scan started with;
//! 6. opens it again, by the same id, with `PROCESS_TERMINATE` only, ends
//!    it, and queues a block record.
//!
//! Protected programs are `explorer.exe` and the `System32` list in the
//! Windows directory, read with `GetSystemWindowsDirectoryW` (if that fails,
//! nothing is blocked at all), and Keitora's own executables: the service's
//! module path and fixed file names next to it, never from a client, `HKCU`
//! or a manifest. The service's own process is never ended either.
//!
//! # Recording blocks
//!
//! Each ended process is queued, without waiting, on a bounded queue; a
//! thread of its own records it in the store as a block event (`kind` app,
//! `target` the app target's name, never a path) and publishes it as
//! `TargetBlocked`, with the time of the service's clock when it was ended.
//! A full queue drops the record and counts it, so the monitor never waits;
//! the store bounds how many events it keeps (`store::MAX_BLOCK_EVENTS`).
//!
//! # Logs
//!
//! Nothing here logs a program's name or path, or a blocklist. Each block is
//! logged at `DEBUG` without either.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use keitora_sys::security::Token;

use crate::engine::ServiceEngine;

mod recorder;
mod rules;
mod scan;

use self::recorder::Recorder;
use self::scan::Scanner;

/// How often the monitor looks at the running processes. A blocked program
/// is ended within about this long of starting, plus the time of a scan.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Whose processes the monitor may end (#10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// The user signed in at the active console session, looked up by the
    /// monitor itself on every scan (`WTSGetActiveConsoleSessionId` and
    /// `WTSQueryUserToken`, which only `LocalSystem` may call), as the
    /// installed service uses it. With no one signed in, nothing is ended.
    InteractiveUser,
    /// Only processes whose token user is `sid` (text form, as
    /// [`keitora_sys::security::current_process_sid`] returns it) and that
    /// run in Terminal Services session `session_id`.
    User {
        /// The SID, such as `S-1-5-21-…-1001`.
        sid: String,
        /// The session's id.
        session_id: u32,
    },
}

impl Owner {
    /// The current process's own user and session: what `--console` uses,
    /// as the service then runs as the interactive user.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Identity`] if the process's token can't be read.
    pub fn current_process() -> Result<Self, MonitorError> {
        let token = Token::of_current_process().map_err(MonitorError::Identity)?;
        Ok(Self::User {
            sid: token.user_sid().map_err(MonitorError::Identity)?,
            session_id: token.session_id().map_err(MonitorError::Identity)?,
        })
    }
}

/// Why the monitor couldn't start, or its owner couldn't be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MonitorError {
    /// The current process's user or session couldn't be read.
    #[error("couldn't read the current process's user and session")]
    Identity(#[source] std::io::Error),
    /// A thread of the monitor couldn't be started.
    #[error("couldn't start a thread of the process monitor")]
    Spawn(#[source] std::io::Error),
}

/// The running monitor: a thread that scans and ends processes, and one
/// that records blocks. See the [module documentation](self).
pub struct ProcessMonitor {
    /// Tells the scanning thread to stop.
    stop: Sender<()>,
    /// The scanning thread.
    scanner: JoinHandle<()>,
    /// The recording thread.
    recorder: Recorder,
}

impl fmt::Debug for ProcessMonitor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProcessMonitor").finish_non_exhaustive()
    }
}

impl ProcessMonitor {
    /// Starts watching processes, on a thread of its own, and enforcing
    /// what `engine` publishes on `owner`'s processes, until
    /// [`ProcessMonitor::shutdown`]. The first scan runs at once.
    ///
    /// # Errors
    ///
    /// [`MonitorError::Spawn`] if a thread can't be started; nothing runs
    /// then.
    pub fn start(engine: Arc<ServiceEngine>, owner: Owner) -> Result<Self, MonitorError> {
        let (records, recorder) =
            recorder::start(Arc::clone(&engine)).map_err(MonitorError::Spawn)?;
        let scanner = Scanner::new(engine, owner, records);
        let (stop, stopped) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("process monitor".to_owned())
            .spawn(move || scan_until_stopped(scanner, &stopped));
        match spawned {
            Ok(scanner) => {
                tracing::info!("the process monitor started");
                Ok(Self {
                    stop,
                    scanner,
                    recorder,
                })
            }
            Err(error) => {
                // The scanner, and with it the queue's sender, was dropped
                // with the closure, so the recorder ends.
                recorder.shutdown();
                Err(MonitorError::Spawn(error))
            }
        }
    }

    /// Stops watching and waits for its threads; nothing is ended after it
    /// returns. Blocks still waiting to be recorded are dropped, so this
    /// waits for one write to the store at most.
    pub fn shutdown(self) {
        // An error means the thread is gone already.
        let _ = self.stop.send(());
        if self.scanner.join().is_err() {
            tracing::error!("the process monitor's thread panicked");
        }
        self.recorder.shutdown();
        tracing::info!("the process monitor stopped");
    }
}

/// Scans every [`POLL_INTERVAL`] until `stop` receives a message or is
/// closed.
fn scan_until_stopped(mut scanner: Scanner, stop: &Receiver<()>) {
    let mut panicking = false;
    loop {
        if catch_unwind(AssertUnwindSafe(|| scanner.scan())).is_err() {
            scanner.forget_rules();
            if panicking {
                tracing::debug!("a scan of the process monitor panicked again");
            } else {
                tracing::error!(
                    "a scan of the process monitor panicked; the next one runs as usual"
                );
            }
            panicking = true;
        } else {
            panicking = false;
        }
        match stop.recv_timeout(POLL_INTERVAL) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_process_owner_is_its_own_user_and_session() {
        let token = Token::of_current_process().expect("the token");
        assert_eq!(
            Owner::current_process().expect("reads"),
            Owner::User {
                sid: token.user_sid().expect("a SID"),
                session_id: token.session_id().expect("a session"),
            }
        );
    }

    #[test]
    fn polls_every_half_second() {
        assert_eq!(POLL_INTERVAL, Duration::from_millis(500));
    }
}
