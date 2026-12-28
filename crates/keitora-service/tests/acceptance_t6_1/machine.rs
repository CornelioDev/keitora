// SPDX-License-Identifier: MIT OR Apache-2.0

//! The computer a test installs the MSI on, for real: whether it may, the
//! installed service, where things go, and running something as `SYSTEM`.
//! T-6.1 wrote it; T-5.5 uses it too.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use keitora_service::error_chain;
use keitora_service::service::SERVICE_NAME;
use keitora_sys::registry::{Access, Hive, Key};
use windows_service::service::{Service, ServiceAccess, ServiceState};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::folders::{is_elevated, system_tool};
use crate::msi::{INSTALL_ENV, Package, install_requested, package};

/// How long the SCM and the service may take to settle.
pub(crate) const SETTLE: Duration = Duration::from_secs(60);

/// `ERROR_SERVICE_DOES_NOT_EXIST`.
const NO_SUCH_SERVICE: i32 = 1060;

/// The package, if the environment asks to install it here; `None`, after
/// printing why, if not. Fails, before anything is changed, without
/// elevation or where Keitora is or was installed.
pub(crate) fn package_to_install(test: &str) -> Option<&'static Package> {
    if !install_requested() {
        eprintln!("skipped {test}: {INSTALL_ENV} isn't 1 (only on a disposable computer)");
        return None;
    }
    assert!(
        is_elevated(),
        "{INSTALL_ENV}=1 needs an elevated process, to install an MSI"
    );
    let package = package(test).expect("an MSI, or the call fails");
    assert!(
        service().is_none()
            && !data_dir().exists()
            && !program_dir().exists()
            && !machine_key_exists(r"SOFTWARE\Keitora"),
        "Keitora is or was installed on this computer: run this only on a disposable one"
    );
    Some(package)
}

/// The folder in the environment variable `variable`.
pub(crate) fn folder(variable: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(variable).unwrap_or_else(|| panic!("{variable} is set")))
}

pub(crate) fn data_dir() -> PathBuf {
    folder("ProgramData").join("Keitora")
}

pub(crate) fn program_dir() -> PathBuf {
    folder("ProgramW6432").join("Keitora")
}

pub(crate) fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < SETTLE, "{what}, {SETTLE:?} later");
        thread::sleep(Duration::from_millis(200));
    }
}

/// The installed service; `None` if there is none.
pub(crate) fn service() -> Option<Service> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .expect("connects to the SCM");
    let access = ServiceAccess::QUERY_CONFIG
        | ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP;
    match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => Some(service),
        Err(windows_service::Error::Winapi(error))
            if error.raw_os_error() == Some(NO_SUCH_SERVICE) =>
        {
            None
        }
        Err(error) => panic!("opens the service: {}", error_chain(&error)),
    }
}

pub(crate) fn state(service: &Service) -> ServiceState {
    service
        .query_status()
        .expect("reads the service's status")
        .current_state
}

/// Whether `subkey` of `HKEY_LOCAL_MACHINE` exists, in the 64-bit view.
pub(crate) fn machine_key_exists(subkey: &str) -> bool {
    Key::open(Hive::LocalMachine, subkey, Access::Read)
        .expect("opens a machine key")
        .is_some()
}

/// Runs `command` as `SYSTEM`, in the scheduled task `task`, until it
/// creates the file `answer`, for at most [`SETTLE`].
pub(crate) fn run_as_system(task: &str, command: &str, answer: &Path) {
    let schtasks = |args: &[&str]| {
        Command::new(system_tool("schtasks.exe"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("runs schtasks")
    };
    let created = schtasks(&[
        "/Create", "/F", "/TN", task, "/RU", "SYSTEM", "/SC", "ONCE", "/ST", "00:00", "/TR",
        command,
    ]);
    assert!(created.status.success(), "test setup: {created:?}");
    let started = schtasks(&["/Run", "/TN", task]);
    let start = Instant::now();
    while !answer.is_file() && start.elapsed() < SETTLE {
        thread::sleep(Duration::from_millis(200));
    }
    let _ = schtasks(&["/Delete", "/F", "/TN", task]);
    assert!(started.status.success(), "test setup: {started:?}");
}
