// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.1: browser policies applied by the service.
//! Test depth: critical.
//!
//! While what the active session blocks includes a website, the service
//! sets policies that close the ways around the extension (incognito,
//! InPrivate, Brave's private and Tor windows, guest windows, new profiles,
//! developer tools, user-level native messaging hosts, Edge's reload in IE mode;
//! #238, #266, #269, #274), and puts back what it changed when that stops. It
//! keeps the extension on the force-install list of each browser for good.
//!
//! # What these tests expect
//!
//! A public module `keitora_service::policies` with:
//!
//! - `PolicyRoot`: where the policies are written (`Debug`, `Clone`,
//!   `PartialEq`, `Eq`).
//!   - `PolicyRoot::local_machine()`: `HKEY_LOCAL_MACHINE`, the installed
//!     service's root.
//!   - `PolicyRoot::current_user(subkey: &str) -> Result<PolicyRoot,
//!     PolicyError>`: `HKEY_CURRENT_USER\<subkey>`; an empty subkey, or one
//!     that starts with a backslash, is an error (it would be
//!     `HKEY_CURRENT_USER` itself, whose `SOFTWARE\Policies` the browsers
//!     read).
//!   - `PolicyRoot::console(dev_root: Option<&str>) -> PolicyRoot`: the
//!     root of `--console`, given the value of `KEITORA_DEV_POLICY_ROOT`:
//!     `HKEY_CURRENT_USER\<dev_root>` for a valid one, and
//!     `HKEY_CURRENT_USER\Software\Keitora-dev` ([`CONSOLE_POLICY_ROOT`])
//!     with none or an invalid one (ignored with a warning, like the other
//!     development settings).
//!   - `PolicyRoot::from_dev_env() -> PolicyRoot`: what `--console` uses:
//!     `console` of the environment variable in builds with debug
//!     assertions, `console(None)` in release builds.
//! - `DEV_POLICY_ROOT_ENV: &str = "KEITORA_DEV_POLICY_ROOT"` and
//!   `CONSOLE_POLICY_ROOT: &str = r"Software\Keitora-dev"`.
//! - `RECORD_KEY: &str = r"SOFTWARE\Keitora\BrowserPolicies"`: the key,
//!   under the root, where the service records what it changed.
//! - `BrowserPolicies` (`Debug`): `BrowserPolicies::new(root: PolicyRoot)`,
//!   with, each taking `&self` and returning `Result<(), PolicyError>`:
//!   - `apply()`: sets every session value of the table below that doesn't
//!     already meet its target, recording each value's earlier state
//!     (absent, or its type and data) under `RECORD_KEY` unless already
//!     recorded. It sets every value it can, and fails if one couldn't be.
//!   - `restore()`: puts back every recorded value exactly as it was, and
//!     forgets each one it put back; with nothing recorded it changes
//!     nothing. It restores every value it can, and fails if one couldn't
//!     be, keeping that one recorded.
//!   - `ensure_forcelist(ids: &ExtensionIds)`: see C5.
//! - `ExtensionIds { chrome_web_store: Option<&'static str>, edge_add_ons:
//!   Option<&'static str> }` (`Debug`, `Clone`, `Copy`, `PartialEq`, `Eq`,
//!   `Default`), compiled in, never read from the environment or a client;
//!   `RELEASE_EXTENSION_IDS: ExtensionIds`, both `None` until T-6.3.
//! - `CHROME_UPDATE_URL = "https://clients2.google.com/service/update2/crx"`
//!   and `EDGE_UPDATE_URL =
//!   "https://edge.microsoft.com/extensionwebstorebase/v1/crx"`.
//! - `PolicyError`, an error type (`std::error::Error`).
//!
//! The session values, all `REG_DWORD`, under `<root>\SOFTWARE\Policies\…`:
//!
//! | Key | Value | Set to | Also meets it |
//! |---|---|---|---|
//! | `Google\Chrome` | `IncognitoModeAvailability` | 1 | |
//! | | `BrowserGuestModeEnabled` | 0 | |
//! | | `BrowserAddPersonEnabled` | 0 | |
//! | | `NativeMessagingUserLevelHosts` | 0 | |
//! | | `DeveloperToolsAvailability` | 0 | 2 |
//! | `Microsoft\Edge` | `InPrivateModeAvailability` | 1 | |
//! | | `BrowserGuestModeEnabled` | 0 | |
//! | | `BrowserAddProfileEnabled` | 0 | |
//! | | `NativeMessagingUserLevelHosts` | 0 | |
//! | | `DeveloperToolsAvailability` | 0 | 2 |
//! | | `InternetExplorerIntegrationReloadInIEModeAllowed` | 0 | |
//! | `BraveSoftware\Brave` | `IncognitoModeAvailability` | 1 | |
//! | | `TorDisabled` | 1 | |
//! | | `BrowserGuestModeEnabled` | 0 | |
//! | | `BrowserAddPersonEnabled` | 0 | |
//! | | `NativeMessagingUserLevelHosts` | 0 | |
//! | | `DeveloperToolsAvailability` | 0 | 2 |
//!
//! The service: under the SCM it uses `PolicyRoot::local_machine()`; under
//! `--console`, `PolicyRoot::from_dev_env()`. At start it restores what an
//! earlier run left recorded unless the restored session blocks a website,
//! in which case it applies; then, while running, it applies while what the
//! session blocks now includes a website target (the condition T-4.6's
//! heartbeat uses) and restores when that stops. It calls
//! `ensure_forcelist(&RELEASE_EXTENSION_IDS)`, which writes nothing in this
//! task. A failure is logged at `WARN` or `ERROR` and changes nothing about
//! the session.
//!
//! # Criteria covered
//!
//! - **C1 Session values.** Set while the session blocks a website, on
//!   Chrome, Edge and Brave; none with a session that blocks only apps;
//!   other policies left alone.
//!   - `applying_sets_every_session_value_of_chrome_edge_and_brave`
//!   - `e2e::a_website_session_sets_the_policies_and_stopping_it_restores_them`
//!   - `e2e::a_session_that_blocks_only_apps_sets_no_policy`
//! - **C2 Put back exactly.** Deleted if absent, restored with its type and
//!   data otherwise, when the session stops or no longer blocks a website.
//!   - `restoring_deletes_the_values_that_were_absent_and_leaves_other_policies`
//!   - `values_that_do_not_meet_the_target_are_overwritten_then_restored`
//!   - `a_value_of_another_type_is_restored_with_its_type_and_data`
//!   - `restoring_with_nothing_recorded_changes_nothing`
//!   - `e2e::a_website_session_sets_the_policies_and_stopping_it_restores_them`
//!   - `e2e::the_policies_follow_the_running_session_s_blocklist`
//! - **C3 Never loosen.** A value that meets its target is left as it is,
//!   and stays after the session; one that doesn't is overwritten, then
//!   restored.
//!   - `values_that_already_meet_the_target_are_left_and_stay_after_restoring`
//!   - `values_that_do_not_meet_the_target_are_overwritten_then_restored`
//!   - `e2e::a_website_session_sets_the_policies_and_stopping_it_restores_them`
//!     (`DeveloperToolsAvailability = 2`)
//! - **C4 Recovery.** The record is under the root, in `RECORD_KEY`; a new
//!   instance, as at the next start, restores what a crashed run left, and
//!   applying again never records the service's own values as the
//!   originals.
//!   - `applying_sets_every_session_value_of_chrome_edge_and_brave` (record
//!     key)
//!   - `leftovers_of_a_run_that_did_not_clean_up_are_restored_by_the_next_one`
//!   - `applying_again_after_a_crash_keeps_the_first_originals`
//!   - `e2e::leftovers_of_a_killed_service_are_restored_at_its_next_start`
//!   - `e2e::a_restored_website_session_keeps_the_policies_until_it_stops`
//! - **C5 Force-install list.** One `REG_SZ` `<id>;<update url>` per
//!   browser, under the first free numeric name, other entries untouched,
//!   no duplicate, kept after the session; nothing with no ids, and the
//!   release ids are absent in this task. An id that isn't one (32 letters
//!   `a` to `p`) is refused.
//!   - `the_forcelist_gets_one_entry_per_browser_with_its_store_s_update_url`
//!   - `the_forcelist_entry_takes_the_first_free_name_and_keeps_other_entries`
//!   - `the_forcelist_never_gets_a_duplicate`
//!   - `no_ids_write_no_forcelist_and_the_release_ids_are_absent`
//!   - `the_forcelist_is_kept_when_the_session_values_are_restored`
//!   - `an_invalid_extension_id_is_refused`
//!   - `e2e::a_website_session_sets_the_policies_and_stopping_it_restores_them`
//!     (no forcelist written)
//! - **C6 Where.** `--console` writes under `HKEY_CURRENT_USER`, by default
//!   `Software\Keitora-dev`, or `KEITORA_DEV_POLICY_ROOT`; never under
//!   `HKEY_LOCAL_MACHINE`.
//!   - `the_console_root_is_keitora_dev_unless_a_valid_development_root_replaces_it`
//!   - every `e2e::` test (the service writes the development root it is
//!     given)
//!   - `e2e::a_website_session_sets_the_policies_and_stopping_it_restores_them`
//!     (`HKEY_LOCAL_MACHINE`'s policies unchanged)
//! - **C7 Failures never touch the session.** A key that can't be written
//!   fails `apply` but the other browsers are set; one that can't be
//!   restored stays recorded and is restored later; the session starts,
//!   runs, and stops as if nothing failed, and the failure is logged.
//!   - `a_key_that_cannot_be_written_fails_applying_but_the_other_browsers_are_set`
//!   - `a_failed_restore_stays_recorded_and_a_later_restore_finishes_it`
//!   - `e2e::a_policy_that_cannot_be_written_never_refuses_or_stops_a_strict_session`
//!   - `e2e::a_policy_that_cannot_be_restored_is_restored_at_the_next_start`
//!
//! # Not covered here
//!
//! - The service's root under the SCM (`HKEY_LOCAL_MACHINE`): the tests
//!   can't run the installed service. For review.
//! - Release builds ignoring `KEITORA_DEV_POLICY_ROOT`: `--console` exists
//!   only in debug builds. For review.
//! - A session that completes: the same change as a stop (what is blocked
//!   becomes nothing), and waiting for one takes minutes. A break that
//!   doesn't block is not tested either way.
//! - No IPC message can change what is applied: nothing in `keitora-ipc`
//!   changes. For review (`git diff` of `crates/keitora-ipc`).
//! - The service calling `ensure_forcelist` with the release ids: they are
//!   absent, so it writes nothing, which the end-to-end tests check.
//!
//! # Safety of these tests
//!
//! Nothing here writes `HKEY_LOCAL_MACHINE` or the real
//! `HKEY_CURRENT_USER\Software\Policies`: each test works under a key of its
//! own, `HKEY_CURRENT_USER\Software\Keitora-test-t5-1-<process id>-<test>`,
//! deleted when the test ends, and gives it to the console service as
//! `KEITORA_DEV_POLICY_ROOT`. The registry is read and seeded with
//! `reg.exe`; a key is made unwritable with a deny entry in its ACL, through
//! Windows PowerShell. The console services take the browsers to be
//! programs no one else runs (T-2.9's harness), so no real browser is ever
//! ended. The end-to-end tests need `\\.\pipe\keitora` free and
//! `keitora-nmh.exe` built, like `acceptance_t4_6.rs`.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[cfg(debug_assertions)]
#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file starts no fake browser")]
mod native;

#[cfg(debug_assertions)]
#[path = "acceptance_t4_6/browsers.rs"]
#[expect(
    dead_code,
    reason = "this file uses only the console services and the sessions"
)]
mod browsers;

#[path = "acceptance_t5_1/registry.rs"]
mod registry;

use std::mem::ManuallyDrop;

use keitora_service::policies::{
    CHROME_UPDATE_URL, CONSOLE_POLICY_ROOT, DEV_POLICY_ROOT_ENV, EDGE_UPDATE_URL, ExtensionIds,
    PolicyRoot, RECORD_KEY, RELEASE_EXTENSION_IDS,
};

use registry::{
    BRAVE, CHROME, EDGE, EDGE_ID, RECORD, Reg, SESSION_VALUES, TestRoot, absent, applied,
    assert_values, both_ids, cws_entry, dword, edge_entry, forcelist, sz,
};

/// This file's task, for the names of its registry roots.
const TASK: &str = "t5-1";

// ---------------------------------------------------------------------------
// C1-C3: applying and restoring
// ---------------------------------------------------------------------------

#[test]
fn applying_sets_every_session_value_of_chrome_edge_and_brave() {
    let root = TestRoot::new(TASK, "apply_sets");
    root.set_sz(CHROME, "HomepageLocation", "https://example.com/");
    root.set_dword(EDGE, "SyncDisabled", 1);

    root.policies().apply().expect("applies on a writable root");

    assert_values(&root, &applied(&[]), "while applied");
    assert_eq!(
        root.get(CHROME, "HomepageLocation"),
        sz("https://example.com/"),
        "another policy is left alone"
    );
    assert_eq!(
        root.get(EDGE, "SyncDisabled"),
        dword(1),
        "another policy is left alone"
    );
    assert_eq!(RECORD_KEY, RECORD);
    assert!(
        root.exists(RECORD),
        r"what was changed is recorded under the root, in SOFTWARE\Keitora\BrowserPolicies"
    );
    for browser in [CHROME, EDGE, BRAVE] {
        assert!(
            root.values(&forcelist(browser)).is_empty(),
            "applying the session values writes no force-list entry ({browser})"
        );
    }
}

#[test]
fn restoring_deletes_the_values_that_were_absent_and_leaves_other_policies() {
    let root = TestRoot::new(TASK, "restore_deletes");
    root.set_sz(BRAVE, "HomepageLocation", "https://example.com/");
    let policies = root.policies();
    policies.apply().expect("applies");

    policies.restore().expect("restores on a writable root");

    assert_values(
        &root,
        &absent(&[]),
        "after restoring, nothing the service set is left",
    );
    assert_eq!(
        root.get(BRAVE, "HomepageLocation"),
        sz("https://example.com/"),
        "another policy is left alone"
    );
}

#[test]
fn values_that_do_not_meet_the_target_are_overwritten_then_restored() {
    let root = TestRoot::new(TASK, "not_meeting");
    let originals: [(&'static str, &'static str, u32); 11] = [
        // Forced incognito, and incognito allowed.
        (CHROME, "IncognitoModeAvailability", 2),
        (BRAVE, "IncognitoModeAvailability", 0),
        (EDGE, "InPrivateModeAvailability", 0),
        (EDGE, "BrowserGuestModeEnabled", 1),
        (CHROME, "NativeMessagingUserLevelHosts", 1),
        (CHROME, "DeveloperToolsAvailability", 1),
        (BRAVE, "DeveloperToolsAvailability", 1),
        (EDGE, "InternetExplorerIntegrationReloadInIEModeAllowed", 1),
        (BRAVE, "TorDisabled", 0),
        (CHROME, "BrowserAddPersonEnabled", 1),
        (EDGE, "BrowserAddProfileEnabled", 1),
    ];
    for (key, name, value) in originals {
        root.set_dword(key, name, value);
    }
    let policies = root.policies();

    policies.apply().expect("applies");
    assert_values(
        &root,
        &applied(&[]),
        "a value that doesn't meet its target is overwritten",
    );

    policies.restore().expect("restores");
    let restored: Vec<_> = originals
        .iter()
        .map(|&(key, name, value)| (key, name, dword(value)))
        .collect();
    assert_values(
        &root,
        &absent(&restored),
        "each overwritten value is put back as it was, the others deleted",
    );
}

#[test]
fn values_that_already_meet_the_target_are_left_and_stay_after_restoring() {
    let root = TestRoot::new(TASK, "meeting");
    let originals: [(&'static str, &'static str, u32); 8] = [
        (CHROME, "IncognitoModeAvailability", 1),
        (EDGE, "InPrivateModeAvailability", 1),
        (EDGE, "BrowserGuestModeEnabled", 0),
        (BRAVE, "TorDisabled", 1),
        (CHROME, "NativeMessagingUserLevelHosts", 0),
        (EDGE, "InternetExplorerIntegrationReloadInIEModeAllowed", 0),
        // Developer tools disallowed everywhere: stricter than the target.
        (CHROME, "DeveloperToolsAvailability", 2),
        (BRAVE, "DeveloperToolsAvailability", 2),
    ];
    for (key, name, value) in originals {
        root.set_dword(key, name, value);
    }
    let policies = root.policies();

    policies.apply().expect("applies");
    assert_values(
        &root,
        &applied(&[
            (CHROME, "DeveloperToolsAvailability", dword(2)),
            (BRAVE, "DeveloperToolsAvailability", dword(2)),
        ]),
        "a stricter value is never loosened to the target",
    );

    policies.restore().expect("restores");
    let kept: Vec<_> = originals
        .iter()
        .map(|&(key, name, value)| (key, name, dword(value)))
        .collect();
    assert_values(
        &root,
        &absent(&kept),
        "a value that already met its target stays after the session; only the others go",
    );
}

#[test]
fn a_value_of_another_type_is_restored_with_its_type_and_data() {
    let root = TestRoot::new(TASK, "other_type");
    root.set_sz(CHROME, "IncognitoModeAvailability", "2");
    let policies = root.policies();

    policies.apply().expect("applies");
    assert_eq!(
        root.get(CHROME, "IncognitoModeAvailability"),
        dword(1),
        "a value of the wrong type doesn't meet the target and is replaced by the REG_DWORD"
    );

    policies.restore().expect("restores");
    assert_eq!(
        root.get(CHROME, "IncognitoModeAvailability"),
        sz("2"),
        "it is put back exactly as it was: a REG_SZ \"2\""
    );
}

#[test]
fn restoring_with_nothing_recorded_changes_nothing() {
    // A root where nothing exists at all.
    let empty = TestRoot::new(TASK, "nothing_at_all");
    empty
        .policies()
        .restore()
        .expect("restoring with nothing recorded succeeds");
    assert_values(&empty, &absent(&[]), "nothing was created");

    // Policies an administrator set, which the service never changed.
    let root = TestRoot::new(TASK, "nothing_recorded");
    let admin: [(&'static str, &'static str, u32); 3] = [
        (CHROME, "IncognitoModeAvailability", 2),
        (EDGE, "DeveloperToolsAvailability", 1),
        (BRAVE, "TorDisabled", 1),
    ];
    for (key, name, value) in admin {
        root.set_dword(key, name, value);
    }
    root.policies()
        .restore()
        .expect("restoring with nothing recorded succeeds");
    root.policies().restore().expect("and again");
    let untouched: Vec<_> = admin
        .iter()
        .map(|&(key, name, value)| (key, name, dword(value)))
        .collect();
    assert_values(
        &root,
        &absent(&untouched),
        "values the service didn't change are never touched by a restore",
    );
}

// ---------------------------------------------------------------------------
// C4: recovery
// ---------------------------------------------------------------------------

#[test]
fn leftovers_of_a_run_that_did_not_clean_up_are_restored_by_the_next_one() {
    let root = TestRoot::new(TASK, "leftovers");
    root.set_dword(CHROME, "IncognitoModeAvailability", 2);
    root.set_dword(EDGE, "DeveloperToolsAvailability", 1);
    let crashed = root.policies();
    crashed.apply().expect("applies");
    // The run ends without restoring, as a crash or a kill would end it.
    let _crashed = ManuallyDrop::new(crashed);
    assert_values(&root, &applied(&[]), "a crash leaves the values set");

    let next = root.policies();
    next.restore()
        .expect("the next run restores what the record says");

    let originals = [
        (CHROME, "IncognitoModeAvailability", dword(2)),
        (EDGE, "DeveloperToolsAvailability", dword(1)),
    ];
    assert_values(
        &root,
        &absent(&originals),
        "the next run puts back what the crashed one changed",
    );
    next.restore().expect("restoring again succeeds");
    assert_values(
        &root,
        &absent(&originals),
        "restoring again changes nothing",
    );
}

#[test]
fn applying_again_after_a_crash_keeps_the_first_originals() {
    let root = TestRoot::new(TASK, "apply_again");
    root.set_dword(CHROME, "IncognitoModeAvailability", 2);
    root.set_dword(EDGE, "InPrivateModeAvailability", 0);
    let first = root.policies();
    first.apply().expect("applies");
    first.apply().expect("applying twice in one run succeeds");
    let _first = ManuallyDrop::new(first);

    // The next run restores a session that blocks a website: it applies
    // over its own leftovers, then crashes too.
    let second = root.policies();
    second.apply().expect("applies over leftovers");
    assert_values(&root, &applied(&[]), "applied over leftovers");
    let _second = ManuallyDrop::new(second);

    root.policies().restore().expect("restores");
    assert_values(
        &root,
        &absent(&[
            (CHROME, "IncognitoModeAvailability", dword(2)),
            (EDGE, "InPrivateModeAvailability", dword(0)),
        ]),
        "the values from before the first run come back, not the service's own",
    );
}

// ---------------------------------------------------------------------------
// C5: the force-install list
// ---------------------------------------------------------------------------

#[test]
fn the_forcelist_gets_one_entry_per_browser_with_its_store_s_update_url() {
    assert_eq!(
        CHROME_UPDATE_URL,
        "https://clients2.google.com/service/update2/crx"
    );
    assert_eq!(
        EDGE_UPDATE_URL,
        "https://edge.microsoft.com/extensionwebstorebase/v1/crx"
    );
    let root = TestRoot::new(TASK, "forcelist");

    root.policies()
        .ensure_forcelist(&both_ids())
        .expect("writes the force-install list");

    let chrome_web_store = vec![("1".to_owned(), Reg::Sz(cws_entry()))];
    assert_eq!(
        root.values(&forcelist(CHROME)),
        chrome_web_store,
        "Chrome installs the Chrome Web Store id"
    );
    assert_eq!(
        root.values(&forcelist(BRAVE)),
        chrome_web_store,
        "Brave installs the Chrome Web Store id too"
    );
    assert_eq!(
        root.values(&forcelist(EDGE)),
        vec![("1".to_owned(), Reg::Sz(edge_entry()))],
        "Edge installs the Edge Add-ons id"
    );
    assert_values(
        &root,
        &absent(&[]),
        "the force-install list sets no session value",
    );
}

#[test]
fn the_forcelist_entry_takes_the_first_free_name_and_keeps_other_entries() {
    let root = TestRoot::new(TASK, "forcelist_free_name");
    let other = "kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk;https://example.com/update";
    let another = "llllllllllllllllllllllllllllllll";
    root.set_sz(&forcelist(CHROME), "1", other);
    root.set_sz(&forcelist(CHROME), "3", another);
    root.set_sz(&forcelist(EDGE), "1", other);
    root.set_sz(&forcelist(EDGE), "2", another);

    root.policies()
        .ensure_forcelist(&both_ids())
        .expect("writes the force-install list");

    let mut chrome = root.values(&forcelist(CHROME));
    chrome.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        chrome,
        vec![
            ("1".to_owned(), Reg::Sz(other.to_owned())),
            ("2".to_owned(), Reg::Sz(cws_entry())),
            ("3".to_owned(), Reg::Sz(another.to_owned())),
        ],
        "Chrome: the first free name is 2, and the other entries are untouched"
    );
    let mut edge = root.values(&forcelist(EDGE));
    edge.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        edge,
        vec![
            ("1".to_owned(), Reg::Sz(other.to_owned())),
            ("2".to_owned(), Reg::Sz(another.to_owned())),
            ("3".to_owned(), Reg::Sz(edge_entry())),
        ],
        "Edge: the first free name is 3"
    );
    assert_eq!(
        root.values(&forcelist(BRAVE)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))],
        "Brave: an empty list starts at 1"
    );
}

#[test]
fn the_forcelist_never_gets_a_duplicate() {
    let root = TestRoot::new(TASK, "forcelist_no_duplicate");
    // Already there under another name, as an administrator might have it.
    root.set_sz(&forcelist(EDGE), "5", &edge_entry());

    root.policies()
        .ensure_forcelist(&both_ids())
        .expect("first start");
    root.policies()
        .ensure_forcelist(&both_ids())
        .expect("a restart writes it again");

    assert_eq!(
        root.values(&forcelist(CHROME)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))],
        "a restart adds no second entry"
    );
    assert_eq!(
        root.values(&forcelist(BRAVE)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))],
        "a restart adds no second entry"
    );
    assert_eq!(
        root.values(&forcelist(EDGE)),
        vec![("5".to_owned(), Reg::Sz(edge_entry()))],
        "an entry already there, under any name, isn't added again"
    );
}

#[test]
fn no_ids_write_no_forcelist_and_the_release_ids_are_absent() {
    assert_eq!(
        RELEASE_EXTENSION_IDS,
        ExtensionIds {
            chrome_web_store: None,
            edge_add_ons: None,
        },
        "the release ids exist only from T-6.3"
    );
    assert_eq!(ExtensionIds::default(), RELEASE_EXTENSION_IDS);
    let root = TestRoot::new(TASK, "forcelist_none");

    root.policies()
        .ensure_forcelist(&RELEASE_EXTENSION_IDS)
        .expect("nothing to write is a success");
    for browser in [CHROME, EDGE, BRAVE] {
        assert!(
            root.values(&forcelist(browser)).is_empty(),
            "no id, no entry ({browser})"
        );
    }

    root.policies()
        .ensure_forcelist(&ExtensionIds {
            chrome_web_store: None,
            edge_add_ons: Some(EDGE_ID),
        })
        .expect("writes Edge's entry");
    assert!(
        root.values(&forcelist(CHROME)).is_empty(),
        "no Chrome Web Store id: nothing for Chrome"
    );
    assert!(
        root.values(&forcelist(BRAVE)).is_empty(),
        "no Chrome Web Store id: nothing for Brave"
    );
    assert_eq!(
        root.values(&forcelist(EDGE)),
        vec![("1".to_owned(), Reg::Sz(edge_entry()))]
    );
}

#[test]
fn the_forcelist_is_kept_when_the_session_values_are_restored() {
    let root = TestRoot::new(TASK, "forcelist_kept");
    let policies = root.policies();
    policies.ensure_forcelist(&both_ids()).expect("writes it");
    policies.apply().expect("a session starts");
    policies.restore().expect("the session ends");

    assert_eq!(
        root.values(&forcelist(CHROME)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))],
        "the force-install list is permanent, not part of a session"
    );
    assert_eq!(
        root.values(&forcelist(EDGE)),
        vec![("1".to_owned(), Reg::Sz(edge_entry()))]
    );
    assert_eq!(
        root.values(&forcelist(BRAVE)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))]
    );
}

#[test]
fn an_invalid_extension_id_is_refused() {
    let root = TestRoot::new(TASK, "forcelist_invalid");
    for id in [
        "",
        "abc",
        // 32 characters, but not all letters from a to p.
        "aaaabbbbccccddddeeeeffffgggghhhz",
        "aaaabbbbccccddddeeeeffffgggghhh;",
    ] {
        assert!(
            root.policies()
                .ensure_forcelist(&ExtensionIds {
                    chrome_web_store: Some(id),
                    edge_add_ons: None,
                })
                .is_err(),
            "{id:?} isn't an extension id"
        );
    }
    for browser in [CHROME, EDGE, BRAVE] {
        assert!(
            root.values(&forcelist(browser)).is_empty(),
            "nothing is written for an invalid id ({browser})"
        );
    }
}

// ---------------------------------------------------------------------------
// C6: where
// ---------------------------------------------------------------------------

#[test]
fn the_console_root_is_keitora_dev_unless_a_valid_development_root_replaces_it() {
    assert_eq!(DEV_POLICY_ROOT_ENV, "KEITORA_DEV_POLICY_ROOT");
    assert_eq!(CONSOLE_POLICY_ROOT, r"Software\Keitora-dev");
    let keitora_dev =
        PolicyRoot::current_user(r"Software\Keitora-dev").expect("a valid HKCU subkey");

    assert_eq!(
        PolicyRoot::console(None),
        keitora_dev,
        r"--console writes under HKEY_CURRENT_USER\Software\Keitora-dev, which no browser reads"
    );
    assert_eq!(
        PolicyRoot::console(Some(r"Software\Keitora-test-elsewhere")),
        PolicyRoot::current_user(r"Software\Keitora-test-elsewhere").expect("a valid subkey"),
        "a development root replaces it"
    );
    for invalid in ["", "\\", r"\Software\Policies"] {
        assert!(
            PolicyRoot::current_user(invalid).is_err(),
            "{invalid:?} would be HKEY_CURRENT_USER itself, whose policies the browsers read"
        );
        assert_eq!(
            PolicyRoot::console(Some(invalid)),
            keitora_dev,
            "an invalid development root {invalid:?} is ignored"
        );
    }
    assert_ne!(
        PolicyRoot::local_machine(),
        keitora_dev,
        "only the installed service writes HKEY_LOCAL_MACHINE"
    );
}

// ---------------------------------------------------------------------------
// C7: failures
// ---------------------------------------------------------------------------

#[test]
fn a_key_that_cannot_be_written_fails_applying_but_the_other_browsers_are_set() {
    let root = TestRoot::new(TASK, "apply_fails");
    root.lock(CHROME);
    let policies = root.policies();

    assert!(
        policies.apply().is_err(),
        "applying reports that Chrome's values couldn't be set"
    );
    let chrome_unset: Vec<_> = SESSION_VALUES
        .iter()
        .filter(|(key, _, _)| *key == CHROME)
        .map(|&(key, name, _)| (key, name, None::<Reg>))
        .collect();
    assert_values(
        &root,
        &applied(&chrome_unset),
        "Edge's and Brave's values are set even though Chrome's can't be",
    );

    root.unlock(CHROME);
    policies.restore().expect("restores");
    assert_values(&root, &absent(&[]), "what was set is put back");
}

#[test]
fn a_failed_restore_stays_recorded_and_a_later_restore_finishes_it() {
    let root = TestRoot::new(TASK, "restore_fails");
    root.set_dword(EDGE, "InPrivateModeAvailability", 0);
    let policies = root.policies();
    policies.apply().expect("applies");
    root.lock(EDGE);

    assert!(
        policies.restore().is_err(),
        "restoring reports that Edge's values couldn't be put back"
    );
    let edge_still_set: Vec<_> = SESSION_VALUES
        .iter()
        .filter(|(key, _, _)| *key == EDGE)
        .map(|&(key, name, target)| (key, name, dword(target)))
        .collect();
    assert_values(
        &root,
        &absent(&edge_still_set),
        "Chrome's and Brave's values are put back even though Edge's can't be",
    );
    // This run ends here, without another attempt.
    let _ended = ManuallyDrop::new(policies);

    root.unlock(EDGE);
    root.policies()
        .restore()
        .expect("a later run restores what is still recorded");
    assert_values(
        &root,
        &absent(&[(EDGE, "InPrivateModeAvailability", dword(0))]),
        "Edge's values come back as they were before the session",
    );
}

// ---------------------------------------------------------------------------
// End to end, through `keitora-service --console`
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
mod e2e {
    use std::fs;
    use std::time::Duration;

    use keitora_core::engine::LockKind;
    use keitora_ipc::{Phase, Request, Response, SessionState, ValidatedBlocklist};
    use keitora_service::policies::DEV_POLICY_ROOT_ENV;

    use super::browsers::{service, settings, site_blocklist, start_session};
    use super::harness::{
        Client, ConsoleService, OBSERVE, Sandbox, app_blocklist, block_on, dummy_name,
        one_at_a_time,
    };
    use super::{
        BRAVE, CHROME, EDGE, Reg, SESSION_VALUES, TASK, TestRoot, absent, applied, assert_values,
        dword, forcelist, sz,
    };
    use crate::registry::{assert_values_for, local_machine_policies, wait_for_values};

    /// The name of this suite's folder under Cargo's temporary folder.
    const SUITE: &str = "acceptance_t5_1";

    /// How long the service may take to apply or restore the policies after
    /// what the session blocks changes: a tick or a scan, on a loaded
    /// machine.
    const PROMPT: Duration = Duration::from_secs(5);

    /// A console service, its engine up, that writes its policies under
    /// `root` and takes the browsers to be programs no one else runs.
    async fn policy_service(sandbox: &Sandbox, root: &TestRoot) -> ConsoleService {
        service(
            sandbox,
            &settings(&[(DEV_POLICY_ROOT_ENV, root.subkey.clone())]),
        )
        .await
    }

    async fn state(client: &mut Client) -> SessionState {
        match client.call(Request::GetState).await {
            Response::State { state } => state,
            other => panic!("get_state answered {other:?}"),
        }
    }

    async fn stop_session(client: &mut Client) {
        assert_eq!(
            client.call(Request::StopSession { text: None }).await,
            Response::Ok,
            "the unlocked session stops"
        );
    }

    /// What the service logged, in its log files and its standard error.
    fn logged(sandbox: &Sandbox, stderr: String) -> String {
        let mut logged = stderr;
        if let Ok(entries) = fs::read_dir(sandbox.logs()) {
            for entry in entries {
                let entry = entry.expect("reads the log folder");
                logged.push_str(&fs::read_to_string(entry.path()).unwrap_or_default());
            }
        }
        logged
    }

    #[test]
    fn a_website_session_sets_the_policies_and_stopping_it_restores_them() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_website_session");
        root.set_sz(CHROME, "HomepageLocation", "https://example.com/");
        root.set_dword(CHROME, "IncognitoModeAvailability", 2);
        root.set_dword(EDGE, "DeveloperToolsAvailability", 2);
        let originals = [
            (CHROME, "IncognitoModeAvailability", dword(2)),
            (EDGE, "DeveloperToolsAvailability", dword(2)),
        ];
        let local_machine = local_machine_policies();
        let sandbox = Sandbox::new(SUITE, "website_session");
        block_on(async {
            let service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            assert_values(&root, &absent(&originals), "no session, no policy");

            start_session(&mut client, site_blocklist(), LockKind::None).await;
            wait_for_values(
                &root,
                &applied(&[(EDGE, "DeveloperToolsAvailability", dword(2))]),
                PROMPT,
                "a session that blocks a website sets every session value",
            );
            assert_eq!(
                root.get(CHROME, "HomepageLocation"),
                sz("https://example.com/"),
                "another policy is left alone"
            );
            assert_eq!(
                local_machine_policies(),
                local_machine,
                "--console never writes HKEY_LOCAL_MACHINE"
            );
            for browser in [CHROME, EDGE, BRAVE] {
                assert!(
                    root.values(&forcelist(browser)).is_empty(),
                    "no release ids yet: no force-list entry ({browser})"
                );
            }

            stop_session(&mut client).await;
            wait_for_values(
                &root,
                &absent(&originals),
                PROMPT,
                "stopping the session puts every value back as it was",
            );
            assert_eq!(
                root.get(CHROME, "HomepageLocation"),
                sz("https://example.com/")
            );
            drop(client);
            service.stop();
        });
        assert_eq!(
            local_machine_policies(),
            local_machine,
            "--console never writes HKEY_LOCAL_MACHINE"
        );
    }

    #[test]
    fn a_session_that_blocks_only_apps_sets_no_policy() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_apps_only");
        let sandbox = Sandbox::new(SUITE, "apps_only");
        block_on(async {
            let _service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            let never = dummy_name("t51-never-started");

            start_session(
                &mut client,
                app_blocklist("apps", "Apps", &[&never]),
                LockKind::UntilTimerEnds,
            )
            .await;

            assert_values_for(
                &root,
                &absent(&[]),
                PROMPT,
                "a strict session that blocks only apps sets no policy",
            );
        });
    }

    #[test]
    fn the_policies_follow_the_running_session_s_blocklist() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_blocklist_edits");
        root.set_dword(BRAVE, "TorDisabled", 0);
        let original = [(BRAVE, "TorDisabled", dword(0))];
        let sandbox = Sandbox::new(SUITE, "blocklist_edits");
        block_on(async {
            let _service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;
            wait_for_values(&root, &applied(&[]), PROMPT, "a website session");

            // The unlocked session's blocklist loses its website.
            let never = dummy_name("t51-never-started");
            let apps_only = app_blocklist("sites", "Sites", &[&never]);
            assert_eq!(
                client
                    .call(Request::UpsertBlocklist {
                        blocklist: ValidatedBlocklist::new(apps_only).expect("valid"),
                    })
                    .await,
                Response::Ok,
                "an unlocked session's blocklist can be edited"
            );
            wait_for_values(
                &root,
                &absent(&original),
                PROMPT,
                "once the session no longer blocks a website, the values are put back",
            );

            // And gets one back.
            assert_eq!(
                client
                    .call(Request::UpsertBlocklist {
                        blocklist: ValidatedBlocklist::new(site_blocklist()).expect("valid"),
                    })
                    .await,
                Response::Ok
            );
            wait_for_values(
                &root,
                &applied(&[]),
                PROMPT,
                "once it blocks a website again, they are set again",
            );

            stop_session(&mut client).await;
            wait_for_values(
                &root,
                &absent(&original),
                PROMPT,
                "the values from before the session come back, not the service's own",
            );
        });
    }

    #[test]
    fn leftovers_of_a_killed_service_are_restored_at_its_next_start() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_killed");
        root.set_dword(CHROME, "IncognitoModeAvailability", 2);
        let original = [(CHROME, "IncognitoModeAvailability", dword(2))];
        let first = Sandbox::new(SUITE, "killed_first_run");
        // The next run has no session to restore: a data folder of its own.
        let next = Sandbox::new(SUITE, "killed_next_run");
        block_on(async {
            let service = policy_service(&first, &root).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;
            wait_for_values(&root, &applied(&[]), PROMPT, "a website session");
            drop(client);
            service.kill();
            assert_values(&root, &applied(&[]), "a killed service cleans nothing up");

            let _service = policy_service(&next, &root).await;
            let mut client = Client::connect().await;
            assert_eq!(state(&mut client).await.phase, Phase::Idle, "no session");
            wait_for_values(
                &root,
                &absent(&original),
                PROMPT,
                "with no website session, the next start puts back what the killed run left",
            );
        });
    }

    #[test]
    fn a_restored_website_session_keeps_the_policies_until_it_stops() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_restored_session");
        root.set_dword(BRAVE, "TorDisabled", 0);
        root.set_dword(EDGE, "InPrivateModeAvailability", 0);
        let originals = [
            (BRAVE, "TorDisabled", dword(0)),
            (EDGE, "InPrivateModeAvailability", dword(0)),
        ];
        let sandbox = Sandbox::new(SUITE, "restored_session");
        block_on(async {
            let service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;
            wait_for_values(&root, &applied(&[]), PROMPT, "a website session");
            drop(client);
            service.kill();

            // The same data folder: the session is restored.
            let _service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            assert_eq!(
                state(&mut client).await.phase,
                Phase::Focus,
                "the session is restored"
            );
            wait_for_values(
                &root,
                &applied(&[]),
                PROMPT,
                "a restored session that blocks a website has the values set",
            );
            assert_values_for(&root, &applied(&[]), OBSERVE, "they stay set while it runs");

            stop_session(&mut client).await;
            wait_for_values(
                &root,
                &absent(&originals),
                PROMPT,
                "when it stops, the values from before the first run come back",
            );
        });
    }

    #[test]
    fn a_policy_that_cannot_be_written_never_refuses_or_stops_a_strict_session() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_write_fails");
        root.lock(CHROME);
        let sandbox = Sandbox::new(SUITE, "write_fails");
        let stderr = block_on(async {
            let mut service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;

            // `start_session` fails the test unless the start is `ok`.
            start_session(&mut client, site_blocklist(), LockKind::UntilTimerEnds).await;
            let chrome_unset: Vec<_> = SESSION_VALUES
                .iter()
                .filter(|(key, _, _)| *key == CHROME)
                .map(|&(key, name, _)| (key, name, None::<Reg>))
                .collect();
            wait_for_values(
                &root,
                &applied(&chrome_unset),
                PROMPT,
                "Edge's and Brave's values are set even though Chrome's can't be",
            );

            tokio::time::sleep(OBSERVE).await;
            service.assert_running("a policy that can't be written");
            let now = state(&mut client).await;
            assert_eq!(now.phase, Phase::Focus, "the session still runs: {now:?}");
            assert_eq!(now.lock, Some(LockKind::UntilTimerEnds), "still strict");
            assert!(!now.paused, "not paused");
            assert!(
                now.remaining_ms > 24 * 60 * 1000,
                "not shortened: {} ms left",
                now.remaining_ms
            );
            drop(client);
            service.stop()
        });

        let logged = logged(&sandbox, stderr);
        assert!(
            logged.lines().any(|line| {
                (line.contains("WARN") || line.contains("ERROR"))
                    && line.to_lowercase().contains("polic")
            }),
            "the failure to set a policy is logged at WARN or ERROR:\n{logged}"
        );
    }

    #[test]
    fn a_policy_that_cannot_be_restored_is_restored_at_the_next_start() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_restore_fails");
        root.set_dword(EDGE, "InPrivateModeAvailability", 0);
        let sandbox = Sandbox::new(SUITE, "restore_fails");
        block_on(async {
            let mut service = policy_service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;
            wait_for_values(&root, &applied(&[]), PROMPT, "a website session");
            root.lock(EDGE);

            stop_session(&mut client).await;
            assert_eq!(
                state(&mut client).await.phase,
                Phase::Idle,
                "the session stopped although Edge's values can't be put back"
            );
            let edge_still_set: Vec<_> = SESSION_VALUES
                .iter()
                .filter(|(key, _, _)| *key == EDGE)
                .map(|&(key, name, target)| (key, name, dword(target)))
                .collect();
            wait_for_values(
                &root,
                &absent(&edge_still_set),
                PROMPT,
                "Chrome's and Brave's values are put back even though Edge's can't be",
            );
            service.assert_running("a policy that can't be restored");
            drop(client);
            service.stop();

            root.unlock(EDGE);
            let _service = policy_service(&sandbox, &root).await;
            wait_for_values(
                &root,
                &absent(&[(EDGE, "InPrivateModeAvailability", dword(0))]),
                PROMPT,
                "the next start puts back what is still recorded",
            );
        });
    }
}
