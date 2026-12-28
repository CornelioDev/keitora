// SPDX-License-Identifier: MIT OR Apache-2.0

//! The keys that make Windows start the service in Safe Mode too, and how to
//! read them. T-6.9 wrote it, for its own tests and T-5.5's install cycle.

use keitora_sys::registry::{Access, Hive, Key, REG_SZ};

/// The service's key for each kind of Safe Mode, under the root.
pub(crate) const SAFE_BOOT_KEYS: [&str; 2] = [
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\Keitora",
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\Keitora",
];

/// What the default value of each says: the name is a service's.
pub(crate) const SAFE_BOOT_KIND: &str = "Service";

/// The default value, a `REG_SZ`, of `subkey`; `None` without the key or the
/// value.
pub(crate) fn default_text(hive: Hive, subkey: &str) -> Option<String> {
    let value = Key::open(hive, subkey, Access::Read)
        .expect("opens a key")?
        .query("")
        .expect("reads its default value")?;
    assert_eq!(value.kind, REG_SZ, "{subkey}");
    let units: Vec<u16> = value
        .data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    let text = String::from_utf16(&units).expect("UTF-16");
    Some(text.trim_end_matches('\0').to_owned())
}
