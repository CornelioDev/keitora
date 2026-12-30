// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Keitora native messaging host. The browser starts it on behalf of the
//! Keitora extension, and it relays messages between the extension (over
//! stdin and stdout) and the Keitora service (over a named pipe).
//!
//! It handles input coming from the browser, so it never contains `unsafe`
//! code. A Win32 call it needs goes through a safe wrapper in `keitora-sys`,
//! the only crate allowed `unsafe` (ADR-0012).
//!
//! # What it does
//!
//! - It connects to the service once, at start, and checks who serves the
//!   pipe before writing anything to it, with the desktop app's rule
//!   (ADR-0021): a release build trusts only the installed service, a debug
//!   build a pipe of its own user ([`target`]).
//! - It forwards only `get_state`, `list_blocklists`, `get_blocklist`,
//!   `subscribe`, the extension's heartbeat, `report_extension` (T-4.6), and
//!   `add_site`, which adds one site to a blocklist (T-6.17), each decoded
//!   and re-encoded by `keitora-ipc`, and answers every other request with
//!   `not_permitted` ([`route`](keitora_nmh_lib::route)).
//! - It passes the service's frames to the browser unchanged, except those
//!   over the browser's 1 MiB limit ([`route`](keitora_nmh_lib::route)).
//!
//! It takes no options, and ignores the arguments the browser starts it
//! with (the extension's origin and `--parent-window=…`). It writes no
//! files; its few diagnostics go to stderr and never hold message contents.
//!
//! # Exit code
//!
//! 0 when the browser closes stdin between two messages; 1 when the service
//! can't be reached or isn't trusted, the pipe is lost, or the browser's
//! input is broken or declares a message longer than `keitora-ipc`'s
//! `MAX_FRAME_LEN`.

#![forbid(unsafe_code)]

mod bridge;
mod target;

use std::process::ExitCode;

use crate::target::Target;

fn main() -> ExitCode {
    let target = Target::from_environment();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build();
    let outcome = match runtime {
        Ok(runtime) => runtime.block_on(bridge::run(&target)),
        Err(_) => Err(bridge::Failure::Start),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("keitora-nmh: {failure}");
            ExitCode::FAILURE
        }
    }
}
