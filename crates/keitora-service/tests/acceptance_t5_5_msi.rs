// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.5, second part: the MSI refuses to uninstall,
//! repair, change or upgrade Keitora while a strict session is active. Test
//! depth: critical. The service's side, and the names both share, are in
//! `acceptance_t5_5.rs`.
//!
//! # How to run them
//!
//! As `acceptance_t6_1_msi.rs`, whose environment variables they share:
//! without `KEITORA_TEST_MSI` they print why they are skipped and pass, and
//! the install cycle also needs `KEITORA_TEST_MSI_INSTALL=1` and elevation,
//! **only on a computer that is thrown away**. After that file's tests, as
//! both need a computer without Keitora:
//! `cargo test -p keitora-service --test acceptance_t5_5_msi --
//! --test-threads=1 --nocapture`. The cycle takes about five minutes: it
//! waits for a strict session of three to end.
//!
//! # Criteria covered
//!
//! - **U1 Where it looks**: the service's value in the 64-bit view, into a
//!   property that reaches the elevated part of the installation:
//!   `it_reads_the_service_s_value_into_a_secure_property`.
//! - **U2 When it looks**: at every UI level, before anything is changed:
//!   `it_looks_and_decides_before_anything_is_changed`.
//! - **U3 What it refuses** with the value there, and allows without it. A
//!   first installation is always allowed:
//!   `a_strict_session_refuses_everything_but_a_first_installation`.
//! - **U4 The message**, in English and Spanish:
//!   `the_message_says_why_and_what_to_do_in_both_languages`.
//! - **U5 The real cycle**, also with the service stopped and with
//!   properties meant to switch the guard off:
//!   `the_msi_is_refused_until_the_strict_session_ends`. T-6.9 added to it:
//!   the service refuses a stop request during the strict session and accepts
//!   it before and after (#298); the MSI's second check refuses on its own
//!   (#298); the Safe Mode keys are there while Keitora is installed, and the
//!   service puts them back when it starts (#297); Keitora can be uninstalled
//!   when its service program is missing.
//!
//! # Not covered here
//!
//! - A real upgrade during a strict session: it needs a second version. Its
//!   condition and order are in U2 and U3. For T-6.6's checklist.
//! - The message on the screen, from Settings and from the MSI itself: by
//!   hand (SM-40).
//! - An administrator who deletes the value or edits the MSI: an accepted
//!   limitation.

#![cfg(test)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses only the client")]
mod harness;

#[path = "acceptance_t5_3/folders.rs"]
#[expect(dead_code, reason = "this file uses part of the folder helpers")]
mod folders;

#[path = "acceptance_t5_1/registry.rs"]
#[expect(dead_code, reason = "this file uses part of the registry helpers")]
mod registry;

#[path = "acceptance_t6_1/machine.rs"]
mod machine;

#[path = "acceptance_t6_1/msi.rs"]
#[expect(dead_code, reason = "this file uses part of the MSI helpers")]
mod msi;

#[path = "acceptance_t6_9/safe_boot.rs"]
mod safe_boot;

use keitora_service::uninstall_guard::{GUARD_KEY, GUARD_VALUE};

use msi::{Database, Package, Properties, Row, evaluate, package, properties};

/// What the registry search makes of the `REG_DWORD` 1.
const FOUND: &str = "#1";

/// A product code that isn't Keitora's.
const SOME_PRODUCT: &str = "{11111111-2222-3333-4444-555555555555}";

/// The search for the service's value.
fn locator(database: &Database) -> &Row {
    let found: Vec<_> = database
        .rows("RegLocator")
        .iter()
        .filter(|row| {
            row.text("Key").eq_ignore_ascii_case(GUARD_KEY)
                && row.text("Name").eq_ignore_ascii_case(GUARD_VALUE)
        })
        .collect();
    let [locator] = found.as_slice() else {
        panic!(r"the MSI searches once for {GUARD_KEY}\{GUARD_VALUE}: {found:?}");
    };
    locator
}

/// The property that search sets.
fn guard_property(database: &Database) -> &str {
    let signature = locator(database).text("Signature_");
    database
        .row("AppSearch", "Signature_", signature)
        .text("Property")
}

// ---------------------------------------------------------------------------
// U1, U2 — where and when it looks
// ---------------------------------------------------------------------------

#[test]
fn it_reads_the_service_s_value_into_a_secure_property() {
    let Some(package) = package("it_reads_the_service_s_value_into_a_secure_property") else {
        return;
    };
    let database = &package.database;
    let locator = locator(database);
    assert_eq!(locator.number("Root"), 2, "HKEY_LOCAL_MACHINE: {locator:?}");
    // msidbLocatorTypeRawValue and msidbLocatorType64bit.
    assert_eq!(locator.number("Type"), 2 | 16, "{locator:?}");
    let property = guard_property(database);
    assert_eq!(property, property.to_uppercase(), "a public property");
    assert!(
        database
            .property("SecureCustomProperties")
            .split(';')
            .any(|secure| secure == property),
        "{property} reaches the elevated part of an installation with a user interface"
    );
    assert_eq!(database.property(property), "", "it has no default value");
}

#[test]
fn it_looks_and_decides_before_anything_is_changed() {
    let Some(package) = package("it_looks_and_decides_before_anything_is_changed") else {
        return;
    };
    let database = &package.database;
    // Windows Installer doesn't search again after a user interface that has
    // its own sequence, so both must.
    for table in ["InstallUISequence", "InstallExecuteSequence"] {
        let [search, related, decide] = ["AppSearch", "FindRelatedProducts", "LaunchConditions"]
            .map(|action| {
                let row = database.row(table, "Action", action);
                assert_eq!(row.text("Condition"), "", "{table}: always runs: {row:?}");
                row.number("Sequence")
            });
        assert!(
            0 < search && search < decide && 0 < related && related < decide,
            "{table}: it decides once it knows"
        );
    }
    for action in [
        "InstallInitialize",
        "RemoveExistingProducts",
        "StopServices",
    ] {
        assert!(
            database.sequence("LaunchConditions") < database.sequence(action),
            "it decides before {action}"
        );
    }
}

// ---------------------------------------------------------------------------
// U3, U4 — what it refuses, and what it says
// ---------------------------------------------------------------------------

/// The launch conditions that stop the scenario `scenario`, with the
/// service's value there if `strict`.
fn refusals<'a>(package: &'a Package, scenario: &Properties, strict: bool) -> Vec<&'a Row> {
    let database = &package.database;
    let guard = guard_property(database);
    let mut all = scenario.clone();
    // Whatever else the MSI searches for is there.
    for row in database.rows("AppSearch") {
        let property = row.text("Property");
        if property != guard {
            all.push((property.to_owned(), "1.0".to_owned()));
        } else if strict {
            all.push((property.to_owned(), FOUND.to_owned()));
        }
    }
    let rows = database.rows("LaunchCondition");
    let conditions: Vec<&str> = rows.iter().map(|row| row.text("Condition")).collect();
    let results = evaluate(&package.msi, &[all], &conditions);
    rows.iter()
        .zip(&results[0])
        .filter(|(_, holds)| !**holds)
        .map(|(row, _)| row)
        .collect()
}

#[test]
fn a_strict_session_refuses_everything_but_a_first_installation() {
    let Some(package) = package("a_strict_session_refuses_everything_but_a_first_installation")
    else {
        return;
    };
    let database = &package.database;
    let installed = ("Installed", "2026/12/28 10:00:00");
    let [feature] = database.rows("Feature") else {
        panic!("one feature: {:?}", database.rows("Feature"));
    };
    // msidbUpgradeAttributesOnlyDetect: a newer version, always refused.
    let upgrade: Properties = database
        .rows("Upgrade")
        .iter()
        .filter(|row| row.number("Attributes") & 2 == 0)
        .map(|row| {
            let property = row.text("ActionProperty").to_owned();
            (property, SOME_PRODUCT.to_owned())
        })
        .collect();
    assert!(!upgrade.is_empty(), "it looks for the version it replaces");

    for (what, scenario) in [
        ("uninstall", properties(&[installed, ("REMOVE", "ALL")])),
        (
            "uninstall by feature",
            properties(&[installed, ("REMOVE", feature.text("Feature"))]),
        ),
        (
            "uninstall as if a newer version did it",
            properties(&[
                installed,
                ("REMOVE", "ALL"),
                ("UPGRADINGPRODUCTCODE", SOME_PRODUCT),
            ]),
        ),
        (
            "repair",
            properties(&[installed, ("REINSTALL", "ALL"), ("REINSTALLMODE", "omus")]),
        ),
        ("modify", properties(&[installed, ("ADDLOCAL", "ALL")])),
        ("install again", properties(&[installed])),
        ("upgrade from an older or equal version", upgrade),
    ] {
        let refused = refusals(package, &scenario, false);
        assert!(refused.is_empty(), "{what}, no session: {refused:?}");
        assert!(
            !refusals(package, &scenario, true).is_empty(),
            "{what} is refused during a strict session"
        );
    }
    let refused = refusals(package, &Vec::new(), true);
    assert!(
        refused.is_empty(),
        "a first installation is allowed, whatever an earlier one left: {refused:?}"
    );
}

#[test]
fn the_message_says_why_and_what_to_do_in_both_languages() {
    let Some(package) = package("the_message_says_why_and_what_to_do_in_both_languages") else {
        return;
    };
    let uninstall = properties(&[("Installed", "2026/12/28 10:00:00"), ("REMOVE", "ALL")]);
    let refused = refusals(package, &uninstall, true);
    let [refused] = refused.as_slice() else {
        panic!("one condition refuses it: {refused:?}");
    };
    let message = refused.text("Description").to_lowercase();
    for words in [
        // Why, that it is a matter of waiting, and that the service must run.
        ["strict session", "again", "service"],
        ["sesión estricta", "termin", "servicio"],
    ] {
        for word in words {
            assert!(message.contains(word), "it says {word:?}: {message}");
        }
    }
}

// ---------------------------------------------------------------------------
// U5 — the real cycle
// ---------------------------------------------------------------------------

mod cycle {
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::thread;
    use std::time::{Duration, Instant, SystemTime};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_ipc::{
        Envelope, Message, MessageId, Phase, Request, Response, SessionState, ValidatedBlocklist,
        decode, encode,
    };
    use keitora_service::service::SERVICE_NAME;
    use keitora_sys::registry::Hive;
    use windows_service::service::{Service, ServiceControlAccept, ServiceState};

    use super::*;
    use crate::folders::system_tool;
    use crate::harness::{Client, app_blocklist, block_on};
    use crate::machine::{
        SETTLE, data_dir, folder, machine_key_exists, package_to_install, program_dir,
        run_as_system, service, state, wait_until,
    };
    use crate::msi::{find, log_tail, log_text, msiexec, work_folder};
    use crate::registry::{dword, reg, values_at};
    use crate::safe_boot::{SAFE_BOOT_KEYS, SAFE_BOOT_KIND, default_text};

    /// `ERROR_INSTALL_FAILURE`, what a launch condition ends `msiexec` with.
    const INSTALL_FAILURE: i32 = 1603;

    /// `ERROR_INVALID_SERVICE_CONTROL`: the service doesn't accept it now.
    const NOT_ACCEPTED: i32 = 1052;

    /// "Within a couple of seconds", on a loaded machine.
    const PROMPT: Duration = Duration::from_secs(5);

    /// The scheduled task that talks to the service as `SYSTEM`.
    const TASK_NAME: &str = "Keitora-test-t5-5";

    /// Two minutes of focus and one of break: the tries must fit in it.
    fn session() -> PomodoroPreset {
        PomodoroPreset::new(2, 1, 1, 1).expect("a valid preset")
    }

    /// How long the session may take to end once the service runs again.
    const SESSION_LIMIT: Duration = Duration::from_secs(5 * 60);

    // -- Talking to the installed service ----------------------------------

    fn requests_file() -> PathBuf {
        work_folder().join("t5-5-requests.jsonl")
    }

    fn answers_file() -> PathBuf {
        work_folder().join("t5-5-answers.jsonl")
    }

    /// What the service accepted from the SCM after each answer.
    fn controls_file() -> PathBuf {
        work_folder().join("t5-5-controls.txt")
    }

    fn line(message: Message) -> String {
        let id = MessageId::new("t5-5").expect("a valid id");
        let frame = encode(&Envelope::new(id, message)).expect("encodes");
        String::from_utf8(frame).expect("JSON")
    }

    /// What [`ask`] runs as `SYSTEM`: sends each request of its file and
    /// writes the answers next to it.
    #[test]
    #[ignore = "run only as SYSTEM, by the install cycle"]
    fn asks_the_service_what_a_file_says() {
        let Ok(requests) = fs::read_to_string(requests_file()) else {
            return;
        };
        let mut answers = String::new();
        let mut controls = Vec::new();
        block_on(async {
            let mut client = Client::connect().await;
            for request in requests.lines() {
                let answer = client.call_raw(request).await;
                controls.push(format!("{:?}", accepted()));
                answers.push_str(&line(Message::Response(answer)));
            }
        });
        fs::write(controls_file(), controls.join("\n")).expect("writes what it accepted");
        let written = answers_file().with_extension("tmp");
        fs::write(&written, answers).expect("writes the answers");
        fs::rename(&written, answers_file()).expect("hands them over");
    }

    /// The service's answers to `requests`, sent by this test binary as
    /// `SYSTEM`: this process may not be interactive, and then the pipe's
    /// DACL shuts it out.
    fn ask(requests: Vec<Request>) -> Vec<Response> {
        let _ = fs::remove_file(answers_file());
        let lines: String = requests
            .into_iter()
            .map(|request| line(Message::Request(request)))
            .collect();
        fs::write(requests_file(), lines).expect("writes the requests");
        let this = std::env::current_exe().expect("this test binary");
        let command = format!(
            "\"{}\" cycle::asks_the_service_what_a_file_says --exact --ignored",
            this.display()
        );
        run_as_system(TASK_NAME, &command, &answers_file());
        let answers = fs::read_to_string(answers_file()).expect("the service answered SYSTEM");
        let _ = fs::remove_file(requests_file());
        answers
            .lines()
            .map(
                |line| match decode(line.as_bytes()).expect("a valid answer").message() {
                    Message::Response(response) => response.clone(),
                    other => panic!("not an answer: {other:?}"),
                },
            )
            .collect()
    }

    fn session_state() -> SessionState {
        match ask(vec![Request::GetState]).as_slice() {
            [Response::State { state }] => state.clone(),
            other => panic!("GetState answered {other:?}"),
        }
    }

    // -- The computer ------------------------------------------------------

    fn guard_is_set() -> bool {
        let value = values_at(&format!(r"HKEY_LOCAL_MACHINE\{GUARD_KEY}"))
            .into_iter()
            .find(|(name, _)| name == GUARD_VALUE)
            .map(|(_, value)| value);
        assert!(
            value.is_none() || value == dword(1),
            "the value is 1 or absent: {value:?}"
        );
        value.is_some()
    }

    /// What the service accepts from the SCM now.
    fn accepted() -> ServiceControlAccept {
        let service = service().expect("the service is installed");
        let status = service.query_status().expect("reads the service's status");
        status.controls_accepted
    }

    fn wait_until_accepted(controls: ServiceControlAccept, what: &str) {
        let start = Instant::now();
        while accepted() != controls {
            assert!(
                start.elapsed() < PROMPT,
                "{what}, {PROMPT:?} later: {:?}",
                accepted()
            );
            thread::sleep(Duration::from_millis(100));
        }
    }

    fn run_tool(program: &str, arguments: &[&str]) {
        let output = Command::new(system_tool(program))
            .args(arguments)
            .stdin(Stdio::null())
            .output();
        // Said, not asserted: the cleanup uses it too.
        if !output.as_ref().is_ok_and(|output| output.status.success()) {
            eprintln!("{program} {arguments:?}: {output:?}");
        }
    }

    /// Takes the service down during a strict session, as only an
    /// administrator can: its process ends, and the SCM can't restart it.
    fn take_down(service: &Service) {
        run_tool("sc.exe", &["config", SERVICE_NAME, "start=", "disabled"]);
        if let Some(id) = service.query_status().ok().and_then(|now| now.process_id) {
            run_tool("taskkill.exe", &["/F", "/PID", &id.to_string()]);
        }
    }

    /// Whether the installed program's `--check-uninstall` allows it.
    fn check_allows() -> bool {
        Command::new(program_dir().join("keitora-service.exe"))
            .arg("--check-uninstall")
            .stdin(Stdio::null())
            .status()
            .expect("runs the installed service program")
            .success()
    }

    fn assert_registered_for_safe_mode() {
        for key in SAFE_BOOT_KEYS {
            assert_eq!(
                default_text(Hive::LocalMachine, key).as_deref(),
                Some(SAFE_BOOT_KIND),
                "{key}"
            );
        }
    }

    fn process_id() -> Option<u32> {
        let service = service().expect("the service is installed");
        service
            .query_status()
            .expect("reads the service's status")
            .process_id
    }

    /// What a refused attempt must leave as it was.
    #[derive(Debug, PartialEq)]
    struct Installed {
        files: Vec<(PathBuf, u64, SystemTime)>,
        keys: Vec<Vec<String>>,
        service: ServiceState,
        process: Option<u32>,
    }

    /// Every line `reg query /s` shows, each with the key it belongs to, sorted:
    /// a rollback can write a key's values back in another order.
    fn lines_by_key(shown: &str) -> Vec<String> {
        let mut key = "";
        let mut lines = Vec::new();
        for line in shown.lines() {
            if line.starts_with("HKEY_") {
                key = line;
            }
            lines.push(format!("{key}: {line}"));
        }
        lines.sort();
        lines
    }

    impl Installed {
        fn now(package: &Package) -> Self {
            let menu = folder("ProgramData").join(r"Microsoft\Windows\Start Menu\Programs");
            let mut files = find(&program_dir(), &|_| true);
            files.extend(find(&menu, &|path| {
                path.file_name() == Some(OsStr::new("Keitora.lnk"))
            }));
            files.sort();
            let host = r"NativeMessagingHosts\io.github.corneliodev.keitora";
            Self {
                files: files
                    .into_iter()
                    .map(|path| {
                        let metadata = fs::metadata(&path).expect("reads an installed file");
                        let written = metadata.modified().expect("when it was written");
                        (path, metadata.len(), written)
                    })
                    .collect(),
                keys: [
                    GUARD_KEY.to_owned(),
                    format!(r"SOFTWARE\Google\Chrome\{host}"),
                    format!(r"SOFTWARE\Microsoft\Edge\{host}"),
                    format!(
                        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}",
                        package.database.property("ProductCode")
                    ),
                ]
                .iter()
                .map(|key| {
                    let shown = reg(&["query", &format!(r"HKEY_LOCAL_MACHINE\{key}"), "/s"]);
                    assert!(shown.status.success(), "{key} is there");
                    lines_by_key(&String::from_utf8_lossy(&shown.stdout))
                })
                .collect(),
                service: state(&service().expect("the service is installed")),
                process: process_id(),
            }
        }
    }

    /// This computer during the cycle. However the test ends, dropping it
    /// uninstalls the MSI, with the guard out of the way, and removes the
    /// data.
    struct Machine(&'static Package);

    impl Machine {
        /// The launch condition refuses it.
        fn refuses(&self, what: &str, verb: &str, arguments: &str) {
            self.refuses_saying(what, verb, arguments, "strict session");
        }

        /// It fails, with `words` in its log, and changes nothing.
        fn refuses_saying(&self, what: &str, verb: &str, arguments: &str, words: &str) {
            let before = Installed::now(self.0);
            let log = format!("t5-5-{what}");
            let code = msiexec(verb, &self.0.msi, &OsString::from(arguments), &log);
            assert_eq!(code, INSTALL_FAILURE, "{what}: {}", log_tail(&log));
            assert!(
                log_text(&log).to_lowercase().contains(words),
                "{what}: it was the guard that refused: {}",
                log_tail(&log)
            );
            assert_eq!(Installed::now(self.0), before, "{what}: nothing changed");
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // Taken down first, or it would set the value again, and it refuses
            // a stop request during the strict session. A failure's cause is
            // already reported; this does what it can.
            if let Some(service) = service() {
                take_down(&service);
                let start = Instant::now();
                while start.elapsed() < SETTLE
                    && service
                        .query_status()
                        .is_ok_and(|status| status.current_state != ServiceState::Stopped)
                {
                    thread::sleep(Duration::from_millis(200));
                }
            }
            let key = format!(r"HKEY_LOCAL_MACHINE\{GUARD_KEY}");
            let _ = reg(&["delete", &key, "/v", GUARD_VALUE, "/f"]);
            // 1605 (not installed) is the normal answer after a full cycle.
            let _ = msiexec("/x", &self.0.msi, &OsString::new(), "t5-5-cleanup");
            let _ = reg(&["delete", &key, "/f"]);
            let _ = fs::remove_dir_all(data_dir());
        }
    }

    #[test]
    fn the_msi_is_refused_until_the_strict_session_ends() {
        let Some(package) = package_to_install("the_msi_is_refused_until_the_strict_session_ends")
        else {
            return;
        };
        let machine = Machine(package);

        // A first installation, with a value that an earlier one left.
        let key = format!(r"HKEY_LOCAL_MACHINE\{GUARD_KEY}");
        let stale = reg(&[
            "add",
            &key,
            "/v",
            GUARD_VALUE,
            "/t",
            "REG_DWORD",
            "/d",
            "1",
            "/f",
        ]);
        assert!(stale.status.success(), "test setup: {stale:?}");
        let code = msiexec("/i", &package.msi, &OsString::new(), "t5-5-install");
        assert_eq!(code, 0, "installs: {}", log_tail("t5-5-install"));
        wait_until("the stale value goes", || !guard_is_set());
        let stop_too = ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN;
        wait_until_accepted(stop_too, "no session: a stop is accepted");
        assert!(check_allows(), "no session: the second check allows it");
        assert_registered_for_safe_mode();

        let blocklist = app_blocklist("work", "Work", &["zq-t5-5-never-started.exe"]);
        let answers = ask(vec![
            Request::UpsertBlocklist {
                blocklist: ValidatedBlocklist::new(blocklist).expect("a valid blocklist"),
            },
            Request::StartSession {
                blocklist_id: "work".to_owned(),
                preset: session(),
                lock: LockKind::UntilTimerEnds,
            },
            Request::GetState,
        ]);
        let [
            Response::Ok,
            Response::Ok,
            Response::State { state: started },
        ] = answers.as_slice()
        else {
            panic!("test setup: the strict session starts: {answers:?}");
        };
        assert!(guard_is_set(), "a strict session is active");
        let controls = fs::read_to_string(controls_file()).expect("reads what it accepted");
        let shutdown_only = format!("{:?}", ServiceControlAccept::SHUTDOWN);
        assert_eq!(
            controls.lines().nth(1),
            Some(shutdown_only.as_str()),
            "no stop is accepted by the time the start is answered: {controls}"
        );
        assert!(!check_allows(), "the second check refuses");

        let guard = guard_property(&package.database);
        let feature = package.database.rows("Feature")[0].text("Feature");
        for (what, verb, arguments) in [
            ("uninstall", "/x", String::new()),
            (
                "uninstall-as-an-upgrade",
                "/x",
                format!("UPGRADINGPRODUCTCODE={SOME_PRODUCT}"),
            ),
            ("uninstall-guard-emptied", "/x", format!("{guard}=\"\"")),
            // Windows Installer's own mark that the user interface already
            // searched, which makes it skip the search.
            (
                "uninstall-search-skipped",
                "/x",
                "SECONDSEQUENCE=1".to_owned(),
            ),
            ("uninstall-by-feature", "/i", format!("REMOVE={feature}")),
            ("repair", "/fomus", String::new()),
            ("install-again", "/i", String::new()),
        ] {
            machine.refuses(what, verb, &arguments);
        }
        // Past the launch conditions, as when the session starts after they
        // were checked: the search is skipped, and its other results given.
        let mut forged = "SECONDSEQUENCE=1".to_owned();
        for row in package.database.rows("AppSearch") {
            let property = row.text("Property");
            if property != guard {
                forged.push_str(&format!(" {property}=1"));
            }
        }
        // The log shows a deferred program's arguments only once it runs.
        machine.refuses_saying("uninstall-second-check", "/x", &forged, "--check-uninstall");

        let service_handle = service().expect("the service is installed");
        match service_handle.stop() {
            Err(windows_service::Error::Winapi(error)) => {
                assert_eq!(error.raw_os_error(), Some(NOT_ACCEPTED), "{error}");
            }
            other => panic!("a stop request during a strict session: {other:?}"),
        }
        assert_eq!(state(&service_handle), ServiceState::Running);
        let now = session_state();
        assert_ne!(now.phase, Phase::Idle, "the session goes on: {now:?}");
        assert_eq!(now.lock, Some(LockKind::UntilTimerEnds));
        assert_eq!(now.started_at_unix_ms, started.started_at_unix_ms);

        // With the service down, the stored session still counts.
        take_down(&service_handle);
        wait_until("the service stops", || {
            state(&service_handle) == ServiceState::Stopped
        });
        machine.refuses("uninstall-service-stopped", "/x", "");
        for key in SAFE_BOOT_KEYS {
            let deleted = reg(&["delete", &format!(r"HKEY_LOCAL_MACHINE\{key}"), "/f"]);
            assert!(deleted.status.success(), "test setup: {deleted:?}");
        }
        run_tool("sc.exe", &["config", SERVICE_NAME, "start=", "auto"]);
        // Said, not asserted: the SCM's own restart, a second after the process
        // ended, may come first. Either way it must run.
        if let Err(error) = service_handle.start::<&OsStr>(&[]) {
            eprintln!("starting the service: {error:?}");
        }
        wait_until("the service runs", || {
            state(&service_handle) == ServiceState::Running
        });
        wait_until("it registers itself for Safe Mode again", || {
            SAFE_BOOT_KEYS
                .iter()
                .all(|key| default_text(Hive::LocalMachine, key).is_some())
        });
        assert_registered_for_safe_mode();
        wait_until_accepted(
            ServiceControlAccept::SHUTDOWN,
            "the restored session refuses a stop",
        );

        let start = Instant::now();
        while guard_is_set() {
            assert!(
                start.elapsed() < SESSION_LIMIT,
                "the value is still there {SESSION_LIMIT:?} later"
            );
            thread::sleep(Duration::from_secs(1));
        }
        wait_until_accepted(stop_too, "the session ended: a stop is accepted");
        assert!(check_allows(), "the session ended: the second check allows");
        assert_eq!(session_state().phase, Phase::Idle, "the session ended");
        drop(service_handle);
        let code = msiexec("/x", &package.msi, &OsString::new(), "t5-5-uninstall");
        assert_eq!(code, 0, "uninstalls: {}", log_tail("t5-5-uninstall"));
        wait_until("the service is deleted", || service().is_none());
        assert!(!program_dir().exists(), "no program files are left");
        assert!(!machine_key_exists(GUARD_KEY), "nor Keitora's own key");
        for key in SAFE_BOOT_KEYS {
            assert!(!machine_key_exists(key), "nor {key}");
        }

        // Without its service program, as when an antivirus takes it away, the
        // second check still runs. What that program cleans may stay.
        let code = msiexec("/i", &package.msi, &OsString::new(), "t5-5-install-2");
        assert_eq!(code, 0, "installs again: {}", log_tail("t5-5-install-2"));
        wait_until_accepted(stop_too, "installed again: a stop is accepted");
        let service_handle = service().expect("the service is installed");
        service_handle.stop().expect("stops the service");
        wait_until("the service stops", || {
            state(&service_handle) == ServiceState::Stopped
        });
        drop(service_handle);
        let program = program_dir().join("keitora-service.exe");
        wait_until("the service program is deleted", || {
            fs::remove_file(&program).is_ok()
        });
        let code = msiexec("/x", &package.msi, &OsString::new(), "t5-5-uninstall-2");
        assert_eq!(code, 0, "uninstalls: {}", log_tail("t5-5-uninstall-2"));
        wait_until("the service is deleted again", || service().is_none());
        assert!(!program_dir().exists(), "no program files are left");
    }
}
