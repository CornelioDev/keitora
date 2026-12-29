// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.10, second part: the MSI, and what an
//! administrator reads in Windows' Application event log. Test depth:
//! critical. The data folder is in `acceptance_t6_10.rs`.
//!
//! # How to run them
//!
//! As `acceptance_t6_1_msi.rs`, whose environment variables they share:
//! without `KEITORA_TEST_MSI` they print why they are skipped and pass, and
//! the install cycle also needs `KEITORA_TEST_MSI_INSTALL=1` and elevation,
//! **only on a computer that is thrown away**, without Keitora:
//! `cargo test -p keitora-service --test acceptance_t6_10_msi --
//! --test-threads=1 --nocapture`. CI's Installer job has to run exactly that,
//! which `ci_runs_these_tests_with_an_msi` checks.
//!
//! # What these tests expect
//!
//! - A rollback custom action that runs `--clean-uninstall`, beside T-6.1's.
//! - Events in the log `Application` whose source is `Keitora`. Their text is
//!   what Event Viewer shows (`Get-EventLog`'s `Message`), which for a source
//!   without a message file is Windows' own notice followed by the event's
//!   text: either is readable. The event's id and level are free.
//!
//! # Criteria covered
//!
//! - **I1 A failed first installation** takes back the browser policies
//!   (#309): `a_failed_first_installation_takes_back_the_browser_policies`.
//!   That its program is the service's own, as `SYSTEM`, is in T-6.1's
//!   `custom_actions_run_only_the_service_binary_as_system`, which goes
//!   through every custom action.
//! - **I2 Why the folder couldn't be prepared** (#309), **I3 why the service
//!   refuses its folder** (#285), **I4 a folder others prepared**, installed
//!   for real (#308), with an event that says what it was and its new name, and
//!   **I5 no event source is left**:
//!   `cycle::a_bad_data_folder_is_replaced_or_explained_in_the_event_log`.
//!
//! # Not covered here
//!
//! An installation that fails after the service started: nothing these tests
//! have makes one fail there. I1 checks the MSI's tables. For T-6.6's VM.
//! Nor the event for a `logs` folder moved alone: no installation here plants
//! one. For review.

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
#[expect(dead_code, reason = "this file uses part of the folder helpers")]
mod folders;

#[path = "acceptance_t6_1/machine.rs"]
#[expect(dead_code, reason = "this file uses part of the machine helpers")]
mod machine;

#[path = "acceptance_t6_1/msi.rs"]
#[expect(dead_code, reason = "this file uses part of the MSI helpers")]
mod msi;

use std::fs;
use std::path::Path;

use msi::{evaluate, package, properties};

/// msidbCustomActionTypeRollback, InScript and NoImpersonate.
const ROLLBACK: i32 = 0x100;
const DEFERRED_AS_SYSTEM: i32 = 0x400 | 0x800;

/// msidbCustomActionTypeAsync.
const ASYNC: i32 = 0x80;

/// The kind of custom action that runs an installed program.
const EXE_INSTALLED: i32 = 18;

#[test]
fn ci_runs_these_tests_with_an_msi() {
    let workflow = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\.github\workflows\ci.yml");
    let workflow = fs::read_to_string(workflow).expect("reads CI's workflow");
    assert!(
        workflow.contains("--test acceptance_t6_10_msi -- --test-threads=1"),
        "without a step of the Installer job, the tests below are skipped everywhere"
    );
}

#[test]
fn a_failed_first_installation_takes_back_the_browser_policies() {
    let Some(package) = package("a_failed_first_installation_takes_back_the_browser_policies")
    else {
        return;
    };
    let database = &package.database;
    let rollbacks: Vec<_> = database
        .rows("CustomAction")
        .iter()
        .filter(|row| row.number("Type") & ROLLBACK != 0)
        .collect();
    let [rollback] = rollbacks.as_slice() else {
        panic!("one custom action runs when an installation is rolled back: {rollbacks:?}");
    };
    assert_eq!(rollback.text("Target").trim(), "--clean-uninstall");
    let kind = rollback.number("Type");
    assert_eq!(
        kind & DEFERRED_AS_SYSTEM,
        DEFERRED_AS_SYSTEM,
        "{rollback:?}"
    );
    assert_eq!(kind & ASYNC, 0, "the rollback waits for it: {rollback:?}");

    // A rollback runs backwards, from the action that failed: this one runs
    // after the service it was scheduled before is stopped again.
    let action = rollback.text("Action");
    let at = database.sequence(action);
    assert!(database.sequence("InstallInitialize") < at && at < database.sequence("StartServices"));
    if kind & 0x3f == EXE_INSTALLED {
        assert!(
            database.sequence("InstallFiles") < at,
            "while the program it runs is still there"
        );
    }

    for (scenario, runs) in [
        ("install", true),
        // The version that was there comes back, with its policies.
        ("upgrade", false),
        ("repair", false),
        ("uninstall", false),
        ("replaced", false),
    ] {
        assert_eq!(database.holds(scenario, action), runs, "{scenario}");
    }
    let modify = properties(&[("Installed", "2026/12/28 10:00:00"), ("ADDLOCAL", "ALL")]);
    let condition = database
        .row("InstallExecuteSequence", "Action", action)
        .text("Condition");
    assert_eq!(
        evaluate(&package.msi, &[modify], &[condition]),
        [[false]],
        "modify"
    );
}

mod cycle {
    use std::cell::RefCell;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use keitora_service::store::DB_FILE_NAME;
    use windows_service::service::ServiceState;

    use crate::folders::{
        ADMINISTRATORS, SYSTEM, Scratch, assert_data_folder_dacl, grant_users, junction, own_sid,
        security, set_owner_to_this_user, system_tool,
    };
    use crate::machine::{
        data_dir, folder, machine_key_exists, package_to_install, program_dir, service, state,
        wait_until,
    };
    use crate::msi::{Package, log_tail, msiexec};

    /// `ERROR_INSTALL_FAILURE`.
    const INSTALL_FAILURE: i32 = 1603;

    /// The registration of the source `Keitora`, if there is one.
    const EVENT_SOURCE: &str = r"SYSTEM\CurrentControlSet\Services\EventLog\Application\Keitora";

    /// `FILE_FLAG_BACKUP_SEMANTICS`, needed to open a folder.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    /// `FILE_LIST_DIRECTORY`.
    const LIST_DIRECTORY: u32 = 0x0001;
    /// `FILE_SHARE_READ | FILE_SHARE_WRITE`: no deleting or renaming.
    const NO_SHARE_DELETE: u32 = 0x0003;

    /// Prints the newest index of the Application log and then the text, on one
    /// line, of each event of the source `KEITORA_T610_SOURCE` after the index
    /// `KEITORA_T610_SINCE`.
    const EVENTS_SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$since = [long]$env:KEITORA_T610_SINCE
$events = @(Get-EventLog -LogName Application -Newest 2000)
$events[0].Index
$events | Where-Object { $_.Index -gt $since -and $_.Source -eq $env:KEITORA_T610_SOURCE } | ForEach-Object { $_.Message -replace '\s+', ' ' }
";

    /// The newest index of the Application log, and the text of each of
    /// `source`'s events after the index `since`, as Event Viewer shows it.
    fn event_log(source: &str, since: u64) -> (u64, Vec<String>) {
        let output = Command::new(system_tool(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command", EVENTS_SCRIPT])
            .env_remove("PSModulePath")
            .env("KEITORA_T610_SOURCE", source)
            .env("KEITORA_T610_SINCE", since.to_string())
            .stdin(Stdio::null())
            .output()
            .expect("runs Windows PowerShell");
        assert!(output.status.success(), "reads the event log: {output:?}");
        let text = String::from_utf8(output.stdout).expect("UTF-8");
        let mut lines = text.lines().map(str::to_owned);
        let newest = lines
            .next()
            .expect("the newest index")
            .parse()
            .expect("a number");
        (newest, lines.collect())
    }

    /// The newest index of the Application log now.
    fn now() -> u64 {
        event_log("Keitora", u64::from(u32::MAX)).0
    }

    /// Whether an event of Keitora's after `since` says each of `words`,
    /// ignoring case.
    fn explained(since: u64, words: &[&str]) -> bool {
        event_log("Keitora", since).1.iter().any(|text| {
            let text = text.to_lowercase();
            words.iter().all(|word| text.contains(&word.to_lowercase()))
        })
    }

    /// This computer during the cycle. However the test ends, dropping it
    /// uninstalls the MSI and removes what the test planted.
    struct Machine {
        package: &'static Package,
        planted: RefCell<Vec<PathBuf>>,
    }

    impl Machine {
        fn install(&self, log: &str) -> i32 {
            msiexec("/i", &self.package.msi, &OsString::new(), log)
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = msiexec("/x", &self.package.msi, &OsString::new(), "t6-10-cleanup");
            let mut paths = self.planted.take();
            paths.push(data_dir());
            for path in paths {
                // `remove_dir` removes a junction itself, not its target.
                if fs::remove_dir(&path).is_err() {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }

    /// What `C:\ProgramData` holds besides the data folder whose `keitora.db`
    /// is `content`.
    fn aside(content: &[u8]) -> Option<PathBuf> {
        fs::read_dir(folder("ProgramData"))
            .expect("lists C:\\ProgramData")
            .map(|entry| entry.expect("an entry").path())
            .find(|path| {
                *path != data_dir()
                    && fs::read(path.join(DB_FILE_NAME)).is_ok_and(|found| found == content)
            })
    }

    fn stop_service() {
        let service = service().expect("the service is installed");
        service.stop().expect("stops the service");
        wait_until("the service stops", || {
            state(&service) == ServiceState::Stopped
        });
    }

    fn start_service() {
        let service = service().expect("the service is installed");
        service.start::<&OsStr>(&[]).expect("starts the service");
        wait_until("the service runs", || {
            state(&service) == ServiceState::Running
        });
    }

    /// Renames `from`, once the stopped service's process has let go of it.
    fn rename(from: &Path, to: &Path) {
        wait_until(&format!("{} is renamed", from.display()), || {
            fs::rename(from, to).is_ok()
        });
    }

    /// One test, because its rounds share the computer and must run in order.
    #[test]
    fn a_bad_data_folder_is_replaced_or_explained_in_the_event_log() {
        let test = "a_bad_data_folder_is_replaced_or_explained_in_the_event_log";
        let Some(package) = package_to_install(test) else {
            return;
        };
        let scratch = Scratch::new("acceptance_t6_10_msi", "cycle");
        let machine = Machine {
            package,
            planted: RefCell::new(Vec::new()),
        };
        let data = data_dir();
        let data_text = data.display().to_string();
        let db = data.join(DB_FILE_NAME);

        // I2: a user's folder that can't be moved, as a program holds it open.
        fs::create_dir(&data).expect("test setup: creates the data folder");
        fs::write(&db, b"planted").expect("test setup: plants a file");
        set_owner_to_this_user(&data);
        assert_eq!(security(&data).owner, own_sid(), "test setup");
        let held = fs::OpenOptions::new()
            .access_mode(LIST_DIRECTORY)
            .share_mode(NO_SHARE_DELETE)
            .custom_flags(BACKUP_SEMANTICS)
            .open(&data)
            .expect("test setup: holds the folder open");
        let since = now();
        let log = "t6-10-install-held";
        assert_eq!(machine.install(log), INSTALL_FAILURE, "{}", log_tail(log));
        assert!(
            explained(since, &[&data_text]),
            "the event log says why, naming {data_text}: {:?}",
            event_log("Keitora", since)
        );
        wait_until("the service is rolled back", || service().is_none());
        assert!(!program_dir().exists(), "and the program files");
        assert!(!machine_key_exists(EVENT_SOURCE), "and any event source");
        assert_eq!(
            fs::read(&db).expect("reads the planted file"),
            b"planted",
            "the folder is left as it was"
        );
        drop(held);
        fs::remove_dir_all(&data).expect("test setup: removes the folder");

        // I4: Administrators own the folder, but users prepared it.
        fs::create_dir(&data).expect("test setup: creates the data folder");
        grant_users(&data, "(OI)(CI)(M)");
        fs::write(&db, b"planted").expect("test setup: plants a database");
        set_owner_to_this_user(&db);
        assert_eq!(security(&data).owner, ADMINISTRATORS, "test setup");
        let since = now();
        let log = "t6-10-install-prepared";
        assert_eq!(machine.install(log), 0, "installs: {}", log_tail(log));
        let moved = aside(b"planted").expect("the prepared folder was moved aside, not deleted");
        let new_name = moved.file_name().expect("a name").to_string_lossy();
        let events = event_log("Keitora", since).1;
        assert!(
            // The new path starts with the old one, which must be there too.
            events.iter().any(|text| text.contains(&*new_name)
                && text.replace(&*new_name, "").contains(&data_text)),
            "the event log says that {data_text} is now {new_name}: {events:?}"
        );
        machine.planted.borrow_mut().push(moved);
        // The engine creates its store only in a folder it trusts.
        wait_until("the service creates its own store", || {
            fs::read(&db).is_ok_and(|found| found.starts_with(b"SQLite format 3"))
        });
        // What `SYSTEM` creates belongs to Administrators by default; the service
        // trusts both.
        let owner = security(&db).owner;
        assert!(
            owner == SYSTEM || owner == ADMINISTRATORS,
            "the service's own store, not {owner}'s"
        );
        assert_data_folder_dacl(&data, "the installed service's data folder");

        // I3: the service finds a folder it refuses.
        stop_service();
        let kept = folder("ProgramData").join("zq-t6-10-kept");
        machine.planted.borrow_mut().push(kept.clone());
        rename(&data, &kept);
        let target = scratch.folder("target");
        junction(&data, &target);
        let since = now();
        start_service();
        wait_until(
            "the event log says why it is refused and what to do",
            || {
                explained(
                    since,
                    &[&data_text, "reparse point", "administrator should"],
                )
            },
        );
        assert_eq!(
            fs::read_dir(&target).expect("lists the target").count(),
            0,
            "nothing is written where it leads"
        );
        stop_service();
        wait_until("the junction is removed", || fs::remove_dir(&data).is_ok());
        rename(&kept, &data);

        // I5: nothing of the event log's is left behind.
        let log = "t6-10-uninstall";
        let code = msiexec("/x", &package.msi, &OsString::new(), log);
        assert_eq!(code, 0, "uninstalls: {}", log_tail(log));
        wait_until("the service is deleted", || service().is_none());
        assert!(!machine_key_exists(EVENT_SOURCE), "no event source is left");
        assert!(db.is_file(), "the data is kept");
    }
}
