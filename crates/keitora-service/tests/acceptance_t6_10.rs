// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.10, first part: the data folder that
//! `--prepare-install` prepares and that the service looks for. Test depth:
//! critical. The MSI and the event log are in `acceptance_t6_10_msi.rs`,
//! "Launch at login" in the desktop app's `acceptance_t6_10.rs`.
//!
//! # The API these tests expect
//!
//! Nothing new: `keitora_service::setup::prepare_data_dir` and `Prepared`, as
//! T-6.1 has them, and `keitora_service::data_dir::default_data_dir`, still
//! without arguments and returning a `Result` with the folder.
//! `secure_data_dir` stays as T-5.3 has it: only the installer moves things.
//!
//! # Criteria covered
//!
//! - **S1 A folder others prepared** (#308) is moved aside whole, unchanged,
//!   although `SYSTEM` or Administrators own it, if as it is found, before
//!   anything is secured:
//!   - its DACL lets another account write, one that is neither `SYSTEM`,
//!     Administrators nor a direct member of that group:
//!     `a_folder_that_others_may_change_is_moved_aside_unchanged`;
//!   - or the service's own check refuses its store's files:
//!     `a_folder_whose_store_files_the_service_would_refuse_is_moved_aside`.
//! - **S2 A legitimate folder is kept with its data** (#308), which matters
//!   most, as a reinstallation must not lose the history:
//!   `a_folder_as_the_service_leaves_it_is_kept_with_its_data`,
//!   `a_folder_that_others_may_only_read_is_kept_with_its_data`,
//!   `a_folder_that_explorer_opened_to_an_administrator_is_kept_and_secured`,
//!   `a_refused_logs_folder_moves_alone_and_the_data_stays`.
//! - **S3 Where the folder is** (#310):
//!   `the_data_folder_comes_from_windows_not_from_the_environment`. Console
//!   mode's folder is in `console_data_dir.rs`, unchanged.
//!
//! The browser policies (#274) are in T-5.1's list, `SESSION_VALUES` of
//! `acceptance_t5_1/registry.rs`, which T-5.1's and T-6.1's tests use.
//!
//! # Not covered here
//!
//! That the data folder is held open while its `logs` is renamed: swapping it
//! in between is a race that no test can win every time. For review.
//!
//! S1 and S2 need files that Administrators own, so an elevated process: they
//! are skipped without one, or fail if `CI` is set (as in T-5.3). Nothing here
//! touches `C:\ProgramData`.

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
mod folders;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use keitora_service::data_dir::{default_data_dir, logs_dir, secure_data_dir};
use keitora_service::setup::{Prepared, prepare_data_dir};
use keitora_service::store::{DB_FILE_NAME, Store, StoreFiles};
use keitora_service::{error_chain, logging};
use keitora_sys::security::FileSecurity;

use folders::{
    ADMINISTRATORS, SYSTEM, Scratch, USERS, WORK, assert_data_folder_dacl, elevated_or_skip,
    grant_users, icacls, junction, own_sid, security, set_owner_to_this_user, store_work_list,
    work_list,
};

/// This file's name, for its folders.
const SUITE: &str = "acceptance_t6_10";

/// `Everyone`.
const EVERYONE: &str = "S-1-1-0";

/// `Authenticated Users`.
const AUTHENTICATED_USERS: &str = "S-1-5-11";

/// `LOCAL SERVICE`: one account, which exists on every computer and is no
/// administrator. Someone could add it to Administrators, so the tests that use
/// it check first that it isn't there ([`assert_not_an_administrator`]).
const NOT_AN_ADMINISTRATOR: &str = "S-1-5-19";

/// Prints the SID of each direct member of the local Administrators group, whose
/// name depends on Windows' language.
const ADMINISTRATORS_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$group = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544').Translate([Security.Principal.NTAccount]).Value.Split('\')[-1]
([ADSI]"WinNT://./$group,group").psbase.Invoke('Members') | ForEach-Object {
    [Security.Principal.SecurityIdentifier]::new($_.GetType().InvokeMember('objectSid', 'GetProperty', $null, $_, $null), 0).Value
}
"#;

/// The SIDs of the direct members of the local Administrators group.
fn administrators() -> Vec<String> {
    let output = Command::new(folders::system_tool(
        r"WindowsPowerShell\v1.0\powershell.exe",
    ))
    .args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        ADMINISTRATORS_SCRIPT,
    ])
    .env_remove("PSModulePath")
    .stdin(Stdio::null())
    .output()
    .expect("runs Windows PowerShell");
    assert!(
        output.status.success(),
        "test setup: lists Administrators: {output:?}"
    );
    let text = String::from_utf8(output.stdout).expect("SIDs are ASCII");
    text.lines().map(|line| line.trim().to_owned()).collect()
}

fn assert_not_an_administrator() {
    let members = administrators();
    assert!(
        !members.iter().any(|sid| sid == NOT_AN_ADMINISTRATOR),
        "test setup: LOCAL SERVICE is an administrator here: {members:?}"
    );
}

/// What follows `keitora.db` in the names of the store's files.
const DB: &str = "";
const JOURNAL: &str = "-journal";
const WAL: &str = "-wal";
const SHM: &str = "-shm";

fn prepare(data: &Path) -> Prepared {
    prepare_data_dir(data)
        .unwrap_or_else(|error| panic!("prepares {}: {}", data.display(), error_chain(&error)))
}

fn store_file(data: &Path, suffix: &str) -> PathBuf {
    data.join(format!("{DB_FILE_NAME}{suffix}"))
}

/// What the service's own check makes of the store's files in `data`.
fn store_check(data: &Path) -> Result<(), String> {
    StoreFiles::hold(data)
        .and_then(|files| files.check())
        .map_err(|distrust| distrust.to_string())
}

/// The data folder `<case>\Keitora` as an installed service leaves it: created
/// by the installer, with a store that holds a blocklist, and logs.
fn installed_folder(scratch: &Scratch, case: &str) -> PathBuf {
    let data = scratch.folder(case).join("Keitora");
    let prepared = prepare(&data);
    assert!(matches!(prepared, Prepared::Created), "{prepared:?}");
    store_work_list(&data);
    drop(logging::daily_files(&logs_dir(&data)).expect("test setup: today's log file"));
    assert_eq!(
        store_check(&data),
        Ok(()),
        "test setup: a legitimate folder"
    );
    data
}

/// The service can start with a working engine on `data`: the folder is
/// secured, and the store opens and passes the service's check.
fn assert_the_service_can_work(data: &Path, case: &str) {
    assert_data_folder_dacl(data, case);
    secure_data_dir(data)
        .unwrap_or_else(|refused| panic!("{case}: refused: {}", error_chain(&refused)));
    drop(
        Store::open(data)
            .unwrap_or_else(|error| panic!("{case}: the store opens: {}", error_chain(&error))),
    );
    assert_eq!(store_check(data), Ok(()), "{case}: the store is trusted");
}

/// `data` is kept, with its blocklist, and nothing is moved aside.
fn assert_kept(data: &Path, case: &str) {
    let prepared = prepare(data);
    assert!(
        matches!(prepared, Prepared::Kept),
        "{case}: a legitimate folder is kept: {prepared:?}"
    );
    assert_the_service_can_work(data, case);
    assert_eq!(
        blocklist_in(data),
        Some(work_list()),
        "{case}: with its data"
    );
    let siblings = fs::read_dir(data.parent().expect("a parent")).expect("lists the parent");
    assert_eq!(siblings.count(), 1, "{case}: nothing is moved aside");
}

fn blocklist_in(data: &Path) -> Option<keitora_core::model::Blocklist> {
    Store::open(data)
        .expect("the store opens")
        .blocklist(WORK)
        .expect("reads the blocklist")
}

/// Every entry directly in `data`, by name, with its size, owner and DACL.
fn snapshot(data: &Path) -> Vec<(String, u64, FileSecurity)> {
    let mut entries: Vec<_> = fs::read_dir(data)
        .expect("lists the folder")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let size = fs::symlink_metadata(entry.path()).expect("reads its size");
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, size.len(), security(&entry.path()))
        })
        .collect();
    entries.sort_by(|(one, ..), (other, ..)| one.cmp(other));
    entries
}

/// Prepares `data` and fails the test unless the whole folder was renamed, with
/// nothing in it changed, and the service can work in the fresh one.
fn assert_moved_aside(data: &Path, case: &str) {
    let owner = security(data).owner;
    assert!(
        owner == ADMINISTRATORS || owner == SYSTEM,
        "test setup: {case}: its owner alone doesn't make it refused: {owner}"
    );
    let before = (security(data), snapshot(data));

    let aside = match prepare(data) {
        Prepared::MovedAside(aside) => aside,
        other => panic!("{case}: the folder is moved aside, not {other:?}"),
    };

    assert_eq!(aside.parent(), data.parent(), "{case}: the whole folder");
    assert_eq!(
        (security(&aside), snapshot(&aside)),
        before,
        "{case}: it is renamed, and neither changed nor secured first"
    );
    assert_eq!(
        fs::read_dir(data).expect("lists the fresh folder").count(),
        0,
        "{case}: nothing is carried over"
    );
    assert_the_service_can_work(data, case);
}

// ---------------------------------------------------------------------------
// S1 — a folder others prepared
// ---------------------------------------------------------------------------

#[test]
fn a_folder_that_others_may_change_is_moved_aside_unchanged() {
    if !elevated_or_skip("a_folder_that_others_may_change_is_moved_aside_unchanged") {
        return;
    }
    assert_not_an_administrator();
    let scratch = Scratch::new(SUITE, "writable");
    for (case, sid, rights) in [
        ("users-modify", USERS, "(OI)(CI)(M)"),
        // What C:\ProgramData hands down to a folder created in it.
        ("users-as-program-data", USERS, "(CI)(WD,AD,WEA,WA)"),
        ("users-add-files", USERS, "(WD)"),
        ("users-add-folders", USERS, "(AD)"),
        ("users-delete-in-it", USERS, "(DC)"),
        ("users-rename-it", USERS, "(DE)"),
        ("users-change-its-dacl", USERS, "(WDAC)"),
        ("users-take-it", USERS, "(WO)"),
        ("everyone", EVERYONE, "(M)"),
        ("authenticated-users", AUTHENTICATED_USERS, "(M)"),
        ("one-user", NOT_AN_ADMINISTRATOR, "(F)"),
    ] {
        let data = installed_folder(&scratch, case);
        icacls(&data, &["/grant", &format!("*{sid}:{rights}")]);
        assert_moved_aside(&data, case);
    }
}

/// Puts something the service would refuse at a store file's path, given a
/// folder elsewhere.
type Plant = fn(&Path, &Path);

#[test]
fn a_folder_whose_store_files_the_service_would_refuse_is_moved_aside() {
    if !elevated_or_skip("a_folder_whose_store_files_the_service_would_refuse_is_moved_aside") {
        return;
    }
    assert_not_an_administrator();
    let scratch = Scratch::new(SUITE, "store-files");
    let elsewhere = scratch.folder("elsewhere");
    fs::write(elsewhere.join("theirs.txt"), b"theirs").expect("test setup: a file elsewhere");
    let users_own: Plant = |path, _| {
        fs::write(path, b"planted").expect("test setup: plants a file");
        set_owner_to_this_user(path);
    };
    let users_may_write: Plant = |path, _| grant_users(path, "(M)");
    let one_user_may_write: Plant = |path, _| {
        icacls(path, &["/grant", &format!("*{NOT_AN_ADMINISTRATOR}:(F)")]);
    };
    let cases: [(&str, &str, Plant); 11] = [
        ("db-users-own", DB, users_own),
        ("journal-users-own", JOURNAL, users_own),
        ("wal-users-own", WAL, users_own),
        ("shm-users-own", SHM, users_own),
        ("db-users-may-write", DB, users_may_write),
        ("journal-users-may-write", JOURNAL, users_may_write),
        ("db-one-user-may-write", DB, one_user_may_write),
        ("db-linked", DB, |path, elsewhere| {
            fs::hard_link(path, elsewhere.join("linked.db")).expect("test setup: links the file");
        }),
        ("db-is-a-folder", DB, |path, _| {
            fs::remove_file(path).expect("test setup: removes the file");
            fs::create_dir(path).expect("test setup: a folder in its place");
        }),
        ("journal-is-a-junction", JOURNAL, |path, elsewhere| {
            fs::remove_file(path).expect("test setup: removes the file");
            junction(path, elsewhere);
        }),
        // A DACL that keeps even the service from reading it, for good.
        ("db-shut", DB, |path, _| {
            icacls(path, &["/deny", &format!("*{EVERYONE}:(RD)")]);
        }),
    ];
    for (case, suffix, plant) in cases {
        let data = installed_folder(&scratch, case);
        plant(&store_file(&data, suffix), &elsewhere);
        assert!(
            store_check(&data).is_err(),
            "test setup: {case}: the service's own check refuses it"
        );
        assert_moved_aside(&data, case);
    }
    assert_eq!(
        fs::read(elsewhere.join("theirs.txt")).expect("reads the file elsewhere"),
        b"theirs",
        "nothing is followed"
    );
}

// ---------------------------------------------------------------------------
// S2 — a legitimate folder
// ---------------------------------------------------------------------------

#[test]
fn a_folder_as_the_service_leaves_it_is_kept_with_its_data() {
    if !elevated_or_skip("a_folder_as_the_service_leaves_it_is_kept_with_its_data") {
        return;
    }
    let scratch = Scratch::new(SUITE, "kept");
    let data = installed_folder(&scratch, "installed");
    assert!(
        store_file(&data, JOURNAL).is_file(),
        "test setup: the service leaves its journal there"
    );
    let marker = data.join("notes.txt");
    fs::write(&marker, b"theirs").expect("test setup: another file");
    for round in ["reinstalled", "upgraded", "upgraded again"] {
        assert_kept(&data, round);
        assert_eq!(
            fs::read(&marker).expect("the other file is kept"),
            b"theirs",
            "{round}"
        );
    }
    // A program that only reads the folder doesn't make it look prepared.
    let _reader = keitora_sys::file_system::open_itself(
        &data,
        keitora_sys::file_system::ItselfAccess::ReadSecurity,
    )
    .expect("test setup: opens the folder");
    assert_kept(&data, "while it is open");
}

#[test]
fn a_folder_that_others_may_only_read_is_kept_with_its_data() {
    if !elevated_or_skip("a_folder_that_others_may_only_read_is_kept_with_its_data") {
        return;
    }
    let scratch = Scratch::new(SUITE, "readable");
    // An administrator lets others read it: that plants nothing.
    let data = installed_folder(&scratch, "users-read");
    grant_users(&data, "(OI)(CI)(RX)");
    assert_kept(&data, "users may read it");

    // A file that isn't the store's, which the service never opens.
    let data = installed_folder(&scratch, "another-file");
    let other = data.join("notes.txt");
    fs::write(&other, b"notes").expect("test setup: another file");
    grant_users(&other, "(M)");
    assert_kept(&data, "users may write a file that isn't the store's");
}

/// Explorer's "Click Continue to permanently get access to this folder" gives
/// the administrator who clicks it Full Control of the folder and all it holds.
#[test]
fn a_folder_that_explorer_opened_to_an_administrator_is_kept_and_secured() {
    if !elevated_or_skip("a_folder_that_explorer_opened_to_an_administrator_is_kept_and_secured") {
        return;
    }
    let administrator = own_sid();
    let members = administrators();
    assert!(
        members.contains(&administrator),
        "test setup: this process's account, {administrator}, must be a direct member of the \
         local Administrators group: {members:?}"
    );
    let scratch = Scratch::new(SUITE, "explorer");
    for case in ["inherited", "explicit"] {
        let data = installed_folder(&scratch, case);
        let logs = logs_dir(&data);
        let mut held = vec![store_file(&data, DB), store_file(&data, JOURNAL)];
        held.extend(
            fs::read_dir(&logs)
                .expect("lists logs")
                .map(|entry| entry.expect("an entry").path()),
        );
        held.push(logs);
        icacls(&data, &["/grant", &format!("*{administrator}:(OI)(CI)(F)")]);
        if case == "explicit" {
            for path in &held {
                icacls(path, &["/grant", &format!("*{administrator}:(F)")]);
            }
        }
        for path in held.iter().chain([&data]) {
            let aces = folders::aces_at(path, case);
            assert!(
                aces.iter().any(|ace| ace.sid == administrator
                    && folders::is_full(ace.mask)
                    && (path == &data
                        || (ace.flags & folders::INHERITED != 0) == (case == "inherited"))),
                "test setup: {case}: {} is open to {administrator}: {aces:?}",
                path.display()
            );
        }

        let prepared = prepare(&data);

        assert!(matches!(prepared, Prepared::Kept), "{case}: {prepared:?}");
        // Before anything else secures them.
        assert_data_folder_dacl(&data, case);
        for path in &held {
            folders::assert_admin_only(path, &format!("{case}: {}", path.display()));
        }
        assert_kept(&data, case);
    }
}

#[test]
fn a_refused_logs_folder_moves_alone_and_the_data_stays() {
    if !elevated_or_skip("a_refused_logs_folder_moves_alone_and_the_data_stays") {
        return;
    }
    let scratch = Scratch::new(SUITE, "logs");
    let elsewhere = scratch.folder("elsewhere");
    for case in ["user-owned", "junction"] {
        let data = installed_folder(&scratch, case);
        let logs = logs_dir(&data);
        if case == "junction" {
            fs::remove_dir_all(&logs).expect("test setup: removes logs");
            junction(&logs, &elsewhere);
        } else {
            set_owner_to_this_user(&logs);
        }

        let aside = match prepare(&data) {
            Prepared::MovedAside(aside) => aside,
            other => panic!("{case}: logs is moved aside, not {other:?}"),
        };

        assert_eq!(aside.parent(), Some(data.as_path()), "{case}: only logs");
        assert_the_service_can_work(&data, case);
        assert_eq!(
            blocklist_in(&data),
            Some(work_list()),
            "{case}: the data stays"
        );
        assert_kept(&data, case);
    }
    assert_eq!(
        fs::read_dir(&elsewhere).expect("lists the target").count(),
        0,
        "nothing is written where the junction leads"
    );
}

// ---------------------------------------------------------------------------
// S3 — where the folder is
// ---------------------------------------------------------------------------

/// Where [`writes_down_the_data_folder_it_finds`] writes its answer.
const ANSWER_ENV: &str = "KEITORA_T610_ANSWER";

#[test]
#[ignore = "run by the test below, in a process with another environment"]
fn writes_down_the_data_folder_it_finds() {
    let Some(answer) = std::env::var_os(ANSWER_ENV) else {
        return;
    };
    let found = match default_data_dir() {
        Ok(folder) => folder.display().to_string(),
        Err(error) => format!("error: {}", error_chain(&error)),
    };
    fs::write(answer, found).expect("writes the answer");
}

#[test]
fn the_data_folder_comes_from_windows_not_from_the_environment() {
    let scratch = Scratch::new(SUITE, "environment");
    let real = PathBuf::from(std::env::var_os("ProgramData").expect("ProgramData is set"))
        .join("Keitora")
        .display()
        .to_string();
    let elsewhere = scratch.folder("elsewhere");
    for (case, program_data) in [
        ("as it is", std::env::var_os("ProgramData")),
        ("another folder", Some(elsewhere.clone().into_os_string())),
        ("a relative path", Some("ProgramData".into())),
        ("unset", None),
    ] {
        let answer = scratch.path("answer.txt");
        let _ = fs::remove_file(&answer);
        let mut child = Command::new(std::env::current_exe().expect("this test binary"));
        child
            .args([
                "writes_down_the_data_folder_it_finds",
                "--exact",
                "--ignored",
            ])
            .env(ANSWER_ENV, &answer)
            .env_remove("ProgramData")
            // The same folder's older name.
            .env("ALLUSERSPROFILE", &elsewhere)
            .stdin(Stdio::null());
        if let Some(value) = program_data {
            child.env("ProgramData", value);
        }
        let output = child.output().expect("runs this test binary");
        assert!(output.status.success(), "{case}: {output:?}");
        let found = fs::read_to_string(&answer).expect("reads the answer");
        assert!(
            found.eq_ignore_ascii_case(&real),
            "ProgramData is {case}: the folder is {real}, not {found}"
        );
    }
    assert_eq!(
        fs::read_dir(&elsewhere).expect("lists it").count(),
        0,
        "nothing is created"
    );
}
