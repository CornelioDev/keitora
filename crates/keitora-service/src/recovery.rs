// SPDX-License-Identifier: MIT OR Apache-2.0

//! The service's own configuration in the Service Control Manager (SCM):
//! automatic start, and restart after a failure (T-5.2, ADR-0031).
//!
//! Service mode applies [`SCM_CONFIG`] to itself at every start, before the
//! runtime runs, with [`apply_scm_config`]; console mode never does. So
//! whatever installed the service, and whatever an administrator changed
//! since, the next start puts back:
//!
//! - start type Automatic, not delayed, so that the service starts as
//!   early as possible at boot;
//! - a restart 1 s after the first failure, 5 s after the second and 30 s
//!   after every later one, the count reset after a day without failures,
//!   with no reboot message and no command;
//! - failure actions on non-crash failures too: a stop that reports a
//!   non-zero exit code restarts the service like a crash.
//!
//! Nothing else about the service changes: binary path, account, display
//! name, dependencies, error control and description stay as installed. A
//! failure is the caller's to log; the service never refuses to run because
//! of it.

use std::fmt;
use std::time::Duration;

use windows_service::service::{
    Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceStartType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

/// How the service is configured in the SCM.
///
/// `'a` is the lifetime of the restart delays: `'static` for
/// [`SCM_CONFIG`], and shorter for a configuration written out in a
/// function, whose `&[Duration::from_secs(1), …]` is a temporary that Rust
/// doesn't promote to `'static`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScmConfig<'a> {
    /// When the SCM starts the service.
    pub start_type: ServiceStartType,
    /// Whether an automatic start waits until the other automatic services
    /// have started, plus a delay.
    pub delayed_auto_start: bool,
    /// One restart action per delay, in order: the first failure restarts
    /// the service after the first delay, and so on. The SCM repeats the
    /// last one for every later failure.
    pub restart_delays: &'a [Duration],
    /// How long without a failure before the SCM counts failures from the
    /// first action again.
    pub failure_reset_period: Duration,
    /// Whether a stop that reports a non-zero exit code counts as a failure,
    /// as a crash does.
    pub failure_actions_on_non_crash_failures: bool,
}

/// The configuration the service applies to itself at every start (see the
/// [module documentation](self)).
pub const SCM_CONFIG: ScmConfig<'static> = ScmConfig {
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

/// One setting [`apply_scm_config`] changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    /// The start type.
    StartType,
    /// Delayed auto-start.
    DelayedAutoStart,
    /// The failure actions: restarts, reset period, reboot message and
    /// command.
    FailureActions,
    /// Failure actions on non-crash failures.
    NonCrashFailures,
}

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::StartType => "the start type",
            Self::DelayedAutoStart => "delayed auto-start",
            Self::FailureActions => "the failure actions",
            Self::NonCrashFailures => "failure actions on non-crash failures",
        })
    }
}

/// Why [`apply_scm_config`] couldn't apply the whole configuration. Each
/// keeps the `windows-service` error, and with it the Windows error, as its
/// source.
#[derive(Debug, thiserror::Error)]
pub enum ScmConfigError {
    /// The SCM couldn't be reached.
    #[error("couldn't connect to the Service Control Manager")]
    Connect(#[source] windows_service::Error),
    /// The service couldn't be opened, as when it isn't installed: nothing
    /// was changed.
    #[error("couldn't open the service {name:?} to configure it")]
    Open {
        /// The service's name.
        name: String,
        /// Why.
        #[source]
        source: windows_service::Error,
    },
    /// Some settings couldn't be changed; every other one was.
    #[error("couldn't set {} of the service", list(failed))]
    Settings {
        /// The settings that weren't changed, in the order they were tried.
        failed: Vec<Setting>,
        /// Why the first of them wasn't.
        #[source]
        source: windows_service::Error,
    },
}

/// `settings` as one phrase: `a`, `a and b`, `a, b and c`.
fn list(settings: &[Setting]) -> String {
    let mut text = String::new();
    let last = settings.len().saturating_sub(1);
    for (index, setting) in settings.iter().enumerate() {
        if index > 0 {
            text.push_str(if index == last { " and " } else { ", " });
        }
        text.push_str(&setting.to_string());
    }
    text
}

/// Applies [`SCM_CONFIG`] to the installed service `service_name`, and
/// changes nothing else about it.
///
/// It tries every setting even when one fails, so that a failure changes as
/// little as possible: the start type first, then delayed auto-start (which
/// counts only for an automatic start), the failure actions and the
/// non-crash flag. It needs to change the service's configuration and to
/// start it (which restart actions require), as `SYSTEM` or an
/// Administrator can. It never panics.
///
/// # Errors
///
/// [`ScmConfigError::Connect`] or [`ScmConfigError::Open`] if nothing could
/// be changed, as when no such service is installed or `service_name` holds
/// a NUL, and [`ScmConfigError::Settings`] naming the settings that couldn't
/// be changed.
pub fn apply_scm_config(service_name: &str) -> Result<(), ScmConfigError> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .map_err(ScmConfigError::Connect)?;
    let service = manager
        .open_service(
            service_name,
            ServiceAccess::CHANGE_CONFIG | ServiceAccess::START,
        )
        .map_err(|source| ScmConfigError::Open {
            name: service_name.to_owned(),
            source,
        })?;
    apply_to(&service, &SCM_CONFIG)
}

/// Applies `config` to `service`, trying every setting.
fn apply_to(service: &Service, config: &ScmConfig<'_>) -> Result<(), ScmConfigError> {
    let attempts = [
        (
            Setting::StartType,
            keitora_sys::services::change_service_start_type(service, config.start_type)
                .map_err(windows_service::Error::Winapi),
        ),
        (
            Setting::DelayedAutoStart,
            service.set_delayed_auto_start(config.delayed_auto_start),
        ),
        (
            Setting::FailureActions,
            service.update_failure_actions(failure_actions(config)),
        ),
        (
            Setting::NonCrashFailures,
            service.set_failure_actions_on_non_crash_failures(
                config.failure_actions_on_non_crash_failures,
            ),
        ),
    ];
    let mut failed = Vec::new();
    let mut first = None;
    for (setting, result) in attempts {
        if let Err(error) = result {
            failed.push(setting);
            first.get_or_insert(error);
        }
    }
    match first {
        None => Ok(()),
        Some(source) => Err(ScmConfigError::Settings { failed, source }),
    }
}

/// The failure actions of `config`: a restart after each of its delays,
/// and an empty reboot message and command, which remove any earlier ones
/// (`None` would leave them unchanged).
fn failure_actions(config: &ScmConfig<'_>) -> ServiceFailureActions {
    ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(config.failure_reset_period),
        reboot_msg: Some(String::new().into()),
        command: Some(String::new().into()),
        actions: Some(
            config
                .restart_delays
                .iter()
                .map(|&delay| ServiceAction {
                    action_type: ServiceActionType::Restart,
                    delay,
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    #[test]
    fn the_failure_actions_restart_after_each_delay_and_clear_the_rest() {
        let actions = failure_actions(&SCM_CONFIG);
        let delays: Vec<u64> = actions
            .actions
            .expect("actions are set")
            .iter()
            .map(|action| {
                assert_eq!(action.action_type, ServiceActionType::Restart);
                action.delay.as_secs()
            })
            .collect();
        assert_eq!(delays, vec![1, 5, 30]);
        assert_eq!(
            actions.reset_period,
            ServiceFailureResetPeriod::After(Duration::from_secs(86_400))
        );
        assert_eq!(actions.reboot_msg, Some("".into()), "empty removes it");
        assert_eq!(actions.command, Some("".into()), "empty removes it");
    }

    #[test]
    fn failed_settings_read_as_a_list() {
        assert_eq!(list(&[]), "");
        assert_eq!(list(&[Setting::StartType]), "the start type");
        assert_eq!(
            list(&[Setting::StartType, Setting::NonCrashFailures]),
            "the start type and failure actions on non-crash failures"
        );
        let error = ScmConfigError::Settings {
            failed: vec![
                Setting::StartType,
                Setting::DelayedAutoStart,
                Setting::FailureActions,
            ],
            source: windows_service::Error::Winapi(std::io::Error::from_raw_os_error(5)),
        };
        assert_eq!(
            error.to_string(),
            "couldn't set the start type, delayed auto-start and the failure actions of the \
             service"
        );
        assert!(error.source().is_some(), "the Windows error is kept");
        assert!(
            crate::error_chain(&error).contains("os error 5"),
            "{}",
            crate::error_chain(&error)
        );
    }

    #[test]
    fn a_service_opened_without_change_access_fails_every_setting() {
        // Any user may query a service's status; the handle has no right to
        // change it, so this changes nothing even when it runs elevated.
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .expect("connects to the SCM");
        let service = manager
            .open_service("EventLog", ServiceAccess::QUERY_STATUS)
            .expect("opens the event log's service");
        match apply_to(&service, &SCM_CONFIG) {
            Err(ScmConfigError::Settings { failed, .. }) => assert_eq!(
                failed,
                vec![
                    Setting::StartType,
                    Setting::DelayedAutoStart,
                    Setting::FailureActions,
                    Setting::NonCrashFailures,
                ],
                "every setting is tried"
            ),
            other => panic!("expected every setting to fail: {other:?}"),
        }
    }
}
