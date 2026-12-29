// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the MSI's custom actions run (T-6.1, ADR-0035), as `SYSTEM`:
//!
//! - `keitora-service --prepare-install`, before the service first starts:
//!   [`prepare_data_dir`] makes sure it finds a data folder it trusts. It writes
//!   to Windows' event log what it moves aside and, if it fails, why (#309); the
//!   installation is then rolled back;
//! - `keitora-service --check-uninstall`, right before the MSI stops a service
//!   that is already installed: it fails if a strict session is active, which
//!   may have started since the MSI first looked ([`crate::uninstall_guard`],
//!   ADR-0037), and what the MSI had done is rolled back;
//! - `keitora-service --clean-uninstall`, once the service has stopped and
//!   before its files go: [`clean_browser_policies`] leaves no browser policy
//!   behind. If it fails, the uninstallation goes on. An upgrade never runs it.
//!   The MSI also runs it when it rolls back a new installation that had got as
//!   far as starting the service (#309). It does nothing while a strict session
//!   is active, whose service refuses to stop.
//!
//! The MSI runs the last two from a copy of the program inside itself, which
//! Windows Installer puts in its own folder, so that a missing installed one
//! stops no repair or uninstallation. They find everything by fixed names,
//! never by the folder they run from.
//!
//! The user's data stays where it is on uninstall. Windows Installer keeps
//! nothing of what these modes print, so all but `--check-uninstall`, which only
//! reads, also write to the service's log files, once there is a data folder
//! that can be trusted with them. They have
//! no console to show it in either: release builds use the GUI subsystem, so
//! that no window of a `SYSTEM` process opens on the user's desktop.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use keitora_sys::file_system::rename_without_replacing;
use keitora_sys::group_policy::refresh_machine_policy;

use crate::data_dir::{
    DataDirRefused, create_secured, default_data_dir, logs_dir, secure_data_dir,
};
use crate::policies::{BrowserPolicies, PolicyError, PolicyRoot, collect};
use crate::service::SERVICE_NAME;
use crate::store::{DB_FILE_NAME, Distrust, HoldError, StoreFiles};
use crate::uninstall_guard::UninstallGuard;
use crate::{error_chain, logging, print_error, report_event};

/// How many times [`prepare_data_dir`] looks at the folder again after moving
/// something aside or losing a race to create it. One or two are enough unless
/// a program keeps putting things in its place.
const ATTEMPTS: u32 = 8;

/// `ERROR_ALREADY_EXISTS`.
const ALREADY_EXISTS: i32 = 183;

/// What [`prepare_data_dir`] found and did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prepared {
    /// There was nothing: the folder was created.
    Created,
    /// The folder can be trusted: it was kept with its data.
    Kept,
    /// Something that can't be trusted was in the way: the folder, or only the
    /// `logs` folder of a trusted one. This is its new name.
    MovedAside(PathBuf),
}

/// Why [`prepare_data_dir`] couldn't prepare the folder.
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    /// The service would refuse the folder, and moving something aside isn't
    /// the answer or didn't help.
    #[error(transparent)]
    Refused(#[from] DataDirRefused),
    /// What can't be trusted couldn't be renamed, as when a program
    /// holds it open. It is left as it was.
    #[error("couldn't move {} aside", path.display())]
    MoveAside {
        /// What couldn't be renamed.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },
}

/// Makes `data_dir` a folder the service will trust, so that a folder, a
/// junction or a file that a standard user left in its place before the
/// installation doesn't leave the service without its engine (#9).
///
/// A folder that is already there is judged as it is found, before
/// [`secure_data_dir`] changes anything (#308). It is trusted if it passes the
/// service's own check of its store (`StoreFiles::hold_trusted`), which here
/// also lets an administrator's own account write: only `SYSTEM` and
/// Administrators own it and the store's files, and only administrators can
/// change them. Securing it takes the access of those accounts back, and then it
/// must pass the service's check as it is. Otherwise anyone may have written what it holds, so it is renamed to
/// `<name>.moved-<random digits>`, next to where it was: never followed,
/// changed or deleted, and never over something else. If only its `logs`
/// folder is refused, only `logs` is moved, so the history stays in place. A
/// folder that is missing, or was moved, is created with
/// [`crate::data_dir::DATA_DIR_DACL`].
///
/// What was judged is held open until it is secured, and while `logs` is
/// renamed, so nothing can take its place meanwhile. A folder must be let go to
/// be renamed: if another account swaps it then, what it left is renamed
/// instead, and the next round judges what is there.
///
/// # Errors
///
/// [`PrepareError`] if something can't be opened, renamed, created or secured,
/// as when a program is using the folder or a store file, or the folder's DACL
/// shuts everyone out. What was there is then left in its place: a folder that
/// may be good is never moved.
///
/// It can also wait without a limit: a program that holds an opportunistic
/// lock on what it opens can keep it waiting (#286).
pub fn prepare_data_dir(data_dir: &Path) -> Result<Prepared, PrepareError> {
    prepare_reporting(data_dir, |_| {})
}

/// [`prepare_data_dir`], calling `report` with a text for the user right after
/// each move, so that one is reported even if what follows fails.
fn prepare_reporting(data_dir: &Path, report: impl Fn(&str)) -> Result<Prepared, PrepareError> {
    let mut moved: Option<PathBuf> = None;
    for _ in 0..ATTEMPTS {
        match create_secured(data_dir) {
            Ok(()) => return Ok(moved.map_or(Prepared::Created, Prepared::MovedAside)),
            Err(error) if error.raw_os_error() == Some(ALREADY_EXISTS) => {}
            Err(source) => {
                return Err(DataDirRefused::Io {
                    path: data_dir.to_path_buf(),
                    what: "couldn't create it",
                    source,
                }
                .into());
            }
        }
        let aside = match StoreFiles::hold_trusted(data_dir).map_err(cannot_judge)? {
            Err(reason) => {
                let aside = move_aside(data_dir)?;
                report(&folder_moved(data_dir, &aside, reason));
                aside
            }
            Ok(held) => {
                let refused = match secure_data_dir(data_dir) {
                    Ok(()) => {
                        // Securing it only logs what it couldn't reset in it.
                        held.check().map_err(|reason| DataDirRefused::Io {
                            path: data_dir.to_path_buf(),
                            what: "the service still wouldn't trust it",
                            source: io::Error::other(reason.to_string()),
                        })?;
                        return Ok(moved.map_or(Prepared::Kept, Prepared::MovedAside));
                    }
                    Err(refused) => refused,
                };
                // The folder is trusted, so this is its `logs`.
                let Some(logs) = refused.untrusted_path() else {
                    return Err(refused.into());
                };
                let aside = move_aside(logs)?;
                report(&logs_moved(logs, &aside));
                aside
            }
        };
        moved.get_or_insert(aside);
    }
    Err(PrepareError::MoveAside {
        path: data_dir.to_path_buf(),
        source: io::Error::other("something keeps taking its place"),
    })
}

/// What tells the user that the whole data folder `old` is now `new`, and why.
/// If only its owner or its permissions were wrong, also how to bring its data
/// back: by copying the store's two files, because whoever could write in the
/// folder may have left links in it, which a command that goes through all of
/// it could follow.
///
/// The new store's files are deleted first: `robocopy` can skip a file that is
/// already there, which would pair a database with another one's journal.
/// `/XJ` skips links. What it creates belongs to Administrators and inherits
/// the new folder's DACL, so the service trusts it.
fn folder_moved(old: &Path, new: &Path, reason: Distrust) -> String {
    let (old, new) = (old.display(), new.display());
    let mut text = format!(
        "While installing, Keitora moved the folder {old} to {new}, with everything in it, to use \
         a new one: {reason}. Nothing in it was changed or deleted."
    );
    if reason.is_about_access() {
        let steps = format!(
            "\n\nAnother account may have changed what it holds. Bring its history and settings \
             back only if Keitora, or you as an administrator, created that folder, and not if \
             someone else who uses this computer may have. This replaces what Keitora has \
             recorded since. In a terminal opened with Run as administrator:\n\
             1. net stop {SERVICE_NAME}\n\
             2. del \"{old}\\{DB_FILE_NAME}*\"\n\
             3. robocopy \"{new}\" \"{old}\" {DB_FILE_NAME} {DB_FILE_NAME}-journal /XJ /R:0\n\
             4. net start {SERVICE_NAME}\n\
             If step 1 fails, stop there: a strict session may be active, so try again once it has \
             ended. If step 3 reports a failed file, repeat steps 2 and 3 before step 4."
        );
        text.push_str(&steps);
    }
    text
}

/// What tells the user that only the `logs` folder `old` is now `new`.
fn logs_moved(old: &Path, new: &Path) -> String {
    let (old, new) = (old.display(), new.display());
    format!(
        "While installing, Keitora moved {old} to {new}: the service only uses a logs folder that \
         is a real folder and that SYSTEM or Administrators own. It only holds old logs, which \
         weren't changed or deleted and can be read there. The history and the settings weren't \
         moved, so there is nothing to bring back"
    )
}

/// The error of a folder that couldn't be judged.
fn cannot_judge(error: HoldError) -> DataDirRefused {
    DataDirRefused::Io {
        path: error.path,
        what: "couldn't check who may change it",
        source: error.source,
    }
}

/// Renames `path` itself to a new name in the same folder, and returns it.
/// The random digits keep anyone from taking the name beforehand.
fn move_aside(path: &Path) -> Result<PathBuf, PrepareError> {
    let failed = |source| PrepareError::MoveAside {
        path: path.to_path_buf(),
        source,
    };
    let mut random = [0_u8; 8];
    getrandom::fill(&mut random).map_err(|error| failed(io::Error::other(error)))?;
    let mut name = OsString::from(path.file_name().unwrap_or_default());
    name.push(format!(".moved-{:016x}", u64::from_le_bytes(random)));
    let aside = path.with_file_name(name);
    rename_without_replacing(path, &aside).map_err(failed)?;
    Ok(aside)
}

/// Takes back everything the service changed in the registry under `root`
/// (#272): puts back the session policies it recorded, removes the
/// force-install entries it added, and then deletes `SOFTWARE\Keitora` with
/// all it holds. A policy that an administrator set is never touched. With
/// nothing to clean, it changes nothing.
///
/// If that changed a policy of the machine's, it asks Windows to refresh
/// Group Policy, as the service does, so that running browsers notice.
///
/// # Errors
///
/// If a policy couldn't be put back or removed. Every other one still is, and
/// `SOFTWARE\Keitora` is kept, so that a later call can finish.
pub fn clean_browser_policies(root: &PolicyRoot) -> Result<(), PolicyError> {
    let policies = BrowserPolicies::new(root.clone());
    let restored = policies.restore_counted();
    let removed = policies.remove_added_entries();
    let failures = [restored.result, removed.result]
        .into_iter()
        .filter_map(Result::err)
        .collect();
    let result = collect(failures).and_then(|()| policies.forget_everything());
    if policies.is_machine_wide()
        && (restored.changed > 0 || removed.changed > 0)
        && let Err(error) = refresh_machine_policy()
    {
        tracing::warn!(
            "couldn't refresh Group Policy, so running browsers may keep the old policies for a \
             few minutes: {}",
            error_chain(&error)
        );
    }
    result
}

/// `--prepare-install`: [`prepare_data_dir`] on the service's data folder. It
/// writes what it moves aside to Windows' event log, where the user can find it.
///
/// `dll_search_restricted` is what restricting the DLL search order to
/// `System32` returned at the start of `main`; if it failed, this refuses to
/// run, as the service does.
pub fn run_prepare_install(dll_search_restricted: io::Result<()>) -> ExitCode {
    if let Err(error) = dll_search_restricted {
        return fail_installation(&unrestricted_dll_search(&error));
    }
    let data_dir = match default_data_dir() {
        Ok(data_dir) => data_dir,
        Err(error) => return fail_installation(&error_chain(&error)),
    };
    match prepare_reporting(&data_dir, report_event) {
        Ok(prepared) => {
            let _logs = logging::init(&logs_dir(&data_dir));
            match prepared {
                Prepared::Created => tracing::info!("installer: created the data folder"),
                Prepared::Kept => tracing::info!("installer: kept the data folder"),
                Prepared::MovedAside(aside) => tracing::warn!(
                    "installer: what was in the place of the data folder, or of its logs, \
                     couldn't be trusted, so it was moved to {}; Windows' event log says why",
                    aside.display()
                ),
            }
            ExitCode::SUCCESS
        }
        Err(error) => fail_installation(&format!(
            "couldn't prepare the data folder: {}. Close the programs that may be using {folder}, \
             or restart Windows, and install Keitora again. If it still fails, an administrator \
             should move {folder} away first",
            error_chain(&error),
            folder = data_dir.display()
        )),
    }
}

/// Says why `--prepare-install` fails, and fails. Windows Installer only tells
/// the user that a program failed, so the reason also goes to the event log.
fn fail_installation(reason: &str) -> ExitCode {
    print_error(reason);
    report_event(&format!("Keitora wasn't installed: {reason}"));
    ExitCode::FAILURE
}

/// `--check-uninstall`: succeeds only if the machine's uninstall guard is
/// certainly not there, so only if no strict session is active.
/// `dll_search_restricted` is as in [`run_prepare_install`].
pub fn run_check_uninstall(dll_search_restricted: io::Result<()>) -> ExitCode {
    if let Err(error) = dll_search_restricted {
        return refuse_to_run(&error);
    }
    match check_uninstall(&PolicyRoot::local_machine()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            print_error(&reason);
            ExitCode::FAILURE
        }
    }
}

/// Why Keitora can't be uninstalled, repaired or changed now, if it can't, by
/// the uninstall guard under `root`. One that can't be read counts as a strict
/// session.
fn check_uninstall(root: &PolicyRoot) -> Result<(), String> {
    match UninstallGuard::new(root.clone()).is_published() {
        Ok(false) => Ok(()),
        Ok(true) => Err("a strict session is active".to_owned()),
        Err(error) => Err(format!(
            "couldn't tell whether a strict session is active: {}",
            error_chain(&error)
        )),
    }
}

/// `--clean-uninstall`: [`clean_browser_policies`] on the machine's policies,
/// unless a strict session is active. `dll_search_restricted` is as in [`run_prepare_install`].
pub fn run_clean_uninstall(dll_search_restricted: io::Result<()>) -> ExitCode {
    if let Err(error) = dll_search_restricted {
        return refuse_to_run(&error);
    }
    let _logs = match log_folder() {
        Ok(logs) => logging::init(&logs),
        Err(error) => logging::init_without_files(&error),
    };
    match clean_unless_strict(&PolicyRoot::local_machine()) {
        Ok(()) => {
            tracing::info!("uninstaller: the browser policies are as they were before Keitora");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            tracing::error!("uninstaller: couldn't clean every browser policy: {reason}");
            ExitCode::FAILURE
        }
    }
}

/// [`clean_browser_policies`], unless the uninstall guard under `root` says that
/// a strict session is active (#316). Its service refuses to stop, so it still
/// needs the policies and the guard, and takes them back itself at the end.
fn clean_unless_strict(root: &PolicyRoot) -> Result<(), String> {
    check_uninstall(root)?;
    clean_browser_policies(root).map_err(|error| error_chain(&error))
}

/// The service's `logs` folder, if its data folder exists and can be trusted.
/// It doesn't create the data folder.
fn log_folder() -> io::Result<PathBuf> {
    let data_dir = default_data_dir().map_err(io::Error::other)?;
    std::fs::symlink_metadata(&data_dir)?;
    secure_data_dir(&data_dir).map_err(io::Error::other)?;
    Ok(logs_dir(&data_dir))
}

/// Says that `error` kept the DLL search from being restricted, and fails: a
/// process running as `SYSTEM` must not load DLLs from folders a user could
/// write to.
fn refuse_to_run(error: &io::Error) -> ExitCode {
    print_error(&unrestricted_dll_search(error));
    ExitCode::FAILURE
}

/// What [`refuse_to_run`] says.
fn unrestricted_dll_search(error: &io::Error) -> String {
    format!(
        "couldn't restrict where DLLs are loaded from, so it won't run: {}",
        error_chain(error)
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Command;

    use keitora_sys::registry::{Hive, delete_tree};

    use super::*;

    /// A fresh folder for a test, deleted when dropped.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-setup-unit-tests")
                .join(format!("{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            // The prepared folders let only SYSTEM and Administrators in.
            icacls(&self.0, &["/reset", "/T", "/C", "/Q"]);
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn icacls(path: &Path, args: &[&str]) {
        let _ = Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .expect("runs icacls");
    }

    #[test]
    fn a_folder_moved_aside_is_reported_with_its_old_and_new_name() {
        let sandbox = Sandbox::new("reported");
        let data = sandbox.0.join("Keitora");
        // A file in its place: refused whoever owns it, elevated or not.
        fs::write(&data, b"x").expect("writes");
        let reports = std::cell::RefCell::new(Vec::new());

        let prepared = prepare_reporting(&data, |text| reports.borrow_mut().push(text.to_owned()));

        let Ok(Prepared::MovedAside(aside)) = prepared else {
            panic!("{prepared:?}");
        };
        let reports = reports.into_inner();
        let [text] = reports.as_slice() else {
            panic!("one move, one report: {reports:?}");
        };
        let new = aside.display().to_string();
        assert!(text.contains(&new), "{text}");
        let rest = text.replace(&new, "");
        assert!(rest.contains(&data.display().to_string()), "{text}");
        assert_eq!(fs::read(&aside).expect("reads"), b"x");
    }

    #[test]
    fn only_a_folder_with_wrong_permissions_is_reported_with_how_to_bring_its_data_back() {
        let old = Path::new(r"C:\d\Keitora");
        let new = Path::new(r"C:\d\Keitora.moved-1");
        for reason in [
            Distrust::Owner,
            Distrust::NullDacl,
            Distrust::MalformedDacl,
            Distrust::UnknownAce,
            Distrust::WritableByOthers,
        ] {
            let text = folder_moved(old, new, reason);
            for step in [
                "only if Keitora, or you as an administrator, created that folder",
                "1. net stop Keitora\n",
                "2. del \"C:\\d\\Keitora\\keitora.db*\"\n",
                "3. robocopy \"C:\\d\\Keitora.moved-1\" \"C:\\d\\Keitora\" keitora.db \
                 keitora.db-journal /XJ /R:0\n",
                "4. net start Keitora\n",
            ] {
                assert!(text.contains(step), "{reason:?}: {step}: {text}");
            }
            assert!(!text.contains("icacls"), "{text}");
        }
        for reason in [
            Distrust::ReparsePoint,
            Distrust::LinkCount,
            Distrust::NotAFile,
            Distrust::Unreadable,
        ] {
            let text = folder_moved(old, new, reason);
            assert!(
                text.contains(r"C:\d\Keitora to C:\d\Keitora.moved-1"),
                "{text}"
            );
            assert!(text.contains(&reason.to_string()), "{text}");
            assert!(!text.contains("robocopy"), "{reason:?}: {text}");
        }
    }

    #[test]
    fn moved_logs_are_reported_without_a_way_to_bring_data_back() {
        let text = logs_moved(Path::new(r"C:\d\logs"), Path::new(r"C:\d\logs.moved-1"));
        assert!(text.contains(r"C:\d\logs to C:\d\logs.moved-1"), "{text}");
        assert!(!text.contains("robocopy"), "{text}");
    }

    #[test]
    fn a_folder_that_shuts_everyone_out_fails_and_stays() {
        let sandbox = Sandbox::new("shut");
        let data = sandbox.0.join("Keitora");
        fs::create_dir(&data).expect("creates");
        icacls(&data, &["/deny", "*S-1-1-0:(F)"]);

        let error = prepare_data_dir(&data).expect_err("not even SYSTEM may open it");

        assert!(
            error_chain(&error).contains(&data.display().to_string()),
            "{error}"
        );
        let names: Vec<_> = fs::read_dir(&sandbox.0)
            .expect("lists")
            .map(|entry| entry.expect("an entry").file_name())
            .collect();
        assert_eq!(names, ["Keitora"], "nothing else is created");
    }

    #[test]
    fn a_guard_that_cant_be_read_counts_as_a_strict_session() {
        // Nothing is ever there.
        let absent = PolicyRoot::current_user(r"Software\Keitora-test\t6-9-never-created")
            .expect("no empty part");
        assert_eq!(check_uninstall(&absent), Ok(()));
        // No registry call takes a NUL.
        let unreadable = PolicyRoot::current_user("Software\0Keitora-test").expect("no empty part");
        let reason = check_uninstall(&unreadable).expect_err("it can't tell");
        assert!(reason.contains("couldn't tell"), "{reason}");
    }

    #[test]
    fn nothing_is_cleaned_while_a_strict_session_is_active() {
        let subkey = format!(r"Software\Keitora-test\t6-10-guard-{}", std::process::id());
        let root = PolicyRoot::current_user(&subkey).expect("no empty part");
        let policies = BrowserPolicies::new(root.clone());
        let guard = UninstallGuard::new(root.clone());
        policies.apply().expect("sets the policies");
        guard.publish(true).expect("sets the guard");

        let refused = clean_unless_strict(&root);
        let kept = guard.is_published().expect("reads the guard");
        // Nothing left to set means that they are all still there.
        let changed = policies.apply_counted().changed;
        guard.publish(false).expect("removes the guard");
        let cleaned = clean_unless_strict(&root);
        let restored = policies.apply_counted().changed;
        let _ = delete_tree(Hive::CurrentUser, &subkey);

        assert_eq!(refused, Err("a strict session is active".to_owned()));
        assert!(kept, "the guard stays");
        assert_eq!(changed, 0, "and so do the policies");
        assert_eq!(cleaned, Ok(()));
        assert_ne!(restored, 0, "without the guard they are taken back");
    }

    #[test]
    fn a_missing_parent_is_an_error_and_isnt_created() {
        let sandbox = Sandbox::new("no-parent");
        let data = sandbox.0.join("missing").join("Keitora");
        let error = prepare_data_dir(&data).expect_err("no parent");
        assert!(
            error_chain(&error).contains(&data.display().to_string()),
            "{error}"
        );
        assert!(!sandbox.0.join("missing").exists());
    }

    #[test]
    fn what_is_moved_aside_keeps_its_name_at_the_start() {
        let sandbox = Sandbox::new("name");
        let path = sandbox.0.join("Keitora");
        fs::write(&path, b"x").expect("writes");
        let aside = move_aside(&path).expect("moves");
        let name = aside
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .into_owned();
        let digits = name.strip_prefix("Keitora.moved-").expect("the new name");
        assert_eq!(digits.len(), 16, "{name}");
        assert!(matches!(
            move_aside(&path),
            Err(PrepareError::MoveAside { .. })
        ));
    }
}
