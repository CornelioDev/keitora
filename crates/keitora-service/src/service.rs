// SPDX-License-Identifier: MIT OR Apache-2.0

//! Service mode: the binary started with no arguments, by the Service
//! Control Manager (SCM), through the `windows-service` crate.
//!
//! [`run`] hands the calling thread to the SCM's dispatcher. Outside the SCM,
//! from a terminal for example, connecting fails at once and [`run`] returns
//! an error, having written nothing. Under the SCM, the service:
//!
//! 1. secures its data folder, `%ProgramData%\Keitora`
//!    ([`crate::data_dir::secure_data_dir`], T-5.3), before it writes
//!    anything there, then sets up logging in its `logs` folder
//!    ([`crate::logging`]). If the folder is refused, or can't be secured,
//!    it logs why on stderr only, never in that folder, and runs without its
//!    engine: every request is answered with an error;
//! 2. refuses to run if restricting the DLL search order to `System32`
//!    failed at the start of `main`: it logs why and reports itself stopped
//!    with an error, because a process running as `SYSTEM` must not load
//!    DLLs from folders a user could write to;
//! 3. reports itself running, accepting stop and shutdown requests;
//! 4. sets its own automatic start and restart after a failure in the SCM
//!    ([`crate::recovery`], T-5.2): if that fails, it logs what failed and
//!    runs all the same;
//! 5. runs [`crate::runtime`] until a stop or shutdown request arrives, then
//!    reports itself stopped.
//!
//! Console mode never changes the SCM's configuration.

use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::data_dir::{default_data_dir, logs_dir, secure_data_dir};
use crate::extension::ExtensionSettings;
use crate::monitor::Owner;
use crate::policies::PolicyRoot;
use crate::runtime::{self, StopReason};
use crate::{error_chain, logging, recovery};

/// The service's name in the SCM, which the installer registers it under.
pub const SERVICE_NAME: &str = "Keitora";

/// The exit code the service reports when it refuses to run, as a
/// service-specific error.
const REFUSED_TO_RUN: u32 = 1;

/// What restricting the DLL search order returned at the start of `main`.
/// The SCM calls [`service_main`] with no context of ours, so it is kept
/// here.
static DLL_SEARCH_RESTRICTED: OnceLock<io::Result<()>> = OnceLock::new();

// The entry point the SCM calls, `ffi_service_main`, which calls
// `service_main` with the service's arguments. The macro's expansion holds
// the one `unsafe` block of this crate's binary, written by `windows-service`
// to read those arguments; the lint that `#![forbid(unsafe_code)]` sets
// doesn't apply inside another crate's macro (ADR-0012).
define_windows_service!(ffi_service_main, service_main);

/// Hands the calling thread to the SCM, which runs the service on a thread
/// of its own, and returns when the service has stopped.
///
/// `dll_search_restricted` is what restricting the DLL search order to
/// `System32` returned at the start of `main`; if it failed, the service
/// refuses to run (see the [module documentation](self)).
///
/// # Errors
///
/// Returns the error of `StartServiceCtrlDispatcherW`, which fails at once
/// when the process wasn't started by the SCM.
pub fn run(dll_search_restricted: io::Result<()>) -> windows_service::Result<()> {
    // `run` is called once per process; were it called again, the first
    // result would stand.
    let _ = DLL_SEARCH_RESTRICTED.set(dll_search_restricted);
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
}

/// The service's main function, which the SCM calls on a thread of its own.
fn service_main(_arguments: Vec<OsString>) {
    // The arguments of a start request are ignored: whoever may start the
    // service doesn't get to configure it.
    // Secured before anything is written there, logs included: a folder it
    // refuses is left as it is, and the service runs without it.
    let data_dir: Result<PathBuf, Box<dyn Error>> = match default_data_dir() {
        Ok(data_dir) => match secure_data_dir(&data_dir) {
            Ok(()) => Ok(data_dir),
            Err(refused) => Err(refused.into()),
        },
        Err(error) => Err(error.into()),
    };
    // Held until this function returns, which writes the last records.
    let _logs = match &data_dir {
        Ok(data_dir) => logging::init(&logs_dir(data_dir)),
        Err(error) => logging::init_without_files(error.as_ref()),
    };
    tracing::info!(
        "Keitora service {} starting as a Windows service",
        env!("CARGO_PKG_VERSION")
    );
    match run_service(data_dir.ok().as_deref()) {
        Ok(()) => tracing::info!("stopped"),
        Err(error) => tracing::error!(
            "the Service Control Manager rejected a request: {}",
            error_chain(&error)
        ),
    }
}

/// Registers for the SCM's requests, runs the service with its files in
/// `data_dir`, and reports its state.
fn run_service(data_dir: Option<&Path>) -> windows_service::Result<()> {
    let (stop, stop_requests) = mpsc::channel();
    let status = service_control_handler::register(SERVICE_NAME, control_handler(stop))?;

    let refusal = match DLL_SEARCH_RESTRICTED.get() {
        Some(Ok(())) => None,
        Some(Err(error)) => Some(error_chain(error)),
        None => Some("the result was lost".to_owned()),
    };
    if let Some(reason) = refusal {
        tracing::error!("couldn't restrict where DLLs are loaded from, so it won't run: {reason}");
        status.set_service_status(service_status(
            ServiceState::Stopped,
            ServiceExitCode::ServiceSpecific(REFUSED_TO_RUN),
        ))?;
        return Ok(());
    }

    status.set_service_status(service_status(
        ServiceState::Running,
        ServiceExitCode::Win32(0),
    ))?;
    // After reporting itself running, so that a slow SCM can't make the
    // start time out; before the runtime, so that the restart actions are
    // in place before anything there can fail.
    assert_scm_config();
    // Installed, the service runs as `SYSTEM` and ends only the processes of
    // the user who started the session, in every Windows session of theirs.
    runtime::run(
        &stop_requests,
        data_dir,
        Some(Owner::InteractiveUser),
        &ExtensionSettings::default(),
        // Where the browsers read their machine policies (T-5.1).
        &PolicyRoot::local_machine(),
    );
    status.set_service_status(service_status(
        ServiceState::Stopped,
        ServiceExitCode::Win32(0),
    ))
}

/// Applies [`recovery::SCM_CONFIG`] to this service, and logs how it went.
/// A failure, or even a panic, is logged and changes nothing else: the
/// service never refuses to run because of it.
fn assert_scm_config() {
    match catch_unwind(|| recovery::apply_scm_config(SERVICE_NAME)) {
        Ok(Ok(())) => tracing::info!(
            "the service starts automatically and restarts after a failure (set in the Service \
             Control Manager)"
        ),
        Ok(Err(error)) => tracing::error!(
            "couldn't set the service's start or recovery in the Service Control Manager, so \
             it runs with what is set there: {}",
            error_chain(&error)
        ),
        Err(_) => tracing::error!(
            "setting the service's start and recovery in the Service Control Manager panicked; \
             it runs with what is set there"
        ),
    }
}

/// The handler of the SCM's requests: stop and shutdown send
/// [`StopReason::ServiceControl`] on `stop`.
fn control_handler(
    stop: Sender<StopReason>,
) -> impl Fn(ServiceControl) -> ServiceControlHandlerResult + Send + 'static {
    move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            // An error means the service is already stopping.
            let _ = stop.send(StopReason::ServiceControl);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }
}

/// The status to report in `state`, with `exit_code`. A running service
/// accepts stop and shutdown requests; in any other state it accepts none.
fn service_status(state: ServiceState, exit_code: ServiceExitCode) -> ServiceStatus {
    let controls_accepted = if state == ServiceState::Running {
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
    } else {
        ServiceControlAccept::empty()
    };
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted,
        exit_code,
        checkpoint: 0,
        wait_hint: Duration::ZERO,
        process_id: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_and_shutdown_requests_stop_the_service() {
        for control in [ServiceControl::Stop, ServiceControl::Shutdown] {
            let (stop, stop_requests) = mpsc::channel();
            let handler = control_handler(stop);
            assert!(matches!(
                handler(control),
                ServiceControlHandlerResult::NoError
            ));
            assert_eq!(stop_requests.try_recv(), Ok(StopReason::ServiceControl));
        }
    }

    #[test]
    fn other_requests_dont_stop_the_service() {
        let (stop, stop_requests) = mpsc::channel();
        let handler = control_handler(stop);
        assert!(matches!(
            handler(ServiceControl::Interrogate),
            ServiceControlHandlerResult::NoError
        ));
        assert!(matches!(
            handler(ServiceControl::Pause),
            ServiceControlHandlerResult::NotImplemented
        ));
        assert!(stop_requests.try_recv().is_err());
    }

    #[test]
    fn only_a_running_service_accepts_requests() {
        let running = service_status(ServiceState::Running, ServiceExitCode::Win32(0));
        assert_eq!(
            running.controls_accepted,
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        );
        let stopped = service_status(
            ServiceState::Stopped,
            ServiceExitCode::ServiceSpecific(REFUSED_TO_RUN),
        );
        assert!(stopped.controls_accepted.is_empty());
        assert_eq!(
            stopped.exit_code,
            ServiceExitCode::ServiceSpecific(REFUSED_TO_RUN)
        );
    }
}
