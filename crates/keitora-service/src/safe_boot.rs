// SPDX-License-Identifier: MIT OR Apache-2.0

//! Safe Mode (#297, ADR-0037): Windows starts there only the services named
//! under its `SafeBoot` keys, and getting there needs no administrator. So
//! that a strict session still blocks programs in Safe Mode, Keitora's service
//! is named for both kinds, with and without networking.
//!
//! The MSI writes the same two keys (`installer/keitora.wxs`) and removes them
//! when Keitora is uninstalled. In service mode, the service sets them again at
//! every start, as it does its configuration in the Service Control Manager
//! ([`crate::recovery`]). `--console` never does.

use crate::policies::{PolicyError, PolicyRoot, string_value};

/// The service's key for each kind of Safe Mode, under the root. They end with
/// the service's name ([`crate::service::SERVICE_NAME`]).
const SAFE_BOOT_KEYS: [&str; 2] = [
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\Keitora",
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\Keitora",
];

/// The default value of each key: what it names is a service, not a driver.
const KIND: &str = "Service";

/// Sets both keys' default value under `root`. Doing it again changes nothing.
///
/// # Errors
///
/// [`PolicyError::Registry`] if a key couldn't be written. The other one still
/// is, if it can.
pub fn register(root: &PolicyRoot) -> Result<(), PolicyError> {
    let [minimal, network] = SAFE_BOOT_KEYS.map(|key| {
        root.create(key)?
            .set("", &string_value(KIND))
            .map_err(|source| PolicyError::Registry {
                action: "set",
                key: key.to_owned(),
                source,
            })
    });
    minimal.and(network)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::SERVICE_NAME;

    #[test]
    fn the_keys_name_the_service() {
        for key in SAFE_BOOT_KEYS {
            assert_eq!(key.rsplit('\\').next(), Some(SERVICE_NAME));
        }
    }
}
