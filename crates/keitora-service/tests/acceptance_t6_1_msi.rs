// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.1, second part: the MSI itself. Test depth:
//! critical. What its custom actions run is tested in `acceptance_t6_1.rs`.
//!
//! # How to run them
//!
//! `just check` has no MSI, so there every test but
//! `the_import_reader_reads_this_test_s_own_imports` prints why it is
//! skipped and passes. CI's MSI job builds one and sets:
//!
//! - `KEITORA_TEST_MSI`: the absolute path of the MSI that `just msi` built,
//!   `target\msi\keitora-<workspace version>-x64.msi`. The static tests then
//!   run; they need no elevation and register nothing: they read the MSI's
//!   database and extract its files with `msiexec /a`.
//! - `KEITORA_CHROME_EXTENSION_ID` and `KEITORA_EDGE_EXTENSION_ID`: the ids
//!   it was built with, which must differ, so that a swap is noticed.
//! - `KEITORA_TEST_MSI_INSTALL=1`: also installs and uninstalls it, for
//!   real, as an administrator. **Only on a computer that is thrown away**:
//!   it plants folders in `C:\ProgramData` and policies in
//!   `HKEY_LOCAL_MACHINE`. It refuses to start where any Keitora is or was
//!   installed, and fails without elevation.
//!
//! `just`, and what `just msi` needs, must be on `PATH`. Run them with
//! `cargo test -p keitora-service --test acceptance_t6_1_msi --
//! --test-threads=1 --nocapture`.
//!
//! # Criteria covered
//!
//! - **M1 The build** refuses missing or invalid extension ids, and names
//!   the MSI after the version:
//!   `building_without_valid_extension_ids_fails_and_makes_no_msi`,
//!   `the_msi_is_a_per_machine_x64_package_named_after_the_version`.
//! - **M2 What is installed**: the three programs, both manifests with their
//!   ids, the licences, a Start menu shortcut, in `Program Files\Keitora`:
//!   `it_installs_the_programs_manifests_and_licences_in_program_files`,
//!   `each_manifest_allows_only_its_store_s_extension`,
//!   `the_start_menu_shortcut_opens_the_app`.
//! - **M3 Release programs**: the service has no console mode, and all three
//!   import only what Windows ships (#300):
//!   `the_installed_service_has_no_console_mode`,
//!   `the_programs_import_only_dlls_windows_ships`,
//!   `the_import_reader_reads_this_test_s_own_imports`.
//! - **M4 The service**: `the_service_is_automatic_not_delayed_and_local_system`.
//! - **M5 The host's registration** (#272):
//!   `the_host_is_registered_for_the_machine_in_the_64_bit_view`.
//! - **M6 Custom actions** run only Keitora's service binary, as `SYSTEM`,
//!   at the right moments (#94, #9, #272):
//!   `custom_actions_run_only_the_service_binary_as_system`,
//!   `the_data_folder_is_prepared_before_the_service_starts`,
//!   `the_policies_are_cleaned_on_uninstall_but_not_on_an_upgrade`.
//! - **M7 Upgrades**: `a_newer_or_equal_version_replaces_and_a_downgrade_is_refused`.
//! - **M8 The real cycle** (#9, #148, #196, #272, #281):
//!   `installing_and_uninstalling_leaves_a_running_service_then_nothing_but_the_data`.
//!
//! # Not covered here
//!
//! - A real upgrade from one version to another: only the tables are
//!   checked. For T-6.6's checklist.
//! - Brave starting the host from Chrome's key, and the browsers
//!   themselves: by hand.
//! - That the MSI itself sets the recovery settings: the service sets them
//!   too at every start, so the cycle only sees the result.
//! - #148's checks from other accounts (a standard user, a batch logon).

#![cfg(test)]

#[path = "acceptance_t5_3/folders.rs"]
#[expect(dead_code, reason = "this file uses part of the folder helpers")]
mod folders;

#[path = "acceptance_t5_1/registry.rs"]
#[expect(dead_code, reason = "this file uses part of the registry helpers")]
mod registry;

#[path = "acceptance_t6_1/msi.rs"]
mod msi;

#[path = "acceptance_t6_1/pe.rs"]
mod pe;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use keitora_service::service::SERVICE_NAME;

use folders::{Scratch, system_tool};
use msi::{Database, find, msi_under_test, named, package};

/// This file's name, for its folders.
const SUITE: &str = "acceptance_t6_1_msi";

/// The environment variables that give `just msi` the extension's ids.
const CHROME_ID_ENV: &str = "KEITORA_CHROME_EXTENSION_ID";
const EDGE_ID_ENV: &str = "KEITORA_EDGE_EXTENSION_ID";

/// The native messaging host's name.
const HOST: &str = "io.github.corneliodev.keitora";

/// The programs the MSI installs.
const APP: &str = "keitora-desktop.exe";
const SERVICE: &str = "keitora-service.exe";
const NMH: &str = "keitora-nmh.exe";
const PROGRAMS: [&str; 3] = [APP, SERVICE, NMH];

/// Each host manifest: its file, the variable with its extension's id, and
/// the key, under `HKEY_LOCAL_MACHINE`, that points at it.
const MANIFESTS: [(&str, &str, &str); 2] = [
    (
        "chrome.json",
        CHROME_ID_ENV,
        r"SOFTWARE\Google\Chrome\NativeMessagingHosts\io.github.corneliodev.keitora",
    ),
    (
        "edge.json",
        EDGE_ID_ENV,
        r"SOFTWARE\Microsoft\Edge\NativeMessagingHosts\io.github.corneliodev.keitora",
    ),
];

/// The custom actions' command lines.
const PREPARE: &str = "--prepare-install";
const CLEAN: &str = "--clean-uninstall";

/// The workspace's version without a pre-release suffix, as MSI has it.
fn numeric_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
        .split(['-', '+'])
        .next()
        .expect("a version")
}

/// Whether the bits `bits` of `value` are all set.
fn has(value: i32, bits: i32) -> bool {
    value & bits == bits
}

// ---------------------------------------------------------------------------
// M1 — the build
// ---------------------------------------------------------------------------

#[test]
fn building_without_valid_extension_ids_fails_and_makes_no_msi() {
    let test = "building_without_valid_extension_ids_fails_and_makes_no_msi";
    if msi_under_test(test).is_none() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the workspace's folder");
    // Every MSI in the output folder and when it was written.
    let built = || -> Vec<_> {
        find(&root.join("target").join("msi"), &|path| {
            path.extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("msi"))
        })
        .into_iter()
        .map(|path| {
            let written = fs::metadata(&path).and_then(|metadata| metadata.modified());
            (path, written.expect("reads when it was written"))
        })
        .collect()
    };
    let before = built();
    let valid = "abcdefghijklmnopabcdefghijklmnop";
    for (broken, other) in [(CHROME_ID_ENV, EDGE_ID_ENV), (EDGE_ID_ENV, CHROME_ID_ENV)] {
        for value in [
            None,
            Some(""),
            Some("__EXTENSION_ID__"),
            // 31 letters, 33 letters, one that isn't from a to p, uppercase.
            Some("abcdefghijklmnopabcdefghijklmno"),
            Some("abcdefghijklmnopabcdefghijklmnopa"),
            Some("abcdefghijklmnopabcdefghijklmnoq"),
            Some("ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP"),
        ] {
            let mut just = Command::new("just");
            just.arg("msi")
                .current_dir(root)
                .env(other, valid)
                .env_remove(broken)
                .stdin(Stdio::null());
            if let Some(value) = value {
                just.env(broken, value);
            }
            let output = just.output().expect("runs just, which must be on PATH");
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                !output.status.success(),
                "`just msi` fails with {broken} = {value:?}: {text}"
            );
            assert!(
                text.contains(broken),
                "it says that {broken} is wrong ({value:?}): {text}"
            );
        }
    }
    assert_eq!(built(), before, "no MSI was written");
}

#[test]
fn the_msi_is_a_per_machine_x64_package_named_after_the_version() {
    let Some(package) = package("the_msi_is_a_per_machine_x64_package_named_after_the_version")
    else {
        return;
    };
    let database = &package.database;
    assert!(
        named(
            &package.msi,
            &format!("keitora-{}-x64.msi", env!("CARGO_PKG_VERSION"))
        ),
        "{}",
        package.msi.display()
    );
    assert_eq!(database.property("ProductName"), "Keitora");
    let version: Vec<&str> = database.property("ProductVersion").split('.').collect();
    let expected: Vec<&str> = numeric_version().split('.').collect();
    assert_eq!(version.get(..3), Some(expected.as_slice()), "the version");
    assert_eq!(
        database.property("ALLUSERS"),
        "1",
        "installed for every user"
    );
    assert!(
        database.summary("7").starts_with("x64;"),
        "a 64-bit package: {}",
        database.summary("7")
    );
    let source: i32 = database.summary("15").parse().expect("a number");
    assert!(!has(source, 8), "it asks for elevation");
}

// ---------------------------------------------------------------------------
// M2 — what is installed
// ---------------------------------------------------------------------------

#[test]
fn it_installs_the_programs_manifests_and_licences_in_program_files() {
    let Some(package) = package("it_installs_the_programs_manifests_and_licences_in_program_files")
    else {
        return;
    };
    let database = &package.database;
    for name in PROGRAMS.into_iter().chain(["chrome.json", "edge.json"]) {
        assert!(package.files.join(name).is_file(), "{name} is installed");
        let component = database.row(
            "Component",
            "Component",
            database.file(name).text("Component_"),
        );
        assert!(
            has(component.number("Attributes"), 256),
            "{name}'s component is 64-bit"
        );
        let folder = database.row("Directory", "Directory", component.text("Directory_"));
        assert_eq!(folder.long_name("DefaultDir"), "Keitora", "{name}'s folder");
        assert!(
            folder
                .text("Directory_Parent")
                .starts_with("ProgramFiles64Folder"),
            "{name} goes in Program Files: {folder:?}"
        );
    }
    let mut licences = String::new();
    for row in database.rows("File") {
        let name = row.long_name("FileName").to_lowercase();
        let extension = name.rsplit('.').next().expect("a name");
        assert!(
            PROGRAMS.contains(&name.as_str())
                || !["exe", "dll", "sys", "ps1", "bat", "cmd", "vbs", "js"].contains(&extension),
            "no other program or script is installed: {name}"
        );
        if name.contains("license") || name.contains("licence") {
            for path in find(&package.files, &|path| named(path, &name)) {
                let bytes = fs::read(&path).expect("reads the licence");
                licences.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
    }
    assert!(licences.contains("MIT License"), "the MIT licence");
    assert!(licences.contains("Apache License"), "the Apache licence");
}

#[test]
fn each_manifest_allows_only_its_store_s_extension() {
    let Some(package) = package("each_manifest_allows_only_its_store_s_extension") else {
        return;
    };
    let mut ids = Vec::new();
    for (name, variable, _) in MANIFESTS {
        let id = std::env::var(variable)
            .unwrap_or_else(|_| panic!("{variable} is the id the MSI was built with"));
        let bytes = fs::read(package.files.join(name)).expect("reads the manifest");
        let manifest: serde_json::Value =
            serde_json::from_slice(&bytes).expect("the manifest is JSON");
        assert_eq!(manifest["name"], HOST, "{name}");
        assert_eq!(manifest["type"], "stdio", "{name}");
        assert_eq!(manifest["path"], NMH, "{name}: next to the manifest");
        assert_eq!(
            manifest["allowed_origins"],
            serde_json::json!([format!("chrome-extension://{id}/")]),
            "{name} allows the extension of {variable} and nothing else"
        );
        ids.push(id);
    }
    assert_ne!(ids[0], ids[1], "test setup: build with two different ids");
}

#[test]
fn the_start_menu_shortcut_opens_the_app() {
    let Some(package) = package("the_start_menu_shortcut_opens_the_app") else {
        return;
    };
    let database = &package.database;
    let app = database.file(APP).text("Component_");
    let shortcut = database
        .rows("Shortcut")
        .iter()
        .find(|row| {
            // Advertised shortcuts name a feature and open the key file of
            // their component.
            database.is_path_of(row.text("Target"), APP)
                || (!row.text("Target").starts_with('[') && row.text("Component_") == app)
        })
        .expect("a shortcut to the app");
    assert_eq!(shortcut.long_name("Name"), "Keitora");
    assert_eq!(shortcut.text("Arguments"), "");
    let mut folder = shortcut.text("Directory_");
    while folder != "ProgramMenuFolder" {
        folder = database
            .row("Directory", "Directory", folder)
            .text("Directory_Parent");
        assert!(!folder.is_empty(), "it is in the Start menu: {shortcut:?}");
    }
}

// ---------------------------------------------------------------------------
// M3 — release programs
// ---------------------------------------------------------------------------

#[test]
fn the_installed_service_has_no_console_mode() {
    let Some(package) = package("the_installed_service_has_no_console_mode") else {
        return;
    };
    let scratch = Scratch::new(SUITE, "no-console");
    let output = Command::new(package.files.join(SERVICE))
        .args(["--console", "--data-dir"])
        .arg(scratch.path("data"))
        .stdin(Stdio::null())
        .output()
        .expect("runs the MSI's service program");
    assert_eq!(output.status.code(), Some(2), "it is rejected: {output:?}");
    assert!(!scratch.path("data").exists(), "nothing is created");
}

/// What keeps `dll` from being one that Windows ships: the Visual C++
/// runtime, found in `System32` only where its redistributable is
/// installed, or a DLL that isn't there at all.
fn not_windows_own(dll: &str) -> bool {
    const REDISTRIBUTABLE: [&str; 8] = [
        "vcruntime",
        "msvcp",
        "msvcr1",
        "concrt",
        "vccorlib",
        "vcomp",
        "mfc",
        "ucrtbase",
    ];
    if dll.starts_with("api-ms-win-") || dll.starts_with("ext-ms-") {
        return false;
    }
    REDISTRIBUTABLE.iter().any(|name| dll.starts_with(name)) || !system_tool(dll).is_file()
}

#[test]
fn the_programs_import_only_dlls_windows_ships() {
    let Some(package) = package("the_programs_import_only_dlls_windows_ships") else {
        return;
    };
    for program in PROGRAMS {
        let imported = pe::imported_dlls(&package.files.join(program));
        assert!(!imported.is_empty(), "{program} imports something");
        let foreign: Vec<_> = imported.iter().filter(|dll| not_windows_own(dll)).collect();
        assert!(
            foreign.is_empty(),
            "{program} needs DLLs that Windows doesn't ship: {foreign:?} (link the C runtime \
             statically, #300)"
        );
    }
}

#[test]
fn the_import_reader_reads_this_test_s_own_imports() {
    let this = std::env::current_exe().expect("this test's program");
    let imported = pe::imported_dlls(&this);
    assert!(
        imported.iter().any(|dll| dll == "kernel32.dll"),
        "{imported:?}"
    );
    assert!(!not_windows_own("kernel32.dll"));
    assert!(!not_windows_own("api-ms-win-core-synch-l1-2-0.dll"));
    assert!(not_windows_own("vcruntime140.dll"));
    assert!(not_windows_own("zq-t6-1-missing.dll"));
}

// ---------------------------------------------------------------------------
// M4, M5 — the service and the host
// ---------------------------------------------------------------------------

#[test]
fn the_service_is_automatic_not_delayed_and_local_system() {
    let Some(package) = package("the_service_is_automatic_not_delayed_and_local_system") else {
        return;
    };
    let database = &package.database;
    let [service] = database.rows("ServiceInstall") else {
        panic!("one service: {:?}", database.rows("ServiceInstall"));
    };
    assert_eq!(service.text("Name"), SERVICE_NAME);
    assert_eq!(
        service.number("ServiceType"),
        0x10,
        "a process of its own, not interactive"
    );
    assert_eq!(service.number("StartType"), 2, "Automatic");
    assert!(
        ["", "LocalSystem"].contains(&service.text("StartName")),
        "{service:?}"
    );
    assert_eq!(service.text("Arguments"), "", "no arguments");
    let program = database.file(SERVICE);
    let component = service.text("Component_");
    assert_eq!(program.text("Component_"), component);
    assert_eq!(
        database
            .row("Component", "Component", component)
            .text("KeyPath"),
        program.text("File"),
        "the service runs {SERVICE}"
    );
    assert!(
        !database.rows("MsiServiceConfig").iter().any(|row| {
            // SERVICE_CONFIG_DELAYED_AUTO_START
            row.number("ConfigType") == 3 && row.text("Argument") != "0"
        }),
        "not a delayed start: it opens the store as early as it can at boot"
    );
    let events = database
        .rows("ServiceControl")
        .iter()
        .filter(|row| row.text("Name") == SERVICE_NAME)
        .fold(0, |events, row| events | row.number("Event"));
    assert!(has(events, 0x01), "started by the installation");
    assert!(has(events, 0x20), "stopped by the uninstallation");
    assert!(has(events, 0x80), "deleted by the uninstallation");
}

#[test]
fn the_host_is_registered_for_the_machine_in_the_64_bit_view() {
    let Some(package) = package("the_host_is_registered_for_the_machine_in_the_64_bit_view") else {
        return;
    };
    let database = &package.database;
    for (manifest, _, key) in MANIFESTS {
        let row = database
            .rows("Registry")
            .iter()
            .find(|row| row.text("Key").eq_ignore_ascii_case(key) && row.text("Name").is_empty())
            .unwrap_or_else(|| panic!("{key} has a default value"));
        assert_eq!(row.number("Root"), 2, "under HKEY_LOCAL_MACHINE: {row:?}");
        assert!(
            database.is_path_of(row.text("Value"), manifest),
            "it is the path of {manifest}: {row:?}"
        );
        let component = database.row("Component", "Component", row.text("Component_"));
        assert!(
            has(component.number("Attributes"), 256),
            "in the 64-bit view: {component:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// M6 — custom actions
// ---------------------------------------------------------------------------

/// The kinds of custom action (the low bits of its type).
const EXE_IN_MSI: i32 = 2;
const EXE_INSTALLED: i32 = 18;
const SET_FOLDER: i32 = 35;
const SET_PROPERTY: i32 = 51;

fn kind(custom_action: &msi::Row) -> i32 {
    custom_action.number("Type") & 0x3f
}

/// The name of the one custom action whose command line is `argument`.
fn action(database: &Database, argument: &str) -> String {
    let found: Vec<_> = database
        .rows("CustomAction")
        .iter()
        .filter(|row| {
            [EXE_IN_MSI, EXE_INSTALLED].contains(&kind(row))
                && row.text("Target").trim() == argument
        })
        .collect();
    let [action] = found.as_slice() else {
        panic!("one custom action runs {argument}: {found:?}");
    };
    action.text("Action").to_owned()
}

#[test]
fn custom_actions_run_only_the_service_binary_as_system() {
    let Some(package) = package("custom_actions_run_only_the_service_binary_as_system") else {
        return;
    };
    let database = &package.database;
    let size = fs::metadata(package.files.join(SERVICE))
        .expect("the service program")
        .len()
        .to_string();
    for row in database.rows("CustomAction") {
        let source = row.text("Source");
        match kind(row) {
            // These run nothing.
            SET_PROPERTY | SET_FOLDER => continue,
            EXE_INSTALLED => assert_eq!(source, database.file(SERVICE).text("File"), "{row:?}"),
            EXE_IN_MSI => assert_eq!(
                database.row("Binary", "Name", source).text("Data"),
                size,
                "the embedded program is {SERVICE}: {row:?}"
            ),
            _ => panic!("not a custom action that runs {SERVICE}: {row:?}"),
        }
        assert!(
            [PREPARE, CLEAN].contains(&row.text("Target").trim()),
            "it runs one of the installer's modes: {row:?}"
        );
        // msidbCustomActionTypeInScript and NoImpersonate.
        assert!(
            has(row.number("Type"), 0x400 | 0x800),
            "deferred, and as SYSTEM rather than as the user: {row:?}"
        );
        // msidbCustomActionTypeAsync.
        assert!(
            !has(row.number("Type"), 0x80),
            "the installer waits for it: {row:?}"
        );
    }
}

#[test]
fn the_data_folder_is_prepared_before_the_service_starts() {
    let Some(package) = package("the_data_folder_is_prepared_before_the_service_starts") else {
        return;
    };
    let database = &package.database;
    let prepare = action(database, PREPARE);
    let row = database.row("CustomAction", "Action", &prepare);
    assert!(
        !has(row.number("Type"), 0x100) && !has(row.number("Type"), 0x200),
        "it runs in the installation, not only on rollback or at commit: {row:?}"
    );
    for scenario in ["install", "upgrade"] {
        assert!(
            database.holds(scenario, &prepare),
            "it runs in the scenario {scenario}"
        );
    }
    for scenario in ["uninstall", "replaced"] {
        assert!(
            !database.holds(scenario, &prepare),
            "it doesn't run in the scenario {scenario}"
        );
    }
    let sequence = database.sequence(&prepare);
    assert!(sequence > database.sequence("InstallInitialize"));
    assert!(
        sequence < database.sequence("StartServices"),
        "before the service first starts"
    );
    if kind(row) == EXE_INSTALLED {
        assert!(
            sequence > database.sequence("InstallFiles"),
            "once the program it runs is installed"
        );
    }
}

#[test]
fn the_policies_are_cleaned_on_uninstall_but_not_on_an_upgrade() {
    let Some(package) = package("the_policies_are_cleaned_on_uninstall_but_not_on_an_upgrade")
    else {
        return;
    };
    let database = &package.database;
    let clean = action(database, CLEAN);
    let row = database.row("CustomAction", "Action", &clean);
    assert!(
        database.holds("uninstall", &clean),
        "it runs when the user uninstalls Keitora"
    );
    for scenario in ["replaced", "install", "upgrade", "repair"] {
        assert!(
            !database.holds(scenario, &clean),
            "it doesn't run in the scenario {scenario} (`replaced`: a newer version removes this \
             one)"
        );
    }
    let sequence = database.sequence(&clean);
    assert!(
        sequence > database.sequence("StopServices"),
        "once the service is stopped, so that it can't set them again"
    );
    assert!(sequence < database.sequence("InstallFinalize"));
    if kind(row) == EXE_INSTALLED {
        assert!(
            sequence < database.sequence("RemoveFiles"),
            "while the program it runs is still there"
        );
    }
}

// ---------------------------------------------------------------------------
// M7 — upgrades
// ---------------------------------------------------------------------------

#[test]
fn a_newer_or_equal_version_replaces_and_a_downgrade_is_refused() {
    let Some(package) = package("a_newer_or_equal_version_replaces_and_a_downgrade_is_refused")
    else {
        return;
    };
    let database = &package.database;
    let code = database.property("UpgradeCode");
    assert!(code.len() == 38 && code.starts_with('{'), "a GUID: {code}");
    // Written in the sources, so it is the same in every version, rather
    // than made up by a build.
    let bare = code.trim_matches(['{', '}']).to_lowercase();
    let installer = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\installer");
    let sources = find(&installer, &|path| {
        path.extension().is_some_and(|extension| {
            ["wxs", "wxi", "wixproj"]
                .iter()
                .any(|name| extension == *name)
        })
    });
    assert!(
        sources.iter().any(|path| fs::read_to_string(path)
            .expect("reads a source")
            .to_lowercase()
            .contains(&bare)),
        "{code} is written in the installer's sources: {sources:?}"
    );

    let version = database.property("ProductVersion");
    let related: Vec<_> = database
        .rows("Upgrade")
        .iter()
        .filter(|row| row.text("UpgradeCode").eq_ignore_ascii_case(code))
        .collect();
    // msidbUpgradeAttributesOnlyDetect.
    let (newer, older): (Vec<_>, Vec<_>) = related
        .into_iter()
        .partition(|row| has(row.number("Attributes"), 0x2));
    assert!(
        older.iter().any(|row| {
            // msidbUpgradeAttributesVersionMaxInclusive.
            row.text("VersionMax") == version && has(row.number("Attributes"), 0x200)
        }),
        "an older version, or another beta of this one, is replaced: {older:?}"
    );
    let [newer] = newer.as_slice() else {
        panic!("one row detects a newer version: {newer:?}");
    };
    assert!(
        newer.text("VersionMin") == version
            && newer.text("VersionMax").is_empty()
            // msidbUpgradeAttributesVersionMinInclusive.
            && !has(newer.number("Attributes"), 0x100),
        "only newer versions count as a downgrade: {newer:?}"
    );
    assert!(
        database.rows("LaunchCondition").iter().any(|row| {
            let condition = format!("launch: {}", row.text("Condition"));
            !database.holds("downgrade", &condition) && database.holds("upgrade", &condition)
        }),
        "with a newer version installed, the installation is refused"
    );
    assert!(
        database.sequence("FindRelatedProducts") < database.sequence("LaunchConditions"),
        "it looks for a newer version before it decides"
    );
    assert!(
        database.sequence("RemoveExistingProducts") < database.sequence("InstallServices"),
        "the old version's service is deleted before the new one's is created"
    );
}

// ---------------------------------------------------------------------------
// M8 — installing and uninstalling
// ---------------------------------------------------------------------------

mod cycle {
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::thread;
    use std::time::{Duration, Instant};

    use keitora_service::policies::{BrowserPolicies, PolicyRoot};
    use keitora_service::recovery::SCM_CONFIG;
    use keitora_service::store::DB_FILE_NAME;
    use keitora_service::{error_chain, pipe};
    use keitora_sys::registry::{Access, Hive, Key, REG_SZ};
    use windows_service::service::{
        Service, ServiceAccess, ServiceAction, ServiceActionType, ServiceFailureResetPeriod,
        ServiceState, ServiceType,
    };
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

    use super::*;
    use crate::folders::{
        ADMINISTRATORS, SYSTEM, assert_data_folder_dacl, is_elevated, junction, own_sid, security,
        set_owner_to_this_user,
    };
    use crate::msi::{INSTALL_ENV, Package, install_requested, log_tail, msiexec};
    use crate::registry::{
        BRAVE, CHROME, RECORD, Reg, both_ids, cws_entry, forcelist, local_machine_policies, reg,
        values_at,
    };

    /// How long the SCM and the service may take to settle.
    const SETTLE: Duration = Duration::from_secs(60);

    /// `ERROR_SERVICE_DOES_NOT_EXIST`.
    const NO_SUCH_SERVICE: i32 = 1060;

    /// `INTERACTIVE`.
    const INTERACTIVE: &str = "S-1-5-4";

    /// A file planted in the data folder, to follow it around.
    const PLANTED: &str = "zq-t6-1-planted.txt";

    /// The scheduled task that reads the pipe as `SYSTEM`.
    const TASK_NAME: &str = "Keitora-test-t6-1";

    /// Writes the pipe's owner, group and DACL next to the script itself.
    const PIPE_SCRIPT: &str = r"
$ErrorActionPreference = 'Stop'
$sid = [System.Security.Principal.SecurityIdentifier]
# Every read takes a waiting instance of the pipe, which the service replaces
# a moment later: until then Windows answers that the pipe is busy.
for ($attempt = 1; $attempt -le 20; $attempt++) {
    try { $acl = Get-Acl -LiteralPath '\\.\pipe\keitora'; break } catch { $failure = $_; Start-Sleep -Milliseconds 250 }
}
$lines = try {
    if (-not $acl) { throw $failure }
    'owner ' + $acl.GetOwner($sid).Value
    'group ' + $acl.GetGroup($sid).Value
    foreach ($rule in $acl.GetAccessRules($true, $true, $sid)) {
        'ace {0} {1} {2:x}' -f $rule.AccessControlType, $rule.IdentityReference.Value, [int]$rule.FileSystemRights
    }
} catch { 'error ' + $_ }
[System.IO.File]::WriteAllLines($PSScriptRoot + '\pipe.tmp', [string[]]$lines)
Move-Item -LiteralPath ($PSScriptRoot + '\pipe.tmp') -Destination ($PSScriptRoot + '\pipe.txt')
";

    fn folder(variable: &str) -> PathBuf {
        PathBuf::from(std::env::var_os(variable).unwrap_or_else(|| panic!("{variable} is set")))
    }

    fn data_dir() -> PathBuf {
        folder("ProgramData").join("Keitora")
    }

    fn program_dir() -> PathBuf {
        folder("ProgramW6432").join("Keitora")
    }

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < SETTLE, "{what}, {SETTLE:?} later");
            thread::sleep(Duration::from_millis(200));
        }
    }

    /// The installed service; `None` if there is none.
    fn service() -> Option<Service> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
            .expect("connects to the SCM");
        let access =
            ServiceAccess::QUERY_CONFIG | ServiceAccess::QUERY_STATUS | ServiceAccess::STOP;
        match manager.open_service(SERVICE_NAME, access) {
            Ok(service) => Some(service),
            Err(windows_service::Error::Winapi(error))
                if error.raw_os_error() == Some(NO_SUCH_SERVICE) =>
            {
                None
            }
            Err(error) => panic!("opens the service: {}", error_chain(&error)),
        }
    }

    fn state(service: &Service) -> ServiceState {
        service
            .query_status()
            .expect("reads the service's status")
            .current_state
    }

    /// Whether `subkey` of `HKEY_LOCAL_MACHINE` exists, in the 64-bit view.
    fn machine_key_exists(subkey: &str) -> bool {
        Key::open(Hive::LocalMachine, subkey, Access::Read)
            .expect("opens a machine key")
            .is_some()
    }

    /// The default value, a `REG_SZ`, of a key of `HKEY_LOCAL_MACHINE`.
    fn machine_default(subkey: &str) -> String {
        let value = Key::open(Hive::LocalMachine, subkey, Access::Read)
            .expect("opens a machine key")
            .unwrap_or_else(|| panic!("{subkey} exists"))
            .query("")
            .expect("reads its default value")
            .unwrap_or_else(|| panic!("{subkey} has a default value"));
        assert_eq!(value.kind, REG_SZ, "{subkey}");
        let units: Vec<u16> = value
            .data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
            .trim_end_matches('\0')
            .to_owned()
    }

    fn shortcuts() -> Vec<PathBuf> {
        let menu = folder("ProgramData").join(r"Microsoft\Windows\Start Menu\Programs");
        find(&menu, &|path| named(path, "Keitora.lnk"))
    }

    /// What is in `C:\ProgramData` besides the data folder that `wanted`
    /// accepts: what an installation moved aside.
    fn aside(wanted: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        fs::read_dir(folder("ProgramData"))
            .expect("lists C:\\ProgramData")
            .map(|entry| entry.expect("an entry").path())
            .find(|path| *path != data_dir() && wanted(path))
    }

    /// This computer during the cycle. However the test ends, dropping it
    /// uninstalls the MSI and removes what the test planted.
    struct Machine {
        package: &'static Package,
        planted: RefCell<Vec<PathBuf>>,
    }

    impl Machine {
        fn install(&self, round: &str) {
            let log = format!("install-{round}");
            let code = msiexec("/i", &self.package.msi, &OsString::new(), &log);
            assert_eq!(code, 0, "{round}: installs: {}", log_tail(&log));
        }

        fn uninstall(&self, round: &str) {
            let log = format!("uninstall-{round}");
            let code = msiexec("/x", &self.package.msi, &OsString::new(), &log);
            assert_eq!(code, 0, "{round}: uninstalls: {}", log_tail(&log));
        }

        fn remember(&self, planted: &Path) {
            self.planted.borrow_mut().push(planted.to_path_buf());
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // A failure's cause is already reported; this does what it can.
            // 1605 (not installed) is the normal answer after a full cycle.
            let _ = msiexec("/x", &self.package.msi, &OsString::new(), "cleanup");
            let _ = BrowserPolicies::new(PolicyRoot::local_machine()).restore();
            for (key, name) in [
                (CHROME, "IncognitoModeAvailability"),
                (BRAVE, "HomepageLocation"),
            ] {
                let _ = reg(&[
                    "delete",
                    &format!(r"HKEY_LOCAL_MACHINE\{key}"),
                    "/v",
                    name,
                    "/f",
                ]);
            }
            for path in self.planted.take() {
                // `remove_dir` removes a junction itself, not its target.
                if fs::remove_dir(&path).is_err() {
                    let _ = fs::remove_dir_all(&path);
                }
            }
            let _ = fs::remove_dir_all(data_dir());
        }
    }

    /// The service runs, as the SCM should have it and from the MSI's
    /// files, and its engine started on a data folder it trusts.
    fn assert_installed(package: &Package, round: &str) {
        let service = service().unwrap_or_else(|| panic!("{round}: the service is installed"));
        wait_until(&format!("{round}: the service runs"), || {
            state(&service) == ServiceState::Running
        });
        let config = service.query_config().expect("reads its configuration");
        assert_eq!(config.service_type, ServiceType::OWN_PROCESS, "{round}");
        assert_eq!(config.start_type, SCM_CONFIG.start_type, "{round}");
        assert_eq!(
            config.account_name,
            Some(OsString::from("LocalSystem")),
            "{round}"
        );
        let values = values_at(&format!(
            r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\{SERVICE_NAME}"
        ));
        let value = |name: &str| {
            values
                .iter()
                .find(|(found, _)| found.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        };
        let quoted = format!("\"{}\"", program_dir().join(SERVICE).display());
        match value("ImagePath") {
            Some(Reg::Other { data, .. } | Reg::Sz(data)) => assert!(
                data.trim_end().eq_ignore_ascii_case(&quoted),
                "{round}: the quoted path of the program, with no arguments: {data}"
            ),
            other => panic!("{round}: no ImagePath: {other:?}"),
        }
        assert!(
            matches!(value("DelayedAutostart"), None | Some(Reg::Dword(0))),
            "{round}: not a delayed start"
        );

        let restarts: Vec<_> = SCM_CONFIG
            .restart_delays
            .iter()
            .map(|&delay| ServiceAction {
                action_type: ServiceActionType::Restart,
                delay,
            })
            .collect();
        wait_until(&format!("{round}: the recovery settings are set"), || {
            let actions = service
                .get_failure_actions()
                .expect("reads its failure actions");
            actions.actions.as_ref() == Some(&restarts)
                && actions.reset_period
                    == ServiceFailureResetPeriod::After(SCM_CONFIG.failure_reset_period)
                && service
                    .get_failure_actions_on_non_crash_failures()
                    .expect("reads its failure actions flag")
                    == SCM_CONFIG.failure_actions_on_non_crash_failures
        });

        for name in PROGRAMS {
            assert!(
                fs::read(program_dir().join(name)).expect("the program is installed")
                    == fs::read(package.files.join(name)).expect("the MSI's program"),
                "{round}: {name} is the MSI's"
            );
        }
        for (manifest, _, key) in MANIFESTS {
            let path = PathBuf::from(machine_default(key));
            assert_eq!(
                fs::canonicalize(&path).expect("the registered manifest exists"),
                fs::canonicalize(program_dir().join(manifest)).expect("the manifest is installed"),
                "{round}: {key}"
            );
        }
        assert_eq!(shortcuts().len(), 1, "{round}: one Start menu shortcut");

        // The engine opens the store only in a data folder it trusts.
        wait_until(&format!("{round}: the service creates its store"), || {
            data_dir().join(DB_FILE_NAME).is_file()
        });
        let metadata = fs::symlink_metadata(data_dir()).expect("the data folder exists");
        assert!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "{round}: the data folder is a plain folder"
        );
        assert_data_folder_dacl(&data_dir(), "the installed service's data folder");
    }

    /// Nothing is left but the data folder, with its database.
    fn assert_uninstalled(round: &str) {
        wait_until(&format!("{round}: the service is deleted"), || {
            service().is_none()
        });
        assert!(
            !program_dir().exists(),
            "{round}: no program files are left"
        );
        for (_, _, key) in MANIFESTS {
            assert!(!machine_key_exists(key), "{round}: {key} is deleted");
        }
        assert!(
            !machine_key_exists(r"SOFTWARE\Keitora"),
            "{round}: Keitora's own key is deleted"
        );
        assert!(shortcuts().is_empty(), "{round}: no shortcut is left");
        assert!(
            data_dir().join(DB_FILE_NAME).is_file(),
            "{round}: the history and settings are kept"
        );
    }

    /// The pipe's owner, group and DACL, as `SYSTEM` reads them: this
    /// process may not be interactive, and then the DACL shuts it out.
    fn assert_pipe_security(scratch: &Scratch) {
        assert_eq!(pipe::PIPE_NAME, r"\\.\pipe\keitora");
        let script = scratch.path("pipe.ps1");
        let answer = scratch.path("pipe.txt");
        fs::write(&script, PIPE_SCRIPT).expect("writes the script");
        let schtasks = |args: &[&str]| {
            Command::new(system_tool("schtasks.exe"))
                .args(args)
                .stdin(Stdio::null())
                .output()
                .expect("runs schtasks")
        };
        let command = format!(
            "powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\"",
            script.display()
        );
        let created = schtasks(&[
            "/Create", "/F", "/TN", TASK_NAME, "/RU", "SYSTEM", "/SC", "ONCE", "/ST", "00:00",
            "/TR", &command,
        ]);
        assert!(created.status.success(), "test setup: {created:?}");
        let started = schtasks(&["/Run", "/TN", TASK_NAME]);
        let start = Instant::now();
        while !answer.is_file() && start.elapsed() < SETTLE {
            thread::sleep(Duration::from_millis(200));
        }
        let _ = schtasks(&["/Delete", "/F", "/TN", TASK_NAME]);
        assert!(started.status.success(), "test setup: {started:?}");

        let text = fs::read_to_string(&answer).expect("test setup: SYSTEM read the pipe");
        let mut lines: Vec<&str> = text.lines().collect();
        lines.sort_unstable();
        let [system, interactive, group, owner] = lines.as_slice() else {
            panic!("exactly two entries, a group and an owner: {text}");
        };
        // Sorted: `S-1-5-18` comes before `S-1-5-4`.
        assert_eq!(*system, format!("ace Allow {SYSTEM} 1f01ff"), "{text}");
        assert_eq!(
            *interactive,
            format!("ace Allow {INTERACTIVE} 12019b"),
            "{text}"
        );
        assert_eq!(*group, format!("group {SYSTEM}"), "{text}");
        assert!(
            [format!("owner {SYSTEM}"), format!("owner {ADMINISTRATORS}")]
                .contains(&(*owner).to_owned()),
            "release clients trust the pipe (#196): {text}"
        );
    }

    /// Stops the service, leaves the policies as if it had been stopped in
    /// the middle of a website session, and returns what an uninstallation
    /// must bring back.
    fn leave_policies_behind() -> Vec<(String, Vec<(String, Reg)>)> {
        let service = service().expect("the service is installed");
        service.stop().expect("stops the service");
        wait_until("the service stops", || {
            state(&service) == ServiceState::Stopped
        });
        // An administrator's policies: one the service overwrites, one it
        // never touches.
        for (key, name, kind, data) in [
            (CHROME, "IncognitoModeAvailability", "REG_DWORD", "2"),
            (BRAVE, "HomepageLocation", "REG_SZ", "https://example.com/"),
        ] {
            let path = format!(r"HKEY_LOCAL_MACHINE\{key}");
            let set = reg(&["add", &path, "/v", name, "/t", kind, "/d", data, "/f"]);
            assert!(set.status.success(), "test setup: {set:?}");
        }
        let before = local_machine_policies();
        let policies = BrowserPolicies::new(PolicyRoot::local_machine());
        policies.apply().expect("test setup: sets the policies");
        policies
            .ensure_forcelist(&both_ids())
            .expect("test setup: adds the force-install entries");
        assert!(machine_key_exists(RECORD), "test setup: recorded");
        assert!(
            values_at(&format!(r"HKEY_LOCAL_MACHINE\{}", forcelist(BRAVE)))
                .iter()
                .any(|(_, value)| *value == Reg::Sz(cws_entry())),
            "test setup: force-installed"
        );
        assert_ne!(local_machine_policies(), before, "test setup: changed");
        before
    }

    /// One test, because its rounds share the computer and must run in
    /// order.
    #[test]
    fn installing_and_uninstalling_leaves_a_running_service_then_nothing_but_the_data() {
        let test = "installing_and_uninstalling_leaves_a_running_service_then_nothing_but_the_data";
        if !install_requested() {
            eprintln!("skipped {test}: {INSTALL_ENV} isn't 1 (only on a disposable computer)");
            return;
        }
        assert!(
            is_elevated(),
            "{INSTALL_ENV}=1 needs an elevated process, to install an MSI"
        );
        let package = package(test).expect("an MSI, or the call fails");
        // Before anything is changed or would be cleaned up.
        assert!(
            service().is_none()
                && !data_dir().exists()
                && !program_dir().exists()
                && !machine_key_exists(r"SOFTWARE\Keitora"),
            "Keitora is or was installed on this computer: run this only on a disposable one"
        );
        let scratch = Scratch::new(SUITE, "cycle");
        let machine = Machine {
            package,
            planted: RefCell::new(Vec::new()),
        };

        // Round 1: a standard user created the data folder beforehand (#9).
        let round = "user-owned folder";
        fs::create_dir(data_dir()).expect("test setup: creates the data folder");
        fs::write(data_dir().join(PLANTED), b"planted").expect("test setup: plants a file");
        set_owner_to_this_user(&data_dir());
        assert_eq!(security(&data_dir()).owner, own_sid(), "test setup");
        machine.install(round);
        assert_installed(package, round);
        assert!(
            !data_dir().join(PLANTED).exists(),
            "{round}: a fresh data folder"
        );
        let moved = aside(|path| path.join(PLANTED).is_file())
            .expect("the user's folder was moved aside, not deleted");
        machine.remember(&moved);
        assert_eq!(
            fs::read(moved.join(PLANTED)).expect("reads the planted file"),
            b"planted"
        );
        assert_pipe_security(&scratch);
        let policies = leave_policies_behind();
        machine.uninstall(round);
        assert_uninstalled(round);
        assert_eq!(
            local_machine_policies(),
            policies,
            "{round}: uninstalling brings back the browser policies"
        );
        assert!(moved.join(PLANTED).is_file(), "{round}: still there");

        // Round 2: installed again over its own data, and uninstalled while
        // it runs.
        let round = "kept data";
        let kept = data_dir().join("zq-t6-1-kept.txt");
        fs::write(&kept, b"kept").expect("test setup: marks the data folder");
        machine.install(round);
        assert_installed(package, round);
        assert_eq!(
            fs::read(&kept).expect("the data folder was kept"),
            b"kept",
            "{round}"
        );
        machine.uninstall(round);
        assert_uninstalled(round);
        assert!(kept.is_file(), "{round}: the data is kept again");

        // Round 3: a junction in the data folder's place.
        let round = "junction";
        fs::remove_dir_all(data_dir()).expect("test setup: removes the data folder");
        let target = scratch.folder("target");
        junction(&data_dir(), &target);
        machine.install(round);
        assert_installed(package, round);
        assert_eq!(
            fs::read_dir(&target).expect("lists the target").count(),
            0,
            "{round}: nothing is written where it leads"
        );
        let real = fs::canonicalize(&target).expect("the target exists");
        let moved = aside(|path| {
            fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
                && fs::canonicalize(path).is_ok_and(|leads| leads == real)
        })
        .expect("the junction was moved aside, not deleted");
        machine.remember(&moved);
        machine.uninstall(round);
        assert_uninstalled(round);
    }
}
