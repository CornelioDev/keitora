// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.2: service recovery actions (restart on
//! failure) and automatic start. Test depth: critical.
//!
//! There is no installer yet (T-6.1's MSI will register the service and set
//! the same values), so the service asserts its own configuration in the
//! Service Control Manager (SCM) at every start in service mode, in
//! `service_main`, before the runtime runs; never under `--console`.
//! A panic while starting the engine or the monitor, which recovery would
//! turn into a restart loop (#192), is tested in
//! `acceptance_t5_2_panics.rs`.
//!
//! # The configuration
//!
//! - Start type Automatic (`SERVICE_AUTO_START`), delayed auto-start off.
//! - Failure actions: restart after 1 s, then after 5 s, then after 30 s.
//!   The SCM repeats the last action for every later failure, so the list
//!   has exactly these three. The failure count is reset after a day
//!   (86 400 s) without failures. No reboot message and no command: any
//!   earlier ones are removed.
//! - Failure actions on non-crash failures enabled: a stop that reports a
//!   non-zero exit code counts as a failure too.
//! - Nothing else about the service changes: binary path, account, display
//!   name, dependencies, error control, description stay as installed.
//!
//! If applying fails, the service logs what failed and keeps running: it
//! never refuses to run because of this.
//!
//! # The API these tests expect
//!
//! A public module `keitora_service::recovery` with:
//!
//! - `ScmConfig` (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`), with public
//!   fields:
//!   - `start_type: windows_service::service::ServiceStartType`;
//!   - `delayed_auto_start: bool`;
//!   - `restart_delays: &'static [std::time::Duration]`, one restart action
//!     per delay, in order;
//!   - `failure_reset_period: std::time::Duration`;
//!   - `failure_actions_on_non_crash_failures: bool`.
//! - `SCM_CONFIG: ScmConfig`, the configuration above.
//! - `apply_scm_config(service_name: &str) -> Result<(), E>`, where `E`
//!   implements `std::error::Error` (`ScmConfigError` is a suggested name;
//!   the tests don't name it). It applies `SCM_CONFIG` to the installed
//!   service `service_name` and changes nothing else. The error says what
//!   failed and keeps the Windows error as its source, so that
//!   `keitora_service::error_chain` shows its code. It never panics.
//!
//! Service mode calls `apply_scm_config(SERVICE_NAME)`
//! (`keitora_service::service::SERVICE_NAME`, `"Keitora"`).
//!
//! # Administrator rights
//!
//! The tests that change a service create a throwaway one, with a unique
//! name (`KeitoraTestT52-<process id>-<n>`), that is never started, and
//! delete it when they end, failing or not. Creating a service needs an
//! elevated process. Without one they print why and pass, unless the `CI`
//! environment variable is set: GitHub's Windows runner is elevated, so
//! there a non-elevated run fails instead.
//!
//! # Criteria covered
//!
//! - **C1 The configuration** is a public value with the values above:
//!   `the_desired_configuration_starts_automatically_and_restarts_after_1_5_then_30_seconds`.
//! - **C2 Automatic start and restart on failure**, set on a service
//!   installed for manual start with no failure actions:
//!   `applying_sets_automatic_start_and_the_restart_actions`.
//! - **C3 Delayed auto-start off**, on a service installed with it on:
//!   `applying_turns_delayed_auto_start_off`.
//! - **C4 Earlier failure actions replaced**, their reboot message and
//!   command removed:
//!   `applying_replaces_earlier_failure_actions_and_removes_their_reboot_message_and_command`.
//! - **C5 Nothing else changes**:
//!   `applying_changes_nothing_else_about_the_service`.
//! - **C6 At every start**: applying again puts back what was changed
//!   since, and applying twice is harmless:
//!   `applying_again_puts_back_what_was_changed_since`.
//! - **C7 Failures are reported, never a panic**:
//!   `applying_to_a_service_that_does_not_exist_fails_with_the_windows_error`,
//!   `applying_with_a_service_name_windows_cannot_take_fails_without_panicking`.
//! - **C8 Never under `--console`**: a console run leaves the `Keitora`
//!   service's configuration as it was:
//!   `e2e::console_mode_never_changes_the_keitora_service_configuration`.
//!
//! # Not covered by automated tests
//!
//! - That service mode applies the configuration at every start, and keeps
//!   running when applying fails: only a service the SCM starts runs
//!   `service_main`, and starting the real binary as `SYSTEM` would serve
//!   `\\.\pipe\keitora` and write the machine's browser policies.
//! - That the SCM restarts the installed `Keitora` service when it is
//!   killed: an elevated manual check for the maintainer.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

use std::ffi::OsString;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use keitora_service::error_chain;
use keitora_service::recovery::{SCM_CONFIG, ScmConfig, apply_scm_config};
use keitora_sys::registry::{Access, Hive, Key, REG_DWORD, Value};
use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceConfig, ServiceDependency,
    ServiceErrorControl, ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo,
    ServiceStartType, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

/// `ERROR_ACCESS_DENIED`.
const ERROR_ACCESS_DENIED: i32 = 5;

/// `ERROR_SERVICE_DOES_NOT_EXIST`.
const ERROR_SERVICE_DOES_NOT_EXIST: i32 = 1060;

/// What the tests open a throwaway service with: enough to read and change
/// its configuration, to set restart actions (which need `START`, though it
/// is never started), and to delete it.
const THROWAWAY_ACCESS: ServiceAccess = ServiceAccess::QUERY_CONFIG
    .union(ServiceAccess::CHANGE_CONFIG)
    .union(ServiceAccess::START)
    .union(ServiceAccess::DELETE);

/// The description a throwaway service is given, which applying must keep.
const DESCRIPTION: &str = "Created by Keitora's acceptance tests (T-5.2); safe to delete.";

/// The restart actions the service sets, written out.
fn expected_actions() -> Vec<ServiceAction> {
    [1, 5, 30]
        .into_iter()
        .map(|seconds| ServiceAction {
            action_type: ServiceActionType::Restart,
            delay: Duration::from_secs(seconds),
        })
        .collect()
}

/// The SCM, opened to create services; `None`, after printing why, when
/// this process isn't elevated and the `CI` variable isn't set.
fn scm_for_creating(test: &str) -> Option<ServiceManager> {
    match ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    ) {
        Ok(manager) => Some(manager),
        Err(error) => {
            let denied = matches!(
                &error,
                windows_service::Error::Winapi(source)
                    if source.raw_os_error() == Some(ERROR_ACCESS_DENIED)
            );
            if denied && std::env::var_os("CI").is_none() {
                eprintln!(
                    "skipped {test}: creating a throwaway service needs an elevated prompt (CI \
                     runs it elevated)"
                );
                return None;
            }
            panic!(
                "couldn't open the Service Control Manager to create a service: {}; CI must run \
                 these tests elevated",
                error_chain(&error)
            );
        }
    }
}

/// A service created for one test, never started, deleted when dropped.
struct Throwaway {
    name: String,
    info: ServiceInfo,
    service: Service,
}

impl Drop for Throwaway {
    fn drop(&mut self) {
        if let Err(error) = self.service.delete() {
            eprintln!(
                "couldn't delete the throwaway service {}: {}; delete it with `sc.exe delete {}`",
                self.name,
                error_chain(&error),
                self.name
            );
        }
    }
}

impl Throwaway {
    /// Creates a service with a unique name, for `start_type`, with a
    /// distinctive binary path, account, display name, dependency, error
    /// control and description, and no failure actions.
    fn create(manager: &ServiceManager, start_type: ServiceStartType) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("KeitoraTestT52-{}-{n}", std::process::id());
        Self::create_named(manager, &name, start_type)
    }

    /// Like [`Throwaway::create`], named `name`.
    fn create_named(manager: &ServiceManager, name: &str, start_type: ServiceStartType) -> Self {
        let info = ServiceInfo {
            name: OsString::from(name),
            display_name: OsString::from(format!("{name} (Keitora acceptance test)")),
            service_type: ServiceType::OWN_PROCESS,
            start_type,
            error_control: ServiceErrorControl::Ignore,
            executable_path: std::env::current_exe().expect("this test binary's path"),
            launch_arguments: vec![OsString::from("--zq-t5-2-never-started")],
            dependencies: vec![ServiceDependency::Service(OsString::from("RpcSs"))],
            account_name: Some(OsString::from(r"NT AUTHORITY\LocalService")),
            account_password: None,
        };
        let service = manager
            .create_service(&info, THROWAWAY_ACCESS)
            .unwrap_or_else(|error| {
                panic!(
                    "test setup: couldn't create the service {name}: {}",
                    error_chain(&error)
                )
            });
        let throwaway = Self {
            name: name.to_owned(),
            info,
            service,
        };
        throwaway
            .service
            .set_description(DESCRIPTION)
            .expect("test setup: sets the description");
        throwaway
    }

    /// Applies the service's configuration to this service.
    fn apply(&self) {
        apply_scm_config(&self.name).unwrap_or_else(|error| {
            panic!(
                "applying the configuration to {} failed: {}",
                self.name,
                error_chain(&error)
            )
        });
    }

    fn config(&self) -> ServiceConfig {
        self.service
            .query_config()
            .expect("reads the service's configuration")
    }

    fn failure_actions(&self) -> ServiceFailureActions {
        self.service
            .get_failure_actions()
            .expect("reads the service's failure actions")
    }

    fn on_non_crash_failures(&self) -> bool {
        self.service
            .get_failure_actions_on_non_crash_failures()
            .expect("reads the service's failure actions flag")
    }

    /// The value `name` of the service's registry key, where the SCM keeps
    /// what `windows-service` can't read back (delayed auto-start, the
    /// description).
    fn registry_value(&self, name: &str) -> Option<Value> {
        let subkey = format!(r"SYSTEM\CurrentControlSet\Services\{}", self.name);
        Key::open(Hive::LocalMachine, &subkey, Access::Read)
            .expect("opens the service's registry key")
            .expect("the service has a registry key")
            .query(name)
            .expect("reads a value of the service's registry key")
    }

    /// Whether delayed auto-start is on: `DelayedAutostart` is a
    /// `REG_DWORD` 1, and absent or 0 when off.
    fn delayed_auto_start(&self) -> bool {
        match self.registry_value("DelayedAutostart") {
            None => false,
            Some(Value { kind, data }) if kind == REG_DWORD => match data.as_slice() {
                [0, 0, 0, 0] => false,
                [1, 0, 0, 0] => true,
                other => panic!("DelayedAutostart holds {other:?}"),
            },
            Some(other) => panic!("DelayedAutostart isn't a REG_DWORD: {other:?}"),
        }
    }

    /// Fails the test unless the service has exactly the configuration
    /// T-5.2 sets, written out rather than read from `SCM_CONFIG`.
    fn assert_configured(&self, what: &str) {
        assert_eq!(
            self.config().start_type,
            ServiceStartType::AutoStart,
            "{what}: start type"
        );
        assert!(!self.delayed_auto_start(), "{what}: delayed auto-start");
        let actions = self.failure_actions();
        assert_eq!(
            actions.actions,
            Some(expected_actions()),
            "{what}: restart after 1 s, 5 s, then 30 s for every later failure"
        );
        assert_eq!(
            actions.reset_period,
            ServiceFailureResetPeriod::After(Duration::from_secs(86_400)),
            "{what}: failure count reset after a day"
        );
        assert!(
            actions.reboot_msg.as_ref().is_none_or(|msg| msg.is_empty()),
            "{what}: no reboot message, found {:?}",
            actions.reboot_msg
        );
        assert!(
            actions.command.as_ref().is_none_or(|cmd| cmd.is_empty()),
            "{what}: no command, found {:?}",
            actions.command
        );
        assert!(
            self.on_non_crash_failures(),
            "{what}: a stop with a non-zero exit code counts as a failure"
        );
    }
}

// ---------------------------------------------------------------------------
// C1: the configuration
// ---------------------------------------------------------------------------

#[test]
fn the_desired_configuration_starts_automatically_and_restarts_after_1_5_then_30_seconds() {
    let expected = ScmConfig {
        start_type: ServiceStartType::AutoStart,
        delayed_auto_start: false,
        restart_delays: &[
            Duration::from_secs(1),
            Duration::from_secs(5),
            Duration::from_secs(30),
        ],
        failure_reset_period: Duration::from_secs(86_400),
        failure_actions_on_non_crash_failures: true,
    };
    assert_eq!(SCM_CONFIG, expected);
}

// ---------------------------------------------------------------------------
// C2 to C6: applying it to a throwaway service
// ---------------------------------------------------------------------------

#[test]
fn applying_sets_automatic_start_and_the_restart_actions() {
    let Some(manager) = scm_for_creating("applying_sets_automatic_start_and_the_restart_actions")
    else {
        return;
    };
    let service = Throwaway::create(&manager, ServiceStartType::OnDemand);
    assert!(
        service
            .failure_actions()
            .actions
            .is_none_or(|actions| actions.is_empty()),
        "test setup: a new service has no failure actions"
    );
    assert!(!service.on_non_crash_failures(), "test setup: flag off");

    service.apply();

    service.assert_configured("after applying");
}

#[test]
fn applying_turns_delayed_auto_start_off() {
    let Some(manager) = scm_for_creating("applying_turns_delayed_auto_start_off") else {
        return;
    };
    let service = Throwaway::create(&manager, ServiceStartType::AutoStart);
    service
        .service
        .set_delayed_auto_start(true)
        .expect("test setup: turns delayed auto-start on");
    assert!(service.delayed_auto_start(), "test setup: delayed is on");

    service.apply();

    assert!(
        !service.delayed_auto_start(),
        "a delayed start would leave the computer unprotected for minutes after it boots"
    );
    service.assert_configured("after applying");
}

#[test]
fn applying_replaces_earlier_failure_actions_and_removes_their_reboot_message_and_command() {
    let Some(manager) = scm_for_creating(
        "applying_replaces_earlier_failure_actions_and_removes_their_reboot_message_and_command",
    ) else {
        return;
    };
    let service = Throwaway::create(&manager, ServiceStartType::OnDemand);
    service
        .service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(60)),
            reboot_msg: Some(OsString::from("zq-t5-2 reboot message")),
            command: Some(OsString::from(r"C:\Windows\System32\cmd.exe /c exit 0")),
            actions: Some(vec![
                ServiceAction {
                    action_type: ServiceActionType::RunCommand,
                    delay: Duration::from_secs(2),
                },
                ServiceAction {
                    action_type: ServiceActionType::None,
                    delay: Duration::ZERO,
                },
                ServiceAction {
                    action_type: ServiceActionType::RunCommand,
                    delay: Duration::from_secs(120),
                },
                ServiceAction {
                    action_type: ServiceActionType::None,
                    delay: Duration::ZERO,
                },
            ]),
        })
        .expect("test setup: sets earlier failure actions");
    let earlier = service.failure_actions();
    assert_eq!(
        earlier.reboot_msg.as_deref(),
        Some(OsString::from("zq-t5-2 reboot message").as_os_str()),
        "test setup: the reboot message is set"
    );

    service.apply();

    service.assert_configured("after applying over earlier failure actions");
}

#[test]
fn applying_changes_nothing_else_about_the_service() {
    let Some(manager) = scm_for_creating("applying_changes_nothing_else_about_the_service") else {
        return;
    };
    let service = Throwaway::create(&manager, ServiceStartType::OnDemand);
    let before = service.config();
    let description = service.registry_value("Description");
    assert!(description.is_some(), "test setup: a description is set");
    assert_eq!(
        before.display_name, service.info.display_name,
        "test setup: the display name reads back"
    );

    service.apply();

    let mut expected = before;
    expected.start_type = ServiceStartType::AutoStart;
    assert_eq!(
        service.config(),
        expected,
        "only the start type changes: binary path, account, display name, dependencies, error \
         control and service type stay as installed"
    );
    assert_eq!(
        service.registry_value("Description"),
        description,
        "the description stays as installed"
    );
}

#[test]
fn applying_again_puts_back_what_was_changed_since() {
    let Some(manager) = scm_for_creating("applying_again_puts_back_what_was_changed_since") else {
        return;
    };
    let service = Throwaway::create(&manager, ServiceStartType::OnDemand);
    service.apply();
    service.apply();
    service.assert_configured("after applying twice");

    // Someone with administrator rights changes it while the service runs.
    let mut manual = service.info.clone();
    manual.start_type = ServiceStartType::OnDemand;
    service
        .service
        .change_config(&manual)
        .expect("test setup: sets manual start");
    service
        .service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::Never,
            reboot_msg: None,
            command: None,
            actions: Some(Vec::new()),
        })
        .expect("test setup: removes the failure actions");
    service
        .service
        .set_failure_actions_on_non_crash_failures(false)
        .expect("test setup: turns the flag off");
    assert_eq!(
        service.config().start_type,
        ServiceStartType::OnDemand,
        "test setup: manual start"
    );

    // The next start applies it again.
    service.apply();

    service.assert_configured("after the next start");
}

// ---------------------------------------------------------------------------
// C7: failures
// ---------------------------------------------------------------------------

#[test]
fn applying_to_a_service_that_does_not_exist_fails_with_the_windows_error() {
    let name = format!("KeitoraTestT52-missing-{}", std::process::id());
    let error = apply_scm_config(&name).expect_err("there is no such service to configure");
    let text = error_chain(&error);
    assert!(
        text.contains(&format!("os error {ERROR_SERVICE_DOES_NOT_EXIST}")),
        "the log must say what failed, with Windows' error: {text}"
    );
}

#[test]
fn applying_with_a_service_name_windows_cannot_take_fails_without_panicking() {
    for name in ["", "Keitora\0Other"] {
        let result =
            std::panic::catch_unwind(|| apply_scm_config(name).map_err(|e| error_chain(&e)));
        match result {
            Ok(Err(text)) => assert!(!text.is_empty(), "{name:?}: an empty error"),
            Ok(Ok(())) => panic!("{name:?}: applying to no valid service succeeded"),
            Err(_) => panic!("{name:?}: applying panicked; it must return an error"),
        }
    }
}

// ---------------------------------------------------------------------------
// C8: never under --console
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
mod e2e {
    use std::time::Duration;

    use keitora_service::service::SERVICE_NAME;
    use windows_service::service::{ServiceAccess, ServiceStartType};

    use super::{ERROR_SERVICE_DOES_NOT_EXIST, Throwaway, scm_for_creating};
    use crate::harness::{self, ConsoleService, Sandbox, WAIT};

    /// A console run on a computer where a `Keitora` service is installed
    /// (here, a throwaway one with that name, created only when none
    /// exists) leaves its configuration exactly as it was.
    #[test]
    fn console_mode_never_changes_the_keitora_service_configuration() {
        let test = "console_mode_never_changes_the_keitora_service_configuration";
        let Some(manager) = scm_for_creating(test) else {
            return;
        };
        match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error() == Some(ERROR_SERVICE_DOES_NOT_EXIST) => {}
            Ok(_) => {
                eprintln!(
                    "skipped {test}: a {SERVICE_NAME} service is installed, and this test only \
                     creates its own"
                );
                return;
            }
            Err(error) => panic!(
                "couldn't check for a {SERVICE_NAME} service: {}",
                keitora_service::error_chain(&error)
            ),
        }
        let _one = harness::one_at_a_time();
        let service = Throwaway::create_named(&manager, SERVICE_NAME, ServiceStartType::OnDemand);
        let config = service.config();
        let actions = service.failure_actions();
        let on_non_crash = service.on_non_crash_failures();

        let sandbox = Sandbox::new("acceptance_t5_2", "console");
        harness::block_on(async {
            let console = ConsoleService::start(&sandbox).await;
            harness::wait_for_engine(WAIT).await;
            // A few ticks, in case it applied it later than at its start.
            tokio::time::sleep(Duration::from_secs(2)).await;
            console.stop();
        });

        assert_eq!(service.config(), config, "start type and the rest");
        assert_eq!(service.failure_actions(), actions, "failure actions");
        assert_eq!(service.on_non_crash_failures(), on_non_crash, "flag");
        assert!(!service.delayed_auto_start(), "delayed auto-start");
    }
}
