// SPDX-License-Identifier: MIT OR Apache-2.0

//! Services: changing an installed service's configuration in the Service
//! Control Manager (SCM) where the `windows-service` crate can't change one
//! setting alone.

use std::io;
use std::ptr;

use windows_service::service::{Service, ServiceStartType};
use windows_sys::Win32::System::Services::{ChangeServiceConfigW, SERVICE_NO_CHANGE};

/// Sets the start type of `service` to `start_type`, and changes nothing
/// else about it, with `ChangeServiceConfigW`.
///
/// Every other setting of that call is passed as "no change":
/// `SERVICE_NO_CHANGE` for the service type and the error control, and a
/// null pointer for the binary path, the load ordering group, the tag, the
/// dependencies, the account, its password and the display name. That is
/// what [`Service::change_config`] can't do: it takes a whole `ServiceInfo`
/// and writes every one of them.
///
/// `service` must have been opened with `SERVICE_CHANGE_CONFIG` access.
///
/// # Errors
///
/// The Win32 error, from `GetLastError`, such as `ERROR_ACCESS_DENIED` when
/// `service` was opened without that access, or
/// `ERROR_SERVICE_MARKED_FOR_DELETE` when the service is being deleted.
pub fn change_service_start_type(
    service: &Service,
    start_type: ServiceStartType,
) -> io::Result<()> {
    // SAFETY: `service` is borrowed for the whole call, so its handle stays
    // open; every pointer argument is null, which `ChangeServiceConfigW`
    // documents as leaving that setting unchanged, and the tag pointer is
    // null too, so nothing is written back.
    let changed = unsafe {
        ChangeServiceConfigW(
            service.raw_handle(),
            SERVICE_NO_CHANGE,
            start_type.to_raw(),
            SERVICE_NO_CHANGE,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
        )
    };
    if changed == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use windows_service::service::ServiceAccess;
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    use super::*;

    /// `ERROR_ACCESS_DENIED`.
    const ERROR_ACCESS_DENIED: i32 = 5;

    #[test]
    fn a_service_opened_without_change_access_is_left_as_it_is() {
        // Any user may connect and query a service's status; the handle has
        // no right to change it, so this test changes nothing even when it
        // runs elevated. The event log already starts automatically, so
        // even a call that went through would leave it as it is.
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .expect("connects to the SCM");
        let service = manager
            .open_service("EventLog", ServiceAccess::QUERY_STATUS)
            .expect("opens the event log's service");
        let error = change_service_start_type(&service, ServiceStartType::AutoStart)
            .expect_err("the handle can't change the configuration");
        assert_eq!(error.raw_os_error(), Some(ERROR_ACCESS_DENIED), "{error}");
    }
}
