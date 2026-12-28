// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.10's desktop part (#225): "Launch at login" only
//! reads and writes the current user's `Run` entry, elevated or not. Test
//! depth: standard. The commands and the switch are T-3.13's.
//!
//! # The API these tests expect (crate `keitora_desktop_lib`)
//!
//! ```text
//! /// The app's real launch-at-login backend: the value `name` of
//! /// HKCU\Software\Microsoft\Windows\CurrentVersion\Run, which starts
//! /// `program` with LAUNCH_AT_LOGIN_ARG. It never reads nor writes HKLM.
//! pub struct UserRunEntry { … }
//! impl UserRunEntry {
//!     pub fn new(name: &str, program: &std::path::Path) -> Self;
//! }
//! impl LaunchAtLogin for UserRunEntry { … }
//! ```
//!
//! `configure` puts one behind the commands, named `Keitora` and with the
//! running program.
//!
//! # Criteria covered
//!
//! - **R1** On writes `"<exe>" --autostart` for this user; off deletes it:
//!   `turning_it_on_and_off_writes_and_deletes_this_user_s_entry`.
//! - **R2** Turned off in Task Manager it reads as off, and turning it on again
//!   works, as with the plugin:
//!   `an_entry_that_task_manager_turned_off_reads_as_off_until_turned_on_again`.
//! - **R3** An entry for every user (HKLM) isn't shown as this switch being on,
//!   nor deleted: `an_entry_for_every_user_is_neither_shown_nor_deleted`.
//! - **R4** The app's own switch, elevated, writes `Keitora` for this user only:
//!   `the_app_s_switch_writes_keitora_for_this_user_only_even_elevated`.
//!
//! # The real registry
//!
//! They use this user's real `Run` key, with value names of their own that
//! start no program and are deleted at the end, never `Keitora`. Only on CI,
//! whose computers are thrown away and whose process is elevated (`CI` is set),
//! does R4 use `Keitora`, and R3 write under `HKEY_LOCAL_MACHINE`; elsewhere R3
//! only reads an entry that is already there.

#![cfg(test)]

#[path = "acceptance_desktop/mock_app.rs"]
#[expect(dead_code, reason = "this file doesn't listen to the app's events")]
mod mock_app;

use std::path::Path;

use keitora_desktop_lib::{LaunchAtLogin as _, UserRunEntry};
use keitora_sys::registry::{Access, Hive, Key, REG_BINARY, REG_SZ, Value};
use keitora_sys::security::Token;
use mock_app::MockApp;
use serde_json::json;

/// What Windows starts at login.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// What the user turned off in Task Manager.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// A program that doesn't exist, in a folder with a space.
const PROGRAM: &str = r"C:\Program Files\Keitora test\never-there.exe";

fn on_ci() -> bool {
    std::env::var_os("CI").is_some()
}

/// The text of the value `name` of `hive`'s `Run` key, a `REG_SZ`.
fn run_value(hive: Hive, name: &str) -> Option<String> {
    let value = Key::open(hive, RUN, Access::Read)
        .expect("opens the Run key")?
        .query(name)
        .expect("reads the value")?;
    assert_eq!(value.kind, REG_SZ, "{name} is a REG_SZ");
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

/// A value name of a test's own. Its values are deleted when it is dropped.
struct Entry {
    name: String,
    hives: Vec<Hive>,
}

impl Entry {
    fn new(test: &str) -> Self {
        Self::named(format!("Keitora-test-t6-10-{}-{test}", std::process::id()))
    }

    fn named(name: String) -> Self {
        Self {
            name,
            hives: vec![Hive::CurrentUser],
        }
    }

    fn backend(&self) -> UserRunEntry {
        UserRunEntry::new(&self.name, Path::new(PROGRAM))
    }

    fn is_enabled(&self) -> bool {
        self.backend().is_enabled().expect("reads the switch")
    }

    fn set(&self, enabled: bool) {
        self.backend()
            .set_enabled(enabled)
            .expect("changes the switch");
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        for &hive in &self.hives {
            for key in [RUN, APPROVED] {
                if let Ok(Some(key)) = Key::open(hive, key, Access::ReadWrite) {
                    let _ = key.delete_value(&self.name);
                }
            }
        }
    }
}

#[test]
fn turning_it_on_and_off_writes_and_deletes_this_user_s_entry() {
    let entry = Entry::new("on-off");
    assert!(!entry.is_enabled(), "nothing is there yet");
    entry.set(false);
    // Twice: turning on what is on changes nothing.
    for _ in 0..2 {
        entry.set(true);
        assert!(entry.is_enabled());
        assert_eq!(
            run_value(Hive::CurrentUser, &entry.name),
            Some(format!("\"{PROGRAM}\" --autostart"))
        );
        assert_eq!(run_value(Hive::LocalMachine, &entry.name), None);
    }
    entry.set(false);
    assert!(!entry.is_enabled());
    assert_eq!(run_value(Hive::CurrentUser, &entry.name), None);
}

#[test]
fn an_entry_that_task_manager_turned_off_reads_as_off_until_turned_on_again() {
    let entry = Entry::new("task-manager");
    entry.set(true);
    // An odd first byte, then when it was turned off, as Task Manager writes.
    let turned_off = Value {
        kind: REG_BINARY,
        data: vec![3, 0, 0, 0, 0x80, 0x3E, 0xD5, 0xDE, 0xB1, 0x9D, 0xDC, 0x01],
    };
    Key::create(Hive::CurrentUser, APPROVED, Access::ReadWrite)
        .expect("opens Task Manager's key")
        .set(&entry.name, &turned_off)
        .expect("test setup: turns it off");

    assert!(!entry.is_enabled(), "Windows won't start it");
    entry.set(true);
    assert!(entry.is_enabled(), "the switch turns it on again");
}

#[test]
fn an_entry_for_every_user_is_neither_shown_nor_deleted() {
    if !on_ci() {
        // Read only: one that some other program has.
        let names = Key::open(Hive::LocalMachine, RUN, Access::Read)
            .expect("opens the machine's Run key")
            .map_or_else(Vec::new, |key| key.value_names().expect("lists it"));
        let user = Key::open(Hive::CurrentUser, RUN, Access::Read).expect("opens the user's");
        let Some(name) = names
            .into_iter()
            .filter_map(|name| name.into_string().ok())
            .find(|name| {
                !name.is_empty()
                    && user
                        .as_ref()
                        .is_none_or(|key| key.query(name).expect("reads").is_none())
            })
        else {
            eprintln!("skipped: no program starts for every user here (CI makes an entry)");
            return;
        };
        let other = UserRunEntry::new(&name, Path::new(PROGRAM));
        assert!(!other.is_enabled().expect("reads the switch"), "{name}");
        return;
    }

    let mut entry = Entry::new("every-user");
    entry.hives.push(Hive::LocalMachine);
    let command = format!("\"{PROGRAM}\" --autostart");
    let mut data: Vec<u8> = command.encode_utf16().flat_map(u16::to_le_bytes).collect();
    data.extend([0, 0]);
    let value = Value { kind: REG_SZ, data };
    Key::open(Hive::LocalMachine, RUN, Access::ReadWrite)
        .expect("CI must run these tests elevated")
        .expect("the machine's Run key exists")
        .set(&entry.name, &value)
        .expect("test setup: an entry for every user");

    assert!(!entry.is_enabled(), "it isn't this user's");
    entry.set(true);
    entry.set(false);
    assert!(!entry.is_enabled(), "this user's own entry is off");
    assert_eq!(
        run_value(Hive::LocalMachine, &entry.name),
        Some(command),
        "the entry for every user is an administrator's"
    );
}

#[test]
fn the_app_s_switch_writes_keitora_for_this_user_only_even_elevated() {
    if !on_ci() {
        eprintln!("skipped: only on CI, as it changes this user's real entry");
        return;
    }
    let owner = Token::of_current_process()
        .and_then(|token| token.default_owner_sid())
        .expect("reads this process's default owner");
    assert_eq!(owner, "S-1-5-32-544", "CI must run these tests elevated");
    for hive in [Hive::CurrentUser, Hive::LocalMachine] {
        assert_eq!(run_value(hive, "Keitora"), None, "test setup: {hive:?}");
    }
    let entry = Entry::named("Keitora".to_owned());
    let app = MockApp::without_service("t6-10-switch");
    let set = |enabled: bool| {
        app.invoke("set_launch_at_login", json!({ "enabled": enabled }))
            .expect("changes the switch");
        app.invoke("get_launch_at_login", json!({}))
            .expect("reads the switch")
    };

    assert_eq!(set(true), json!(true));
    let program = std::env::current_exe().expect("this program");
    assert_eq!(
        run_value(Hive::CurrentUser, "Keitora"),
        Some(format!("\"{}\" --autostart", program.display()))
    );
    assert_eq!(run_value(Hive::LocalMachine, "Keitora"), None);
    assert_eq!(set(false), json!(false));
    assert_eq!(run_value(Hive::CurrentUser, "Keitora"), None);
    drop(entry);
}
