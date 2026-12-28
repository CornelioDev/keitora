// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-6.9: service fixes before the first beta. Test
//! depth: critical. The MSI's tables are tested in `acceptance_t6_9_msi.rs`,
//! and the installed service in `acceptance_t5_5_msi.rs`'s cycle.
//!
//! # The API these tests expect
//!
//! ```text
//! // keitora_service::safe_boot
//! // Sets both keys' default value; doing it again changes nothing.
//! pub fn register(root: &PolicyRoot) -> Result<(), E>;   // E: Error
//!
//! // keitora_service::service
//! // What a running service reports it accepts.
//! pub fn accepted_controls(strict_session_active: bool) -> ServiceControlAccept;
//! // The SCM's handler. It asks `strict_session_active` at each stop request.
//! pub fn control_handler(
//!     stop: Sender<StopReason>,
//!     strict_session_active: impl Fn() -> bool + Send + 'static,
//! ) -> impl Fn(ServiceControl) -> ServiceControlHandlerResult + Send + 'static;
//!
//! // keitora_service::uninstall_guard
//! impl UninstallGuard {
//!     // Whether the value is there, whatever it holds, as the MSI sees it.
//!     pub fn is_published(&self) -> Result<bool, PolicyError>;
//! }
//! // keitora_service::cli: `Mode::CheckUninstall`, `--check-uninstall`.
//!
//! // keitora_service::logging
//! pub const MAX_LOG_FILE_BYTES: u64 = 50 * 1024 * 1024;
//! // `daily_files(dir)` is `daily_files_with_cap(dir, MAX_LOG_FILE_BYTES)`.
//! // Writes beyond the cap succeed and are dropped.
//! pub fn daily_files_with_cap(logs_dir: &Path, max_file_bytes: u64)
//!     -> Result<impl io::Write + Send + 'static, LogFilesError>;
//! pub const REPEATED_WARNING_INTERVAL: Duration = Duration::from_secs(60);
//! impl RepeatedWarning {   // one per kind of warning
//!     pub const fn new() -> Self;
//!     // `Some(n)`: log it now, `n` were suppressed since the last one
//!     // logged. `None`: suppress it.
//!     pub fn allow(&self, now: Instant) -> Option<u64>;
//! }
//! ```
//!
//! # Criteria covered
//!
//! - **F1 Safe Mode** (#297): `registering_for_safe_mode_sets_both_keys`,
//!   `console_mode_never_registers_for_safe_mode`.
//! - **F2 Stop requests** (#298):
//!   `a_strict_session_refuses_a_stop_but_never_a_shutdown`.
//! - **F3 The MSI's second check** (#298):
//!   `the_guard_says_whether_the_value_is_there`,
//!   `the_check_mode_stands_alone_in_every_build`,
//!   `the_check_mode_s_exit_code_says_whether_a_strict_session_is_active`.
//! - **F4 Resource Monitor** (#299): the list in `acceptance_t5_6.rs`.
//! - **F5 Shortcut targets** (#179): `a_shortcut_target_beyond_the_limit_is_none`.
//! - **F6 Logs** (#191): `a_day_s_log_file_stops_at_its_cap_and_says_so_once`,
//!   `a_repeated_warning_is_allowed_once_a_minute_and_counts_the_rest`,
//!   `a_client_that_repeats_a_refusal_is_logged_once`.
//!
//! # Not covered here
//!
//! - Starting in Safe Mode for real: by hand (SM-43).
//! - A capped log that resumes at midnight UTC: the clock can't be injected,
//!   so the developer's unit tests cover it.
//! - That an overlong part of a shortcut isn't decoded before it is refused,
//!   and that `--check-uninstall` counts a read error as a strict session:
//!   for review.
//!
//! Nothing here writes `HKEY_LOCAL_MACHINE` or `C:\ProgramData`. The
//! end-to-end tests need `\\.\pipe\keitora` free.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[path = "acceptance_t5_1/registry.rs"]
#[expect(dead_code, reason = "this file uses part of the registry helpers")]
mod registry;

#[path = "acceptance_t6_9/safe_boot.rs"]
mod safe_boot;

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use keitora_core::model::MAX_APP_ID_LEN;
use keitora_service::apps::parse_shortcut;
use keitora_service::cli::{self, Mode};
use keitora_service::logging::{
    MAX_LOG_FILE_BYTES, REPEATED_WARNING_INTERVAL, RepeatedWarning, daily_files_with_cap,
};
use keitora_service::policies::PolicyRoot;
use keitora_service::runtime::StopReason;
use keitora_service::safe_boot::register;
use keitora_service::service::{accepted_controls, control_handler};
use keitora_service::uninstall_guard::{GUARD_KEY, GUARD_VALUE, UninstallGuard};
use keitora_sys::registry::Hive;
use windows_service::service::{ServiceControl, ServiceControlAccept};

use registry::{TestRoot, reg, values_at};
use safe_boot::{SAFE_BOOT_KEYS, SAFE_BOOT_KIND, default_text};

/// This file's task, for its registry roots and folders.
const TASK: &str = "t6-9";

/// An empty folder of the test `test`'s own.
fn scratch(test: &str) -> std::path::PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("acceptance_t6_9")
        .join(test);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("creates the test's folder");
    folder
}

// ---------------------------------------------------------------------------
// F1 — Safe Mode
// ---------------------------------------------------------------------------

#[test]
fn registering_for_safe_mode_sets_both_keys() {
    let root = TestRoot::new(TASK, "safe_mode");
    let read = || {
        SAFE_BOOT_KEYS
            .map(|key| default_text(Hive::CurrentUser, &format!(r"{}\{key}", root.subkey)))
    };
    let registered = SAFE_BOOT_KEYS.map(|_| Some(SAFE_BOOT_KIND.to_owned()));
    for attempt in ["the first time", "again"] {
        register(&root.policy_root()).expect("registers the service");
        assert_eq!(read(), registered, "{attempt}");
    }

    let [minimal, _] = SAFE_BOOT_KEYS;
    let spoiled = reg(&["add", &root.path(minimal), "/ve", "/d", "Driver", "/f"]);
    assert!(spoiled.status.success(), "test setup: {spoiled:?}");
    register(&root.policy_root()).expect("registers the service");
    assert_eq!(read(), registered, "another value is put right");

    root.delete();
    root.lock(minimal);
    register(&root.policy_root()).expect_err("a key it can't write is an error");
}

// ---------------------------------------------------------------------------
// F2 — stop requests
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_refuses_a_stop_but_never_a_shutdown() {
    /// `ERROR_SERVICE_CANNOT_ACCEPT_CTRL`.
    const CANNOT_ACCEPT: u32 = 1061;

    assert_eq!(accepted_controls(true), ServiceControlAccept::SHUTDOWN);
    assert_eq!(
        accepted_controls(false),
        ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
    );

    let strict = Arc::new(AtomicBool::new(true));
    let (stop, stopped) = mpsc::channel();
    let handler = control_handler(stop, {
        let strict = Arc::clone(&strict);
        move || strict.load(Ordering::SeqCst)
    });
    assert_eq!(handler(ServiceControl::Stop).to_raw(), CANNOT_ACCEPT);
    assert!(stopped.try_recv().is_err(), "the service goes on");
    assert_eq!(handler(ServiceControl::Interrogate).to_raw(), 0);
    assert_eq!(handler(ServiceControl::Shutdown).to_raw(), 0);
    assert_eq!(stopped.try_recv(), Ok(StopReason::ServiceControl));

    strict.store(false, Ordering::SeqCst);
    assert_eq!(handler(ServiceControl::Stop).to_raw(), 0);
    assert_eq!(stopped.try_recv(), Ok(StopReason::ServiceControl));
}

// ---------------------------------------------------------------------------
// F3 — the MSI's second check
// ---------------------------------------------------------------------------

#[test]
fn the_guard_says_whether_the_value_is_there() {
    let root = TestRoot::new(TASK, "guard");
    let guard = UninstallGuard::new(root.policy_root());
    let published = || guard.is_published().expect("reads the value");
    assert!(!published(), "without the key");
    guard.publish(true).expect("sets the value");
    assert!(published());
    guard.publish(false).expect("removes the value");
    assert!(!published(), "with the key and no value");
    // The MSI's own search refuses whatever the value holds.
    root.set_sz(GUARD_KEY, GUARD_VALUE, "0");
    assert!(published(), "a value of another type");

    // No registry call takes a NUL.
    let unreadable = PolicyRoot::current_user("Software\0Keitora-test").expect("no empty part");
    UninstallGuard::new(unreadable)
        .is_published()
        .expect_err("a value it can't read is an error, not an absent one");
}

#[test]
fn the_check_mode_stands_alone_in_every_build() {
    for console_mode_available in [false, true] {
        let parse =
            |args: &[&str]| cli::parse(args.iter().map(OsString::from), console_mode_available);
        assert_eq!(parse(&["--check-uninstall"]), Ok(Mode::CheckUninstall));
        for args in [
            ["--check-uninstall", "--check-uninstall"],
            ["--check-uninstall", "--clean-uninstall"],
            ["--console", "--check-uninstall"],
            ["--check-uninstall", "extra"],
        ] {
            assert!(parse(&args).is_err(), "{args:?} is rejected");
        }
    }
}

#[test]
fn the_check_mode_s_exit_code_says_whether_a_strict_session_is_active() {
    // It only reads this computer's own value, normally absent here; T-5.5's
    // install cycle checks it with a strict session.
    let active = values_at(&format!(r"HKEY_LOCAL_MACHINE\{GUARD_KEY}"))
        .iter()
        .any(|(name, _)| name == GUARD_VALUE);
    let output = Command::new(env!("CARGO_BIN_EXE_keitora-service"))
        .arg("--check-uninstall")
        .env("ProgramData", scratch("check_mode"))
        .stdin(Stdio::null())
        .output()
        .expect("runs keitora-service");
    assert_eq!(output.status.success(), !active, "{output:?}");
}

// ---------------------------------------------------------------------------
// F6 — logs
// ---------------------------------------------------------------------------

#[test]
fn a_day_s_log_file_stops_at_its_cap_and_says_so_once() {
    const CAP: usize = 4096;
    /// Room for the line that says that logging is suspended.
    const NOTICE: usize = 512;
    assert_eq!(MAX_LOG_FILE_BYTES, 50 * 1024 * 1024);

    let logs = scratch("log_cap").join("logs");
    let record = format!("{}\n", "r".repeat(99));
    // What a run of the service that logs `records` records leaves.
    let run = |records: usize| {
        let cap = u64::try_from(CAP).expect("small");
        let mut files = daily_files_with_cap(&logs, cap).expect("the log folder is usable");
        for _ in 0..records {
            files
                .write_all(record.as_bytes())
                .expect("a dropped record is no error");
        }
        files.flush().expect("flushes");
        drop(files);
        let written: Vec<_> = fs::read_dir(&logs)
            .expect("lists the logs")
            .map(|entry| entry.expect("a log file").path())
            .collect();
        let [file] = written.as_slice() else {
            panic!("one file a day: {written:?}");
        };
        fs::read_to_string(file).expect("reads the log file")
    };

    assert_eq!(run(10), record.repeat(10), "below the cap");
    let full = run(200);
    assert!(
        (CAP - 2 * record.len()..=CAP + NOTICE).contains(&full.len()),
        "what an earlier run wrote counts: {} bytes",
        full.len()
    );
    let (last, before) = full
        .lines()
        .collect::<Vec<_>>()
        .split_last()
        .map(|(last, before)| ((*last).to_owned(), before.len()))
        .expect("some lines");
    assert!(last.to_lowercase().contains("suspended"), "{last}");
    assert!(
        full.starts_with(&record.repeat(before)),
        "whole records, then that line alone:\n{full}"
    );
    assert_eq!(run(5), full, "nothing more that day, even after a restart");
}

#[test]
fn a_repeated_warning_is_allowed_once_a_minute_and_counts_the_rest() {
    assert_eq!(REPEATED_WARNING_INTERVAL, Duration::from_secs(60));
    let warning = RepeatedWarning::new();
    let start = Instant::now();
    assert_eq!(warning.allow(start), Some(0), "the first is logged");
    for second in [0, 1, 59] {
        let now = start + Duration::from_secs(second);
        assert_eq!(warning.allow(now), None, "{second} s later");
    }
    let next = start + REPEATED_WARNING_INTERVAL;
    assert_eq!(warning.allow(next), Some(3), "with the number suppressed");
    assert_eq!(warning.allow(next), None);
    let quiet = next + 10 * REPEATED_WARNING_INTERVAL;
    assert_eq!(warning.allow(quiet), Some(1), "counted from the last one");
}

// ---------------------------------------------------------------------------
// F5 — shortcut targets
// ---------------------------------------------------------------------------

/// A shortcut whose `LinkInfo` has the ANSI strings `base` and `suffix`, and
/// the Unicode ones `wide`, which win over them.
fn shortcut(base: &[u8], suffix: &[u8], wide: Option<(&str, &str)>) -> Vec<u8> {
    const HEADER_LEN: usize = 0x24;
    let mut body = Vec::new();
    // A VolumeID: its size, a fixed drive, no serial number, no label.
    for field in [0x11_u32, 3, 0, 0x10] {
        body.extend_from_slice(&field.to_le_bytes());
    }
    body.push(0);
    let mut place = |text: &[u8], end: &[u8]| {
        let at = HEADER_LEN.checked_add(body.len()).expect("short");
        body.extend_from_slice(text);
        body.extend_from_slice(end);
        u32::try_from(at).expect("short")
    };
    let base_at = place(base, &[0]);
    let suffix_at = place(suffix, &[0]);
    let wide_at = wide.map_or([0, 0], |(base, suffix)| {
        [base, suffix].map(|text| {
            let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            place(&units, &[0, 0])
        })
    });
    let header_len = u32::try_from(HEADER_LEN).expect("short");
    let end = place(&[], &[]);

    let mut bytes = vec![0x4C, 0, 0, 0];
    bytes.extend_from_slice(&[
        0x01, 0x14, 0x02, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46,
    ]);
    // HasLinkInfo and IsUnicode; the rest of the header is zeros.
    bytes.extend_from_slice(&0x82_u32.to_le_bytes());
    bytes.resize(0x4C, 0);
    for field in [
        end, header_len, 1, header_len, base_at, 0, suffix_at, wide_at[0], wide_at[1],
    ] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    bytes.extend_from_slice(&body);
    // The terminal block.
    bytes.extend_from_slice(&[0; 4]);
    bytes
}

#[test]
fn a_shortcut_target_beyond_the_limit_is_none() {
    let a = |len: usize| "a".repeat(len);
    let half = MAX_APP_ID_LEN / 2;
    for (base, suffix) in [
        (a(MAX_APP_ID_LEN), String::new()),
        (String::new(), a(MAX_APP_ID_LEN)),
        (a(half), a(MAX_APP_ID_LEN - half)),
        // Two bytes each in UTF-8, one unit in UTF-16.
        ("é".repeat(half), String::new()),
    ] {
        let target = format!("{base}{suffix}");
        assert_eq!(target.len(), MAX_APP_ID_LEN, "test setup");
        if target.is_ascii() {
            let ansi = shortcut(base.as_bytes(), suffix.as_bytes(), None);
            assert_eq!(parse_shortcut(&ansi).as_ref(), Some(&target), "ANSI");
        }
        let wide = shortcut(b"C", b"", Some((&base, &suffix)));
        assert_eq!(parse_shortcut(&wide).as_ref(), Some(&target), "Unicode");
    }

    for (what, base, suffix) in [
        ("the base", a(MAX_APP_ID_LEN + 1), String::new()),
        ("the suffix", String::new(), a(MAX_APP_ID_LEN + 1)),
        ("both together", a(half), a(MAX_APP_ID_LEN - half + 1)),
        ("either", a(20_000), a(20_000)),
        ("the base in UTF-8", "é".repeat(half + 1), String::new()),
    ] {
        if base.is_ascii() {
            let ansi = shortcut(base.as_bytes(), suffix.as_bytes(), None);
            assert!(parse_shortcut(&ansi).is_none(), "ANSI: {what} is too long");
        }
        let wide = shortcut(b"C", b"", Some((&base, &suffix)));
        assert!(
            parse_shortcut(&wide).is_none(),
            "Unicode: {what} is too long"
        );
    }
    // One byte each in the file, up to three in UTF-8.
    let grows = shortcut(&[0x80; MAX_APP_ID_LEN], b"", None);
    assert!(parse_shortcut(&grows).is_none(), "too long once it is text");
}

// ---------------------------------------------------------------------------
// End to end, through `keitora-service --console`
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
mod e2e {
    use std::collections::BTreeMap;
    use std::fs::{self, OpenOptions};
    use std::io::{BufRead as _, BufReader};
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_ipc::{
        Envelope, Message, MessageId, Request, Response, ValidatedBlocklist, encode,
    };
    use keitora_service::pipe::{MAX_CONNECTIONS, PIPE_NAME};
    use keitora_service::policies::DEV_POLICY_ROOT_ENV;
    use keitora_sys::named_pipe::CLIENT_ACCESS;
    use keitora_sys::registry::Hive;

    use super::harness::{
        BROWSER_PREFIX_ENV, Client, ConsoleService, OBSERVE, Sandbox, WAIT, app_blocklist,
        block_on, browser_prefix, dummy_name, one_at_a_time, wait_for_engine,
    };
    use super::registry::TestRoot;
    use super::safe_boot::{SAFE_BOOT_KEYS, default_text};
    use super::*;

    const SUITE: &str = "acceptance_t6_9";

    /// `SECURITY_ANONYMOUS`: the server can't tell who the client is.
    const SECURITY_ANONYMOUS: u32 = 0;

    /// How many times a client repeats what is refused.
    const REPEATS: usize = 30;

    /// A console service, its engine up, whose registry is under `root`.
    async fn service(sandbox: &Sandbox, root: &TestRoot) -> ConsoleService {
        let environment = [
            (BROWSER_PREFIX_ENV, browser_prefix()),
            (DEV_POLICY_ROOT_ENV, root.subkey.clone()),
        ];
        let service = ConsoleService::start_with_env(sandbox, &environment).await;
        wait_for_engine(WAIT).await;
        service
    }

    /// The answers to `requests`, one frame each, from a client that lets
    /// nobody identify it. On a thread of its own, as it blocks.
    fn ask_anonymously(requests: Vec<u8>) -> Vec<String> {
        let (send, answers) = mpsc::channel();
        thread::spawn(move || {
            let start = Instant::now();
            let mut pipe = loop {
                let opened = OpenOptions::new()
                    .access_mode(CLIENT_ACCESS)
                    .security_qos_flags(SECURITY_ANONYMOUS)
                    .open(PIPE_NAME);
                match opened {
                    Ok(pipe) => break pipe,
                    Err(error) => assert!(start.elapsed() < WAIT, "test setup: connects: {error}"),
                }
                thread::sleep(Duration::from_millis(50));
            };
            pipe.write_all(&requests).expect("sends the requests");
            for line in BufReader::new(pipe).lines().take(REPEATS) {
                send.send(line.expect("reads an answer")).expect("sends it");
            }
        });
        (0..REPEATS)
            .map(|_| answers.recv_timeout(WAIT).expect("an answer to each"))
            .collect()
    }

    #[test]
    fn console_mode_never_registers_for_safe_mode() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "console");
        let sandbox = Sandbox::new(SUITE, "safe_mode");
        let machine = || SAFE_BOOT_KEYS.map(|key| default_text(Hive::LocalMachine, key));
        let before = machine();
        block_on(async {
            let service = service(&sandbox, &root).await;
            tokio::time::sleep(OBSERVE).await;
            service.stop();
        });
        assert_eq!(machine(), before);
        assert!(!root.exists("SYSTEM"), "nor under its own root");
    }

    #[test]
    fn a_client_that_repeats_a_refusal_is_logged_once() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "warnings");
        let sandbox = Sandbox::new(SUITE, "warnings");
        let start = Instant::now();
        block_on(async {
            let service = service(&sandbox, &root).await;
            let mut client = Client::connect().await;
            let blocklist = app_blocklist("work", "Work", &[&dummy_name("t69-never-started")]);
            let stored = client
                .call(Request::UpsertBlocklist {
                    blocklist: ValidatedBlocklist::new(blocklist).expect("a valid blocklist"),
                })
                .await;
            assert_eq!(stored, Response::Ok, "test setup");
            drop(client);

            let id = MessageId::new("t6-9").expect("a valid id");
            let frame = encode(&Envelope::new(
                id,
                Message::Request(Request::StartSession {
                    blocklist_id: "work".to_owned(),
                    preset: PomodoroPreset::default(),
                    lock: LockKind::None,
                }),
            ))
            .expect("encodes");
            for answer in ask_anonymously(frame.repeat(REPEATS)) {
                assert!(answer.contains("internal"), "test setup: {answer}");
            }

            let mut served = Vec::new();
            for _ in 0..MAX_CONNECTIONS {
                let mut client = Client::connect().await;
                client.call(Request::GetState).await;
                served.push(client);
            }
            for _ in 0..REPEATS {
                let answer = Client::connect().await.try_call(Request::GetState).await;
                assert_eq!(answer, None, "test setup: one connection too many");
            }
            drop(served);
            service.stop();
        });

        let mut warnings = BTreeMap::new();
        for entry in fs::read_dir(sandbox.logs()).expect("lists the service's logs") {
            let log = fs::read_to_string(entry.expect("a log file").path()).expect("reads it");
            for line in log.lines() {
                if let Some((_time, warning)) = line.split_once(" WARN ") {
                    let count: &mut u64 = warnings.entry(warning.to_owned()).or_default();
                    *count += 1;
                }
            }
        }
        for kind in ["connections", "identif"] {
            assert!(
                warnings.keys().any(|warning| warning.contains(kind)),
                "a warning says {kind:?}: {warnings:?}"
            );
        }
        let allowed = 1 + start.elapsed().as_secs() / 60;
        assert!(
            warnings.values().all(|&count| count <= allowed),
            "each kind at most once a minute: {warnings:?}"
        );
    }
}
