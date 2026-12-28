// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.9, second part: the MSI's tables. Test depth:
//! critical. `acceptance_t5_5_msi.rs` installs it for real.
//!
//! They are static: they need `KEITORA_TEST_MSI`, as `acceptance_t6_1_msi.rs`
//! explains, but no elevation, and install nothing. Without it they print why
//! they are skipped and pass. `cargo test -p keitora-service --test
//! acceptance_t6_9_msi -- --test-threads=1 --nocapture`.
//!
//! # Criteria covered
//!
//! - **F1 Safe Mode** (#297): `the_msi_writes_both_safe_mode_keys_and_removes_them`.
//! - **F3 The second check** (#298), by a copy of the service program inside
//!   the MSI, so that a missing installed one stops no repair or uninstall, as
//!   `SYSTEM`, right before the service is stopped, whenever a version is
//!   already installed:
//!   `it_checks_again_right_before_it_stops_the_service`,
//!   `it_checks_again_unless_nothing_was_installed`.

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
#[expect(dead_code, reason = "this file uses part of the folder helpers")]
mod folders;

#[path = "acceptance_t6_1/msi.rs"]
#[expect(dead_code, reason = "this file uses part of the MSI helpers")]
mod msi;

#[path = "acceptance_t6_9/safe_boot.rs"]
#[expect(dead_code, reason = "this file only names the keys")]
mod safe_boot;

use std::fs;

use msi::{Database, Row, evaluate, package, properties};
use safe_boot::{SAFE_BOOT_KEYS, SAFE_BOOT_KIND};

#[test]
fn the_msi_writes_both_safe_mode_keys_and_removes_them() {
    let Some(package) = package("the_msi_writes_both_safe_mode_keys_and_removes_them") else {
        return;
    };
    let database = &package.database;
    for key in SAFE_BOOT_KEYS {
        let rows: Vec<_> = database
            .rows("Registry")
            .iter()
            .filter(|row| row.text("Key").eq_ignore_ascii_case(key))
            .collect();
        let [row] = rows.as_slice() else {
            panic!("one value in {key}: {rows:?}");
        };
        assert_eq!(row.number("Root"), 2, "HKEY_LOCAL_MACHINE: {row:?}");
        assert_eq!(row.text("Name"), "", "the default value: {row:?}");
        assert_eq!(row.text("Value"), SAFE_BOOT_KIND, "a REG_SZ: {row:?}");
        let component = database.row("Component", "Component", row.text("Component_"));
        let attributes = component.number("Attributes");
        // msidbComponentAttributes64bit, and Permanent, which would leave it.
        assert_eq!(attributes & (256 | 16), 256, "{component:?}");
    }
}

/// The custom action that checks again.
fn check(database: &Database) -> &Row {
    let found: Vec<_> = database
        .rows("CustomAction")
        .iter()
        .filter(|row| row.text("Target").trim() == "--check-uninstall")
        .collect();
    let [action] = found.as_slice() else {
        panic!("one custom action runs --check-uninstall: {found:?}");
    };
    action
}

#[test]
fn it_checks_again_right_before_it_stops_the_service() {
    let Some(package) = package("it_checks_again_right_before_it_stops_the_service") else {
        return;
    };
    let database = &package.database;
    let action = check(database);
    // A program inside the MSI, deferred, as SYSTEM, and nothing else: its exit
    // code counts, it is waited for, and it isn't only for a rollback or a
    // commit.
    assert_eq!(action.number("Type"), 2 | 0x400 | 0x800, "{action:?}");
    // The helpers read a stream as its size.
    let shipped = fs::metadata(package.files.join("keitora-service.exe"))
        .expect("the service program")
        .len();
    assert_eq!(
        database
            .row("Binary", "Name", action.text("Source"))
            .text("Data"),
        shipped.to_string(),
        "it is the service program that the MSI installs"
    );

    let at = database.sequence(action.text("Action"));
    let stop = database.sequence("StopServices");
    assert!(database.sequence("InstallInitialize") < at && at < stop);
    let between: Vec<_> = database
        .rows("InstallExecuteSequence")
        .iter()
        .filter(|row| (at..stop).contains(&row.number("Sequence")))
        .map(|row| row.text("Action"))
        .collect();
    assert_eq!(between, [action.text("Action")], "nothing in between");
}

#[test]
fn it_checks_again_unless_nothing_was_installed() {
    let Some(package) = package("it_checks_again_unless_nothing_was_installed") else {
        return;
    };
    let database = &package.database;
    let action = check(database).text("Action");
    for (scenario, runs) in [
        ("uninstall", true),
        ("repair", true),
        // The old version's own removal, in an upgrade.
        ("replaced", true),
        ("install", false),
        // The new version: the old one's removal checks.
        ("upgrade", false),
    ] {
        assert_eq!(database.holds(scenario, action), runs, "{scenario}");
    }
    let modify = properties(&[("Installed", "2026/12/28 10:00:00"), ("ADDLOCAL", "ALL")]);
    let condition = database
        .row("InstallExecuteSequence", "Action", action)
        .text("Condition");
    assert_eq!(
        evaluate(&package.msi, &[modify], &[condition]),
        [[true]],
        "modify"
    );
    for row in database.rows("Upgrade") {
        // msidbUpgradeAttributesIgnoreRemoveFailure.
        assert_eq!(
            row.number("Attributes") & 4,
            0,
            "an old version that refuses to go stops the upgrade: {row:?}"
        );
    }
}
