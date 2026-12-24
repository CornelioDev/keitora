// SPDX-License-Identifier: MIT OR Apache-2.0

//! Console mode, for development: the service runs in the foreground of a
//! terminal, with its files in `--data-dir` or else in
//! `%LOCALAPPDATA%\Keitora-dev` ([`crate::data_dir::console_data_dir`]), so
//! not in the installed service's `%ProgramData%\Keitora` unless
//! `--data-dir` names it (#190). If `%LOCALAPPDATA%\Keitora-dev` can't be
//! found, it runs with no data folder, as service mode does
//! when `%ProgramData%` can't be found: it logs why to stderr, keeps running
//! and never has an engine ([`crate::runtime::run`]).
//!
//! It stops cleanly, with exit code 0, when:
//!
//! - its standard input reaches its end (Ctrl+Z then Enter in a terminal, or
//!   a parent process closing the pipe), or can't be read;
//! - the user presses Ctrl+C or Ctrl+Break.
//!
//! It writes its browser policies under `HKEY_CURRENT_USER\Software\Keitora-dev`,
//! or the development root of `KEITORA_DEV_POLICY_ROOT`, never under
//! `HKEY_LOCAL_MACHINE` ([`PolicyRoot::from_dev_env`]), so no browser reads
//! them.
//!
//! Only builds with debug assertions have it ([`crate::cli`]).

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Sender};
use std::thread;

use crate::data_dir::{console_data_dir, logs_dir};
use crate::extension::ExtensionSettings;
use crate::monitor::{Owner, SystemTools};
use crate::policies::PolicyRoot;
use crate::runtime::{self, StopReason};
use crate::{error_chain, logging, print_error};

/// Runs the service in console mode until it is told to stop.
///
/// `data_dir` is the folder given with `--data-dir`, if any.
/// `dll_search_restricted` is what restricting the DLL search order to
/// `System32` returned at the start of `main`; if it failed, console mode
/// refuses to run, as service mode does, and writes nothing.
#[must_use]
pub fn run(data_dir: Option<PathBuf>, dll_search_restricted: io::Result<()>) -> ExitCode {
    if let Err(error) = dll_search_restricted {
        print_error(&format!(
            "couldn't restrict where DLLs are loaded from, so it won't run: {}",
            error_chain(&error)
        ));
        return ExitCode::FAILURE;
    }

    let data_dir = data_dir.map_or_else(console_data_dir, Ok);
    // Held until this function returns, which writes the last records.
    let _logs = match &data_dir {
        Ok(data_dir) => logging::init(&logs_dir(data_dir)),
        Err(error) => logging::init_without_files(error),
    };
    tracing::info!(
        "Keitora service {} starting in console mode",
        env!("CARGO_PKG_VERSION")
    );

    let (stop, stop_requests) = mpsc::channel();
    stop_when_stdin_closes(stop.clone());
    stop_on_stop_keys(stop);
    // Console mode runs as the interactive user, so it ends that user's own
    // processes, in its own session.
    let owner = match Owner::current_process() {
        Ok(owner) => Some(owner),
        Err(error) => {
            tracing::error!(
                "couldn't read its own user, so nothing will be blocked: {}",
                error_chain(&error)
            );
            None
        }
    };
    // The development settings of T-4.6 (which programs are the browsers,
    // the grace, the reports' expiry), read in debug builds only.
    let extension = ExtensionSettings::from_dev_env();
    // The development setting of T-5.6 (which programs are the system
    // tools), read in debug builds only.
    let system_tools = SystemTools::from_dev_env();
    // Never HKEY_LOCAL_MACHINE: HKEY_CURRENT_USER\Software\Keitora-dev, or
    // the development root, which no browser reads (T-5.1).
    let policies = PolicyRoot::from_dev_env();
    runtime::run_with_system_tools(
        &stop_requests,
        data_dir.ok().as_deref(),
        owner,
        &extension,
        &system_tools,
        &policies,
    );

    tracing::info!("stopped");
    ExitCode::SUCCESS
}

/// Sends [`StopReason::StdinClosed`] on `stop` when standard input reaches
/// its end or fails, from a thread of its own. What is read is discarded.
fn stop_when_stdin_closes(stop: Sender<StopReason>) {
    let spawned = thread::Builder::new()
        .name("stdin watcher".to_owned())
        .spawn(move || {
            // Returns at the end of the input, or on a read error.
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            let _ = stop.send(StopReason::StdinClosed);
        });
    if let Err(error) = spawned {
        tracing::warn!(
            "can't watch standard input, so closing it won't stop the service: {}",
            error_chain(&error)
        );
    }
}

/// Sends [`StopReason::Key`] on `stop` when the user presses Ctrl+C or
/// Ctrl+Break.
fn stop_on_stop_keys(stop: Sender<StopReason>) {
    let registered = keitora_sys::console::on_stop_key(move |key| {
        let _ = stop.send(StopReason::Key(key));
    });
    if let Err(error) = registered {
        tracing::warn!(
            "can't handle Ctrl+C and Ctrl+Break, so they will end the service at once: {}",
            error_chain(&error)
        );
    }
}
