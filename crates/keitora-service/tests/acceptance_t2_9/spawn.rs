// SPDX-License-Identifier: MIT OR Apache-2.0

//! Starting a dummy program that the service may end before `spawn`
//! returns (#202).
//!
//! `CreateProcess` creates the process and its first thread, registers it
//! with Windows and only then lets that thread run. A service that ends
//! blocked programs as soon as they appear can end the new process in
//! between; `CreateProcess` then fails with `STATUS_PROCESS_IS_TERMINATING`,
//! which Windows reports as `ERROR_ACCESS_DENIED` (os error 5), and no
//! `Child` is returned. The program was ended at once: closed in time, and
//! never left running. Retrying would start a second copy, which the
//! service would end and record again.
//!
//! T-2.9's harness (`harness.rs`, next to this file) includes it with
//! `#[path = "spawn.rs"] mod spawn;`, and another test file with
//! `#[path = "acceptance_t2_9/spawn.rs"] mod spawn;`. It is under
//! `tests/acceptance_t2_9/`, so only the QA engineer changes it.

use std::io;
use std::process::{Child, Command};
use std::time::Instant;

/// `ERROR_ACCESS_DENIED`.
const ERROR_ACCESS_DENIED: i32 = 5;

/// A dummy program as started by [`start`]; killed when dropped if it
/// still runs.
#[derive(Debug)]
pub(crate) enum Started {
    /// It was created and runs, or ran.
    Running(Child),
    /// It was ended while Windows was still creating it: `spawn` failed with
    /// this `ERROR_ACCESS_DENIED`.
    EndedWhileStarting(io::Error),
}

impl Drop for Started {
    fn drop(&mut self) {
        if let Self::Running(child) = self {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Started {
    /// How it ended, or `None` while it still runs.
    pub(crate) fn ended(&mut self) -> Option<String> {
        match self {
            Self::Running(child) => child
                .try_wait()
                .expect("couldn't check the dummy")
                .map(|status| status.to_string()),
            Self::EndedWhileStarting(error) => Some(format!(
                "ended while Windows was still starting it, so spawn failed: {error}"
            )),
        }
    }

    /// Ends it, as the test itself; fails the test if it never ran.
    pub(crate) fn end(&mut self) {
        match self {
            Self::Running(child) => child.kill().expect("the test ends its own dummy"),
            Self::EndedWhileStarting(error) => {
                panic!("the test can't end a dummy that never ran ({error})")
            }
        }
    }
}

/// Whether `error` is `ERROR_ACCESS_DENIED`.
fn is_access_denied(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_ACCESS_DENIED)
        || error.kind() == io::ErrorKind::PermissionDenied
}

/// Runs `command` once, and returns what it started and the instant `spawn`
/// returned. `ERROR_ACCESS_DENIED` means the program was ended while it was
/// being started ([`Started::EndedWhileStarting`]); any other error fails
/// the test with `couldn't start <what>: <error>`.
pub(crate) fn start(command: &mut Command, what: &str) -> (Started, Instant) {
    let started = match command.spawn() {
        Ok(child) => Started::Running(child),
        Err(error) if is_access_denied(&error) => Started::EndedWhileStarting(error),
        Err(error) => panic!("couldn't start {what}: {error}"),
    };
    (started, Instant::now())
}
