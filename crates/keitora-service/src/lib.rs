// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Keitora Windows service, the single source of truth for sessions and
//! blocklists. It persists state, serves the desktop app and the native
//! messaging host over a named pipe, and blocks applications
//! (`docs/architecture.md`).
//!
//! The `keitora-service` binary is a thin entry point: it parses its command
//! line with [`cli`] and runs one of two modes, which share [`runtime`],
//! or one of the short tasks of the installer ([`setup`]):
//!
//! - [`service`]: started by the Service Control Manager (SCM), as installed;
//! - [`console`]: in the foreground of a terminal, for development builds only.
//!
//! The service keeps its files in a data folder ([`data_dir`]) and logs to
//! daily files inside it ([`logging`]); its database, `keitora.db`, is
//! there too ([`store`]). Time comes from [`clock::SystemClock`]. The
//! [`engine`] runs sessions on `keitora-core`'s pomodoro engine and keeps
//! them in the store, clients reach it over the named pipe served by
//! [`pipe`], and the [`monitor`] ends the programs its session blocks.
//! The browser extension's heartbeat ([`extension`]) tells which browsers
//! have an active extension; the monitor treats one that hasn't, during a
//! session that blocks a website, as a blocked app. While the session's
//! blocklist has a website, the service also sets browser policies that
//! close the ways around the extension ([`policies`]), and during a strict one
//! it tells the uninstaller to refuse ([`uninstall_guard`]) and refuses to be
//! stopped ([`service`]). In service mode, at every start, it sets its own
//! automatic start and restart after a failure in the SCM ([`recovery`]) and
//! registers itself for Safe Mode ([`safe_boot`]).
//!
//! This crate contains no `unsafe` code: Win32 calls go through the safe
//! wrappers of `keitora-sys` (ADR-0012).

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};

pub mod apps;
pub mod cli;
pub mod clock;
pub mod console;
pub mod data_dir;
pub mod engine;
pub mod extension;
pub mod logging;
pub mod monitor;
pub mod pipe;
pub mod policies;
pub mod recovery;
pub mod runtime;
pub mod safe_boot;
pub mod service;
pub mod setup;
mod stop_gate;
pub mod store;
pub mod uninstall_guard;

/// The executable's name, which starts every message it prints on stderr.
pub const PROGRAM_NAME: &str = "keitora-service";

/// `error` followed by each of its sources, joined by `": "`.
///
/// Many errors keep the detail in their source, such as the Win32 error
/// behind an "IO error in winapi call"; printing only `error` would lose it.
/// A source whose message already ends the text, because the error before it
/// prints it too, isn't repeated.
#[must_use]
pub fn error_chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.ends_with(&cause_text) {
            // Writing to a `String` can't fail.
            let _ = write!(text, ": {cause_text}");
        }
        source = cause.source();
    }
    text
}

/// Prints `message` on stderr, as one line that starts with
/// [`PROGRAM_NAME`].
///
/// Unlike `eprintln!`, this never panics: if stderr is closed or missing,
/// as it is in a service, the message is dropped.
pub fn print_error(message: &str) {
    let _ = writeln!(io::stderr().lock(), "{PROGRAM_NAME}: {message}");
}

/// Writes `message` as an error to Windows' log `Application`, with the source
/// [`service::SERVICE_NAME`], for what an administrator must know when nothing
/// else shows it. A failure is only printed on stderr: it never changes what
/// the caller does.
pub(crate) fn report_event(message: &str) {
    if let Err(error) = keitora_sys::event_log::report_error(service::SERVICE_NAME, message) {
        print_error(&format!(
            "couldn't write to the event log: {}",
            error_chain(&error)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, thiserror::Error)]
    #[error("outer")]
    struct Outer(#[source] io::Error);

    #[derive(Debug, thiserror::Error)]
    #[error("outer: {0}")]
    struct OuterThatPrintsItsSource(#[source] io::Error);

    #[test]
    fn error_chain_lists_every_source() {
        let error = Outer(io::Error::other("inner"));
        assert_eq!(error_chain(&error), "outer: inner");
        assert_eq!(error_chain(&io::Error::other("alone")), "alone");
    }

    #[test]
    fn error_chain_doesnt_repeat_a_source_the_error_already_prints() {
        let error = OuterThatPrintsItsSource(io::Error::other("inner"));
        assert_eq!(error_chain(&error), "outer: inner");
    }
}
