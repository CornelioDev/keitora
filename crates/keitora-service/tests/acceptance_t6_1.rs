// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.1 (the MSI), first part: what the installer's
//! custom actions run in `keitora-service`. Test depth: critical. The MSI
//! itself is tested in `acceptance_t6_1_msi.rs`.
//!
//! # The API these tests expect
//!
//! In `keitora_service::cli`: `Mode::PrepareInstall` (`--prepare-install`)
//! and `Mode::CleanUninstall` (`--clean-uninstall`). Release builds have
//! both (`parse(.., false)`); neither may be combined with any other
//! argument. `--console` still doesn't exist in release builds.
//!
//! In a public module `keitora_service::setup`:
//!
//! - `prepare_data_dir(data_dir: &Path) -> Result<Prepared, E>`, where `E`
//!   implements `std::error::Error` and its text names the folder. What
//!   `secure_data_dir` would refuse is renamed to a new name in the same
//!   parent folder, never followed, changed or deleted, and a fresh folder
//!   with `DATA_DIR_DACL` takes its place.
//! - `Prepared` (`Debug`): `Created` (there was nothing), `Kept` (a trusted
//!   folder, with its data) and `MovedAside(PathBuf)` (the new name of what
//!   was renamed).
//! - `clean_browser_policies(root: &PolicyRoot) -> Result<(), E>`, where `E`
//!   implements `std::error::Error`: restores the session policies the
//!   service recorded, removes the force-install entries the service added,
//!   and deletes `<root>\SOFTWARE\Keitora` with all it holds.
//!
//! It takes no extension ids, and a policy an administrator set is never
//! touched, so `BrowserPolicies::ensure_forcelist` has to record, somewhere
//! under `SOFTWARE\Keitora`, which entries it added: an identical entry that
//! was already there is the administrator's, and stays.
//!
//! A user's folder can be planted without elevation, so most tests run
//! either way; the fresh folder is then this user's, and only its DACL is
//! checked. A folder Administrators own needs an elevated process: those
//! tests are skipped without one, or fail if `CI` is set (as in T-5.3).
//!
//! # Criteria covered
//!
//! - **C1 The two command-line modes** exist in release builds, alone:
//!   `the_installer_s_modes_exist_in_release_builds_and_console_still_does_not`,
//!   `the_installer_s_modes_take_no_other_argument`,
//!   `the_binary_rejects_a_combined_mode_and_touches_nothing`.
//! - **C2 A data folder the service can trust** (#9):
//!   `a_missing_data_folder_is_created_with_the_protected_dacl`,
//!   `a_folder_a_user_owns_is_moved_aside_with_its_files`,
//!   `a_junction_is_moved_aside_and_never_followed`,
//!   `a_junction_that_leads_nowhere_is_moved_aside`,
//!   `a_file_in_the_folder_s_place_is_moved_aside`,
//!   `a_second_folder_moved_aside_never_replaces_the_first`,
//!   `a_folder_that_cannot_be_moved_fails_and_is_left_as_it_was`,
//!   `a_trusted_folder_is_kept_with_its_data` (elevated),
//!   `a_logs_folder_the_service_would_refuse_no_longer_blocks_it` (elevated).
//! - **C3 Uninstalling leaves no browser policy behind** (#272):
//!   `cleaning_restores_the_recorded_policies_and_deletes_keitora_s_key`,
//!   `cleaning_removes_only_the_force_install_entries_the_service_added`,
//!   `cleaning_with_nothing_to_clean_changes_nothing_even_twice`,
//!   `a_policy_that_cannot_be_restored_is_reported_and_a_later_cleaning_finishes`.
//!
//! Nothing here touches `C:\ProgramData`, `HKEY_LOCAL_MACHINE` or a service:
//! the folders are under Cargo's temporary folder, and the registry root is
//! a key of each test's own under `HKEY_CURRENT_USER` (T-5.1's).

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
mod folders;

#[path = "acceptance_t5_1/registry.rs"]
#[expect(dead_code, reason = "this file uses part of the registry helpers")]
mod registry;

use std::ffi::OsString;
use std::fs;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use keitora_service::cli::{self, Mode};
use keitora_service::data_dir::{logs_dir, secure_data_dir};
use keitora_service::error_chain;
use keitora_service::setup::{Prepared, clean_browser_policies, prepare_data_dir};
use keitora_service::store::{DB_FILE_NAME, Store};

use folders::{
    Scratch, WORK, assert_data_folder_dacl, assert_protected_dacl, elevated_or_skip, grant_users,
    is_elevated, junction, own_sid, security, set_owner_to_this_user, store_work_list, work_list,
};
use registry::{
    BRAVE, CHROME, EDGE, RECORD, Reg, SESSION_VALUES, TestRoot, absent, applied, assert_values,
    both_ids, cws_entry, dword, edge_entry, forcelist, sz,
};

/// This file's name, for its folders.
const SUITE: &str = "acceptance_t6_1";

/// This file's task, for its registry roots.
const TASK: &str = "t6-1";

/// Everything Keitora keeps in the registry, under the root.
const KEITORA_KEY: &str = r"SOFTWARE\Keitora";

/// `FILE_FLAG_BACKUP_SEMANTICS`, needed to open a folder.
const BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// `FILE_LIST_DIRECTORY`.
const LIST_DIRECTORY: u32 = 0x0001;

/// `FILE_SHARE_READ | FILE_SHARE_WRITE`: no deleting or renaming.
const NO_SHARE_DELETE: u32 = 0x0003;

// ---------------------------------------------------------------------------
// C1 — the command line
// ---------------------------------------------------------------------------

fn parse(args: &[&str], console_mode_available: bool) -> Result<Mode, cli::CliError> {
    cli::parse(args.iter().map(OsString::from), console_mode_available)
}

#[test]
fn the_installer_s_modes_exist_in_release_builds_and_console_still_does_not() {
    assert_eq!(
        parse(&["--prepare-install"], false),
        Ok(Mode::PrepareInstall)
    );
    assert_eq!(
        parse(&["--clean-uninstall"], false),
        Ok(Mode::CleanUninstall)
    );
    assert_eq!(parse(&[], false), Ok(Mode::Service));
    assert!(
        parse(&["--console"], false).is_err(),
        "a release build has no console mode"
    );
}

#[test]
fn the_installer_s_modes_take_no_other_argument() {
    let rejected: [&[&str]; 9] = [
        &["--prepare-install", "--clean-uninstall"],
        &["--clean-uninstall", "--prepare-install"],
        &["--prepare-install", "--prepare-install"],
        &["--clean-uninstall", "--clean-uninstall"],
        &["--prepare-install", r"C:\elsewhere"],
        &["--prepare-install", "--data-dir", r"C:\elsewhere"],
        &["--console", "--prepare-install"],
        &["--clean-uninstall", "--console"],
        &["--prepare-install=now"],
    ];
    for args in rejected {
        for console_mode_available in [false, true] {
            assert!(
                parse(args, console_mode_available).is_err(),
                "{args:?} is rejected (console mode available: {console_mode_available})"
            );
        }
    }
}

#[test]
fn the_binary_rejects_a_combined_mode_and_touches_nothing() {
    let scratch = Scratch::new(SUITE, "binary-rejects");
    // Since T-6.10 the variable no longer moves the real folder (#310): what
    // keeps this from preparing it is the rejection, which comes first.
    let program_data = scratch.folder("ProgramData");

    let output = Command::new(env!("CARGO_BIN_EXE_keitora-service"))
        .args(["--prepare-install", "extra"])
        .env("ProgramData", &program_data)
        .stdin(Stdio::null())
        .output()
        .expect("runs keitora-service");

    assert_eq!(
        output.status.code(),
        Some(2),
        "a rejected command line exits with 2: {output:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.is_empty() && !stderr.contains("unknown argument `--prepare-install`"),
        "it rejects the combination, not the mode itself: {stderr}"
    );
    assert_eq!(
        fs::read_dir(&program_data).expect("lists it").count(),
        0,
        "nothing is created"
    );
}

// ---------------------------------------------------------------------------
// C2 — the data folder
// ---------------------------------------------------------------------------

fn prepare(data: &Path) -> Prepared {
    prepare_data_dir(data)
        .unwrap_or_else(|error| panic!("prepares {}: {}", data.display(), error_chain(&error)))
}

/// Prepares `data` and returns the new name of what was there, failing the
/// test unless it is a sibling of `data`, now a fresh, empty, protected
/// folder.
fn moved_aside(data: &Path) -> PathBuf {
    let aside = match prepare(data) {
        Prepared::MovedAside(aside) => aside,
        other => panic!("what was there is moved aside, not {other:?}"),
    };
    assert_eq!(aside.parent(), data.parent(), "renamed in the same folder");
    assert_ne!(aside, data, "renamed to another name");
    assert!(
        fs::symlink_metadata(&aside).is_ok(),
        "what was there still exists, as {}",
        aside.display()
    );
    assert_fresh(data);
    aside
}

/// Fails the test unless `data` is a plain folder with the data folder's
/// DACL and, from an elevated process, its owner, that the service accepts.
fn assert_fresh(data: &Path) {
    let metadata = fs::symlink_metadata(data).expect("the data folder exists");
    assert!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "the data folder is a plain folder"
    );
    if is_elevated() {
        assert_data_folder_dacl(data, "the fresh data folder");
        assert_eq!(
            fs::read_dir(data).expect("lists it").count(),
            0,
            "nothing of what was there is carried over"
        );
        secure_data_dir(data).expect("the service accepts it at its first start");
    } else {
        assert_protected_dacl(data, "the fresh data folder");
    }
}

/// The folder `data`, owned by this process's user as if a standard user had
/// created it before the installation, holding a planted database.
fn plant_user_folder(data: &Path, content: &[u8]) {
    fs::create_dir(data).expect("test setup: creates the folder");
    fs::write(data.join(DB_FILE_NAME), content).expect("test setup: plants a file");
    if is_elevated() {
        set_owner_to_this_user(data);
    }
    assert_eq!(
        security(data).owner,
        own_sid(),
        "test setup: a user owns it"
    );
}

#[test]
fn a_missing_data_folder_is_created_with_the_protected_dacl() {
    let scratch = Scratch::new(SUITE, "missing");
    let data = scratch.path("Keitora");

    let prepared = prepare(&data);

    assert!(matches!(prepared, Prepared::Created), "{prepared:?}");
    assert_fresh(&data);
}

#[test]
fn a_folder_a_user_owns_is_moved_aside_with_its_files() {
    let scratch = Scratch::new(SUITE, "user-owned");
    let data = scratch.path("Keitora");
    plant_user_folder(&data, b"planted");
    let before = security(&data);

    let aside = moved_aside(&data);

    assert_eq!(
        fs::read(aside.join(DB_FILE_NAME)).expect("the planted file is still in it"),
        b"planted",
        "nothing the user had there is lost"
    );
    assert_eq!(
        security(&aside),
        before,
        "its owner and DACL are left alone"
    );
}

#[test]
fn a_junction_is_moved_aside_and_never_followed() {
    let scratch = Scratch::new(SUITE, "junction");
    let target = scratch.folder("target");
    fs::write(target.join("theirs.txt"), b"theirs").expect("test setup: a file in the target");
    let before = security(&target);
    let data = scratch.path("Keitora");
    junction(&data, &target);

    let aside = moved_aside(&data);

    assert_eq!(
        fs::canonicalize(&aside).expect("the junction still leads somewhere"),
        fs::canonicalize(&target).expect("the target exists"),
        "the junction itself was renamed"
    );
    let left: Vec<_> = fs::read_dir(&target)
        .expect("lists the target")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left, ["theirs.txt"], "the target's content is left alone");
    assert_eq!(security(&target), before, "and so is its DACL");
}

#[test]
fn a_junction_that_leads_nowhere_is_moved_aside() {
    let scratch = Scratch::new(SUITE, "dangling");
    let target = scratch.folder("target");
    let data = scratch.path("Keitora");
    junction(&data, &target);
    fs::remove_dir(&target).expect("test setup: removes the target");

    let aside = moved_aside(&data);

    assert!(
        fs::symlink_metadata(&aside)
            .expect("reads it")
            .file_type()
            .is_symlink(),
        "the junction itself was renamed"
    );
    assert!(!target.exists(), "nothing is created where it leads");
}

#[test]
fn a_file_in_the_folder_s_place_is_moved_aside() {
    let scratch = Scratch::new(SUITE, "file");
    let data = scratch.path("Keitora");
    fs::write(&data, b"not a folder").expect("test setup: plants a file");

    let aside = moved_aside(&data);

    assert_eq!(fs::read(aside).expect("reads it"), b"not a folder");
}

#[test]
fn a_second_folder_moved_aside_never_replaces_the_first() {
    let scratch = Scratch::new(SUITE, "twice");
    let data = scratch.path("Keitora");
    plant_user_folder(&data, b"first");
    let first = moved_aside(&data);
    // An unelevated owner can't delete a folder whose DACL names only SYSTEM and Administrators.
    folders::icacls(&data, &["/reset"]);
    fs::remove_dir(&data).expect("test setup: removes the fresh folder");
    plant_user_folder(&data, b"second");

    let second = moved_aside(&data);

    assert_ne!(first, second, "each gets a name of its own");
    for (aside, content) in [(&first, b"first".as_slice()), (&second, b"second")] {
        assert_eq!(
            fs::read(aside.join(DB_FILE_NAME)).expect("reads the planted file"),
            content,
            "{}",
            aside.display()
        );
    }
}

#[test]
fn a_folder_that_cannot_be_moved_fails_and_is_left_as_it_was() {
    let scratch = Scratch::new(SUITE, "held");
    let data = scratch.path("Keitora");
    plant_user_folder(&data, b"planted");
    let before = security(&data);
    // A user's program that keeps the folder open, not sharing deletion.
    let held = fs::OpenOptions::new()
        .access_mode(LIST_DIRECTORY)
        .share_mode(NO_SHARE_DELETE)
        .custom_flags(BACKUP_SEMANTICS)
        .open(&data)
        .expect("test setup: holds the folder open");

    let error = match prepare_data_dir(&data) {
        Err(error) => error_chain(&error),
        Ok(prepared) => panic!("a folder that can't be renamed isn't {prepared:?}"),
    };

    assert!(
        error.contains(&data.display().to_string()),
        "the error names the folder: {error}"
    );
    assert_eq!(security(&data), before, "it isn't taken over instead");
    assert_eq!(
        fs::read(data.join(DB_FILE_NAME)).expect("reads the planted file"),
        b"planted"
    );
    drop(held);
    moved_aside(&data);
}

#[test]
fn a_trusted_folder_is_kept_with_its_data() {
    if !elevated_or_skip("a_trusted_folder_is_kept_with_its_data") {
        return;
    }
    let scratch = Scratch::new(SUITE, "kept");
    let data = scratch.folder("Keitora");
    // Nothing from the folders above, which may let others write: such a folder
    // is moved aside since T-6.10 (#308).
    folders::icacls(
        &data,
        &[
            "/inheritance:r",
            "/grant",
            &format!("*{}:(OI)(CI)(F)", folders::SYSTEM),
            &format!("*{}:(OI)(CI)(F)", folders::ADMINISTRATORS),
        ],
    );
    grant_users(&data, "(OI)(CI)(RX)");
    store_work_list(&data);

    // As at an installation, then at an upgrade.
    for round in 1..=2 {
        let prepared = prepare(&data);
        assert!(
            matches!(prepared, Prepared::Kept),
            "round {round}: {prepared:?}"
        );
        assert_data_folder_dacl(&data, "the kept data folder");
        assert_eq!(
            Store::open(&data)
                .expect("the store opens")
                .blocklist(WORK)
                .expect("reads the blocklist"),
            Some(work_list()),
            "round {round}: the data is kept"
        );
    }
    assert_eq!(
        fs::read_dir(data.parent().expect("a parent"))
            .expect("lists the parent")
            .count(),
        1,
        "nothing is moved aside"
    );
}

#[test]
fn a_logs_folder_the_service_would_refuse_no_longer_blocks_it() {
    if !elevated_or_skip("a_logs_folder_the_service_would_refuse_no_longer_blocks_it") {
        return;
    }
    let scratch = Scratch::new(SUITE, "logs");
    let elsewhere = scratch.folder("elsewhere");
    for case in ["junction", "user-owned"] {
        let data = scratch.folder(case).join("Keitora");
        fs::create_dir(&data).expect("test setup: creates the folder");
        store_work_list(&data);
        let logs = logs_dir(&data);
        if case == "junction" {
            junction(&logs, &elsewhere);
        } else {
            fs::create_dir(&logs).expect("test setup: creates logs");
            set_owner_to_this_user(&logs);
        }
        secure_data_dir(&data).expect_err("test setup: the service would refuse it");

        let aside = match prepare(&data) {
            Prepared::MovedAside(aside) => aside,
            other => panic!("{case}: something is moved aside, not {other:?}"),
        };

        secure_data_dir(&data)
            .unwrap_or_else(|refused| panic!("{case}: still refused: {}", error_chain(&refused)));
        // Whether the whole folder or only `logs` moves is the developer's
        // choice; the history isn't deleted either way.
        assert!(
            data.join(DB_FILE_NAME).exists() || aside.join(DB_FILE_NAME).exists(),
            "{case}: the database still exists"
        );
    }
    assert_eq!(
        fs::read_dir(&elsewhere).expect("lists the target").count(),
        0,
        "nothing is created where the junction leads"
    );
}

// ---------------------------------------------------------------------------
// C3 — the browser policies
// ---------------------------------------------------------------------------

fn clean(root: &TestRoot) {
    clean_browser_policies(&root.policy_root())
        .unwrap_or_else(|error| panic!("cleans the policies: {}", error_chain(&error)));
}

#[test]
fn cleaning_restores_the_recorded_policies_and_deletes_keitora_s_key() {
    let root = TestRoot::new(TASK, "clean_restores");
    // An administrator's: one the service overwrites, one that already met
    // its target, one the service knows nothing about.
    root.set_dword(CHROME, "IncognitoModeAvailability", 2);
    root.set_dword(EDGE, "InPrivateModeAvailability", 1);
    root.set_sz(BRAVE, "HomepageLocation", "https://example.com/");
    root.set_dword(r"SOFTWARE\KeitoraOther", "Kept", 1);
    // The service was stopped in the middle of a website session.
    root.policies().apply().expect("applies");
    assert_values(&root, &applied(&[]), "test setup: a session is on");
    assert!(
        root.exists(RECORD),
        "test setup: the originals are recorded"
    );
    // Whatever else a version of Keitora keeps there.
    root.set_sz(r"SOFTWARE\Keitora\Other\Deeper", "Value", "x");

    clean(&root);

    assert_values(
        &root,
        &absent(&[
            (CHROME, "IncognitoModeAvailability", dword(2)),
            (EDGE, "InPrivateModeAvailability", dword(1)),
        ]),
        "after uninstalling, the policies are the administrator's again",
    );
    assert_eq!(
        root.get(BRAVE, "HomepageLocation"),
        sz("https://example.com/")
    );
    assert!(!root.exists(KEITORA_KEY), "Keitora's own key is deleted");
    assert!(
        root.exists(r"SOFTWARE\KeitoraOther"),
        "a key whose name only starts the same is left alone"
    );
}

#[test]
fn cleaning_removes_only_the_force_install_entries_the_service_added() {
    let root = TestRoot::new(TASK, "clean_forcelist");
    let other = "kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk;https://example.com/update";
    root.set_sz(&forcelist(CHROME), "1", other);
    // An administrator already force-installed Keitora's extension in Edge.
    root.set_sz(&forcelist(EDGE), "5", &edge_entry());
    // The service adds its entries at its first start; the next one finds
    // them there.
    for _ in 0..2 {
        root.policies()
            .ensure_forcelist(&both_ids())
            .expect("writes the force-install list");
    }
    assert!(
        root.values(&forcelist(CHROME))
            .contains(&("2".to_owned(), Reg::Sz(cws_entry()))),
        "test setup: the service's entry is there"
    );

    clean(&root);

    assert_eq!(
        root.values(&forcelist(CHROME)),
        vec![("1".to_owned(), Reg::Sz(other.to_owned()))],
        "Chrome: the service's entry goes, the other one stays under its name"
    );
    assert!(
        root.values(&forcelist(BRAVE)).is_empty(),
        "Brave: the service's entry goes"
    );
    assert_eq!(
        root.values(&forcelist(EDGE)),
        vec![("5".to_owned(), Reg::Sz(edge_entry()))],
        "Edge: the administrator's own entry stays"
    );
    assert!(!root.exists(KEITORA_KEY), "Keitora's own key is deleted");
}

#[test]
fn cleaning_with_nothing_to_clean_changes_nothing_even_twice() {
    // A root where nothing exists at all: the service never ran.
    let empty = TestRoot::new(TASK, "clean_empty");
    clean(&empty);
    clean(&empty);
    assert!(!empty.exists("SOFTWARE"), "nothing is created");

    // A cleaned root, cleaned again, with values that look like the
    // service's own but are an administrator's by now.
    let root = TestRoot::new(TASK, "clean_twice");
    root.policies().apply().expect("applies");
    clean(&root);
    for (key, name, value) in SESSION_VALUES {
        root.set_dword(key, name, value);
    }
    root.set_sz(&forcelist(CHROME), "1", &cws_entry());
    clean(&root);
    assert_values(
        &root,
        &applied(&[]),
        "with nothing recorded, a value equal to the service's is an administrator's",
    );
    assert_eq!(
        root.values(&forcelist(CHROME)),
        vec![("1".to_owned(), Reg::Sz(cws_entry()))],
        "and so is a force-install entry"
    );
}

#[test]
fn a_policy_that_cannot_be_restored_is_reported_and_a_later_cleaning_finishes() {
    let root = TestRoot::new(TASK, "clean_fails");
    root.set_dword(EDGE, "InPrivateModeAvailability", 0);
    root.policies().apply().expect("applies");
    root.lock(EDGE);

    assert!(
        clean_browser_policies(&root.policy_root()).is_err(),
        "cleaning reports that Edge's values couldn't be put back"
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

    root.unlock(EDGE);
    clean(&root);
    assert_values(
        &root,
        &absent(&[(EDGE, "InPrivateModeAvailability", dword(0))]),
        "the original wasn't forgotten, so cleaning again puts it back",
    );
    assert!(!root.exists(KEITORA_KEY), "Keitora's own key is deleted");
}
