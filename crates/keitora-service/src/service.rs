// SPDX-License-Identifier: MIT OR Apache-2.0

//! Service mode: the binary started with no arguments, by the Service
//! Control Manager (SCM), through the `windows-service` crate.
//!
//! [`run`] hands the calling thread to the SCM's dispatcher. Outside the SCM,
//! from a terminal for example, connecting fails at once and [`run`] returns
//! an error, having written nothing. Under the SCM, the service:
//!
//! 1. refuses to run if restricting the DLL search order to `System32`
//!    failed at the start of `main`: it says why in Windows' event log and
//!    reports itself stopped with an error, because a process running as
//!    `SYSTEM` must not load DLLs from folders a user could write to. It does so
//!    first, as looking for its data folder already loads one;
//! 2. secures its data folder, `%ProgramData%\Keitora`
//!    ([`crate::data_dir::secure_data_dir`], T-5.3), before it writes
//!    anything there, then sets up logging in its `logs` folder
//!    ([`crate::logging`]). If the folder is refused, or can't be secured,
//!    it logs why on stderr, which a service doesn't show, and in Windows'
//!    event log (#285), never in that folder, and runs without its engine:
//!    every request is answered with an error;
//! 3. reports itself running. It always accepts a shutdown request, and a stop
//!    request unless a strict session is active (#298, ADR-0037): it reports
//!    what it accepts when such a session starts, ends or is restored, and
//!    until its engine has read the stored session it goes by the uninstall
//!    guard ([`crate::uninstall_guard`]) that an earlier run left;
//! 4. sets its own automatic start and restart after a failure in the SCM
//!    ([`crate::recovery`], T-5.2): if that fails, it logs what failed and
//!    runs all the same. The same goes for registering itself for Safe Mode
//!    ([`crate::safe_boot`], #297);
//! 5. runs [`crate::runtime`] until a stop or shutdown request arrives, then
//!    reports itself stopped.
//!
//! Console mode never changes the SCM's configuration nor registers for Safe
//! Mode. An administrator can still end the process, disable the service or
//! delete it: refusing a stop request is a deterrent, not a barrier.

use std::error::Error;
use std::ffi::OsString;
use std::io;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::Duration;

use windows_service::service::{
    ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{
    self, ServiceControlHandlerResult, ServiceStatusHandle,
};
use windows_service::{define_windows_service, service_dispatcher};

use crate::data_dir::{default_data_dir, logs_dir, secure_data_dir};
use crate::extension::ExtensionSettings;
use crate::monitor::Owner;
use crate::policies::PolicyRoot;
use crate::runtime::{self, StopReason};
use crate::stop_gate::StopGate;
use crate::uninstall_guard::UninstallGuard;
use crate::{error_chain, logging, print_error, recovery, report_event, safe_boot};

/// The service's name in the SCM, which the installer registers it under.
pub const SERVICE_NAME: &str = "Keitora";

/// The exit code the service reports when it refuses to run, as a
/// service-specific error.
const REFUSED_TO_RUN: u32 = 1;

/// `ERROR_SERVICE_CANNOT_ACCEPT_CTRL`: what the handler answers to a stop
/// request during a strict session.
const CANNOT_ACCEPT_CONTROL: u32 = 1061;

/// What answers the SCM's requests, once there is one (see
/// [`register_control_handler`]).
static CONTROL_HANDLER: Mutex<Option<ControlHandler>> = Mutex::new(None);

/// See [`CONTROL_HANDLER`].
type ControlHandler = Box<dyn Fn(ServiceControl) -> ServiceControlHandlerResult + Send>;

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
    if let Some(reason) = dll_search_refusal(DLL_SEARCH_RESTRICTED.get()) {
        if let Err(error) = refuse_to_run(&reason) {
            print_error(&error_chain(&error));
        }
        return;
    }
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
        Err(error) => {
            let text = format!(
                "Keitora's service runs, but it blocks nothing: {}",
                error_chain(error.as_ref())
            );
            // On a thread of its own, so that an event log that doesn't answer
            // can't keep the service from starting.
            let _ = thread::Builder::new()
                .name("event-log".to_owned())
                .spawn(move || report_event(&text));
            logging::init_without_files(error.as_ref())
        }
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

/// Why the service must not run, given what restricting the DLL search order
/// returned, or `None` if it may.
fn dll_search_refusal(restricted: Option<&io::Result<()>>) -> Option<String> {
    match restricted {
        Some(Ok(())) => None,
        Some(Err(error)) => Some(error_chain(error)),
        None => Some("the result was lost".to_owned()),
    }
}

/// Writes `reason` to the event log, and reports the service stopped with an
/// error. In that order, because the process ends once it has stopped.
fn refuse_to_run(reason: &str) -> windows_service::Result<()> {
    let status = register_control_handler(answer_control)?;
    let text = format!(
        "Keitora's service doesn't run, so it blocks nothing: couldn't restrict where DLLs are \
         loaded from: {reason}"
    );
    print_error(&text);
    report_event(&text);
    status.set_service_status(service_status(
        ServiceState::Stopped,
        ServiceExitCode::ServiceSpecific(REFUSED_TO_RUN),
    ))
}

/// Registers for the SCM's requests, runs the service with its files in
/// `data_dir`, and reports its state.
fn run_service(data_dir: Option<&Path>) -> windows_service::Result<()> {
    let status = register_control_handler(answer_control)?;

    // Where the browsers read their machine policies (T-5.1).
    let policies = PolicyRoot::local_machine();
    let gate = Arc::new(StopGate::new(
        UninstallGuard::new(policies.clone()),
        move |strict| status.set_service_status(running_status(strict)),
    ));
    let (stop, stop_requests) = mpsc::channel();
    let handler = control_handler(stop, {
        let gate = Arc::clone(&gate);
        move || gate.strict_session_active()
    });
    *CONTROL_HANDLER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(handler));
    status.set_service_status(running_status(gate.strict_session_active()))?;
    // After reporting itself running, so that a slow SCM can't make the
    // start time out; before the runtime, so that the restart actions are
    // in place before anything there can fail.
    assert_scm_config();
    register_for_safe_mode(&policies);
    // Installed, the service runs as `SYSTEM` and ends only the processes of
    // the user who started the session, in every Windows session of theirs.
    runtime::run_with_stop_gate(
        &stop_requests,
        data_dir,
        Some(Owner::InteractiveUser),
        &ExtensionSettings::default(),
        &policies,
        &gate,
    );
    gate.close();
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

/// Registers the service in `root`'s Safe Mode keys, and logs a failure, or even
/// a panic, which changes nothing else.
fn register_for_safe_mode(root: &PolicyRoot) {
    match catch_unwind(|| safe_boot::register(root)) {
        Ok(Ok(())) => tracing::info!("the service also starts in Safe Mode"),
        Ok(Err(error)) => tracing::error!(
            "couldn't register the service for Safe Mode, so it may not start there: {}",
            error_chain(&error)
        ),
        Err(_) => tracing::error!("registering the service for Safe Mode panicked"),
    }
}

/// Registers `handler` with the SCM as the service's handler.
///
/// It must hold no data, which a function doesn't: `windows-service` frees the
/// handler after any stop or shutdown request, whatever it answered, and calls
/// it again if another request comes. After a refused stop, a handler with data
/// would be used after it was freed. So what it needs is in
/// [`CONTROL_HANDLER`], and a handler with data doesn't compile.
fn register_control_handler<F>(handler: F) -> windows_service::Result<ServiceStatusHandle>
where
    F: Fn(ServiceControl) -> ServiceControlHandlerResult + Send + 'static,
{
    const { assert!(size_of::<F>() == 0, "the handler must hold no data") };
    service_control_handler::register(SERVICE_NAME, handler)
}

/// The handler registered with the SCM: it hands the request to
/// [`CONTROL_HANDLER`]. The SCM sends one request at a time.
fn answer_control(control: ServiceControl) -> ServiceControlHandlerResult {
    CONTROL_HANDLER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map_or(ServiceControlHandlerResult::NotImplemented, |handler| {
            handler(control)
        })
}

/// The handler of the SCM's requests: stop and shutdown send
/// [`StopReason::ServiceControl`] on `stop`.
///
/// It asks `strict_session_active` at each stop request, and refuses it if so
/// (#298). The SCM normally refuses it first, as the service reports what it
/// accepts ([`accepted_controls`]); this is for one that slips through before
/// that is up to date. A shutdown is never refused.
pub fn control_handler(
    stop: Sender<StopReason>,
    strict_session_active: impl Fn() -> bool + Send + 'static,
) -> impl Fn(ServiceControl) -> ServiceControlHandlerResult + Send + 'static {
    move |control| match control {
        ServiceControl::Stop if strict_session_active() => {
            tracing::warn!("refused a stop request: a strict session is active");
            ServiceControlHandlerResult::Other(CANNOT_ACCEPT_CONTROL)
        }
        ServiceControl::Stop | ServiceControl::Shutdown => {
            // An error means the service is already stopping.
            let _ = stop.send(StopReason::ServiceControl);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }
}

/// What a running service reports it accepts: a stop only if no strict session
/// is active (#298), and a shutdown always.
#[must_use]
pub fn accepted_controls(strict_session_active: bool) -> ServiceControlAccept {
    if strict_session_active {
        ServiceControlAccept::SHUTDOWN
    } else {
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
    }
}

/// The status of a running service.
fn running_status(strict_session_active: bool) -> ServiceStatus {
    ServiceStatus {
        controls_accepted: accepted_controls(strict_session_active),
        ..service_status(ServiceState::Running, ServiceExitCode::Win32(0))
    }
}

/// The status to report in `state`, with `exit_code`, accepting no request.
fn service_status(state: ServiceState, exit_code: ServiceExitCode) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: ServiceControlAccept::empty(),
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
    fn it_only_runs_if_the_dll_search_was_restricted() {
        assert_eq!(dll_search_refusal(Some(&Ok(()))), None);
        let failed = Err(io::Error::other("no such option"));
        assert_eq!(
            dll_search_refusal(Some(&failed)).as_deref(),
            Some("no such option")
        );
        assert!(dll_search_refusal(None).is_some());
    }

    #[test]
    fn stop_and_shutdown_requests_stop_the_service() {
        for control in [ServiceControl::Stop, ServiceControl::Shutdown] {
            let (stop, stop_requests) = mpsc::channel();
            let handler = control_handler(stop, || false);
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
        let handler = control_handler(stop, || false);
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
        for strict in [false, true] {
            let running = running_status(strict);
            assert_eq!(running.current_state, ServiceState::Running);
            assert_eq!(running.controls_accepted, accepted_controls(strict));
        }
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
