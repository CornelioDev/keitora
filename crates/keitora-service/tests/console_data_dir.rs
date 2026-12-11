// SPDX-License-Identifier: MIT OR Apache-2.0

//! Where console mode keeps its files when no `--data-dir` is given (#190):
//! in `%LOCALAPPDATA%\Keitora-dev`, never in `%ProgramData%\Keitora`, the
//! installed service's folder. A non-elevated console run that created that
//! folder would leave a store the installed service distrusts, so a strict
//! session it restores would block nothing.
//!
//! - `console_mode_without_a_data_dir_writes_under_local_app_data_only`:
//!   the store and the logs go to `%LOCALAPPDATA%\Keitora-dev`, and nothing
//!   is written under `%ProgramData%`.
//! - `console_mode_without_local_app_data_runs_with_no_data_folder`: with
//!   `LOCALAPPDATA` unset or relative, it doesn't fall back to
//!   `%ProgramData%` or the working folder: it says why on stderr, keeps
//!   running with no data folder, and stops cleanly.
//!
//! Like `acceptance_t2_1.rs`, these tests run the built binary with
//! `ProgramData`, `ALLUSERSPROFILE` and `LOCALAPPDATA` pointed at empty
//! folders of a sandbox under Cargo's `CARGO_TARGET_TMPDIR`, so they never
//! touch the real folders. `--console` exists only in builds with debug
//! assertions, so the file is compiled only in those.
//!
//! The service serves `\\.\pipe\keitora` whatever its data folder, so these
//! tests take turns, and need that name free like the other `--console`
//! tests (CONTRIBUTING.md). If something else serves it, the service still
//! opens its store and writes its logs, which is all these tests look at.

#![cfg(test)]
// `--console` exists only in builds with debug assertions.
#![cfg(debug_assertions)]

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The binary under test, built by Cargo for this test.
const SERVICE_EXE: &str = env!("CARGO_BIN_EXE_keitora-service");

/// How long the service may take to create its files, or to exit once told
/// to stop. Generous, for slow CI runners.
const TIMEOUT: Duration = Duration::from_secs(30);

/// How long a process must stay alive to count as "still running".
const STAY_ALIVE: Duration = Duration::from_millis(1500);

/// How often the tests look at a process or a folder while waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Held while a test runs the service, so that two never serve the pipe at
/// once.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> MutexGuard<'static, ()> {
    // A test that failed while holding it left nothing to clean up.
    ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One test's folders under Cargo's temporary folder for integration tests:
/// empty stand-ins for `%ProgramData%` and `%LOCALAPPDATA%`.
struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new(test_name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("console_data_dir")
            .join(test_name);
        match fs::remove_dir_all(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("couldn't clear the sandbox {}: {error}", root.display()),
        }
        let sandbox = Self { root };
        fs::create_dir_all(sandbox.program_data()).expect("creates a fake ProgramData");
        fs::create_dir_all(sandbox.local_app_data()).expect("creates a fake LOCALAPPDATA");
        sandbox
    }

    /// The stand-in for `%ProgramData%`.
    fn program_data(&self) -> PathBuf {
        self.root.join("programdata")
    }

    /// The stand-in for `%LOCALAPPDATA%`.
    fn local_app_data(&self) -> PathBuf {
        self.root.join("localappdata")
    }

    /// `keitora-service --console`, run from the sandbox, with `ProgramData`
    /// and `ALLUSERSPROFILE` pointed at the stand-in and `LOCALAPPDATA` set
    /// to `local_app_data`, or removed if it is `None`.
    fn console_command(&self, local_app_data: Option<&OsStr>) -> Command {
        let mut command = Command::new(SERVICE_EXE);
        command
            .arg("--console")
            .current_dir(&self.root)
            .env("ProgramData", self.program_data())
            .env("ALLUSERSPROFILE", self.program_data())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        match local_app_data {
            Some(value) => command.env("LOCALAPPDATA", value),
            None => command.env_remove("LOCALAPPDATA"),
        };
        command
    }
}

/// Every entry under `dir`, recursively, as paths relative to it.
fn tree(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current).expect("couldn't list a folder") {
            let path = entry.expect("couldn't read a folder entry").path();
            if path.is_dir() {
                pending.push(path.clone());
            }
            found.push(
                path.strip_prefix(dir)
                    .expect("an entry is inside its folder")
                    .to_path_buf(),
            );
        }
    }
    found.sort();
    found
}

/// Whether `dir` holds a file whose name ends with `.log`.
fn has_log_file(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.path().is_file() && entry.file_name().to_string_lossy().ends_with(".log")
        })
    })
}

/// A running service process. Dropping it kills the process if it is still
/// running, so a failed test leaves nothing behind.
struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    stderr: Option<JoinHandle<String>>,
}

/// How a process ended.
struct Finished {
    status: ExitStatus,
    stderr: String,
}

impl Running {
    fn start(mut command: Command) -> Self {
        let mut child = command.spawn().expect("couldn't start the service binary");
        let stdin = child.stdin.take();
        let stderr = child.stderr.take().map(|mut stream| {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                // A read error only cuts the captured output short.
                let _ = stream.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });
        Self {
            child,
            stdin,
            stderr,
        }
    }

    fn has_exited(&mut self) -> bool {
        self.child
            .try_wait()
            .expect("couldn't check the service process")
            .is_some()
    }

    /// Waits until `done` returns `true`, for up to [`TIMEOUT`], and fails
    /// the test if the service exits first or it takes longer.
    fn wait_until(&mut self, what: &str, mut done: impl FnMut() -> bool) {
        let started = Instant::now();
        while !done() {
            if self.has_exited() {
                let finished = self.stop();
                panic!(
                    "the service exited before {what}: {}\n{}",
                    finished.status, finished.stderr
                );
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "timed out waiting until {what}"
            );
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// Fails the test if the process exits within [`STAY_ALIVE`].
    fn assert_stays_running(&mut self, what: &str) {
        let started = Instant::now();
        while started.elapsed() < STAY_ALIVE {
            if self.has_exited() {
                let finished = self.stop();
                panic!(
                    "{what}: the service exited on its own: {}\n{}",
                    finished.status, finished.stderr
                );
            }
            thread::sleep(POLL_INTERVAL);
        }
    }

    /// Closes standard input, which stops console mode, and waits for the
    /// process to exit, killing it after [`TIMEOUT`].
    fn stop(&mut self) -> Finished {
        drop(self.stdin.take());
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self
                .child
                .try_wait()
                .expect("couldn't check the service process")
            {
                break status;
            }
            if started.elapsed() >= TIMEOUT {
                // Errors only mean that it has just exited.
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!("the service didn't exit within {TIMEOUT:?} of closing stdin");
            }
            thread::sleep(POLL_INTERVAL);
        };
        let stderr = self
            .stderr
            .take()
            .map(|handle| handle.join().expect("the stderr reader panicked"))
            .unwrap_or_default();
        Finished { status, stderr }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Ok(None) = self.child.try_wait() {
            // Errors only mean that it has just exited.
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[test]
fn console_mode_without_a_data_dir_writes_under_local_app_data_only() {
    let _turn = one_at_a_time();
    let sandbox = Sandbox::new("local_app_data");
    let data_dir = sandbox.local_app_data().join("Keitora-dev");

    let mut running =
        Running::start(sandbox.console_command(Some(sandbox.local_app_data().as_os_str())));
    running.wait_until("it opens its store in %LOCALAPPDATA%\\Keitora-dev", || {
        data_dir.join("keitora.db").is_file()
    });
    running.wait_until("it logs to %LOCALAPPDATA%\\Keitora-dev\\logs", || {
        has_log_file(&data_dir.join("logs"))
    });
    let finished = running.stop();

    assert!(
        finished.status.success(),
        "a clean stop exits with code 0: {}\n{}",
        finished.status,
        finished.stderr
    );
    let written = tree(&sandbox.program_data());
    assert!(
        written.is_empty(),
        "console mode wrote under %ProgramData% (the sandbox's stand-in): {written:?}"
    );
    for entry in tree(&sandbox.local_app_data()) {
        assert!(
            entry.starts_with("Keitora-dev"),
            "console mode wrote outside %LOCALAPPDATA%\\Keitora-dev: {}",
            entry.display()
        );
    }
}

#[test]
fn console_mode_without_local_app_data_runs_with_no_data_folder() {
    let _turn = one_at_a_time();
    for (name, local_app_data) in [
        ("unset", None),
        ("relative", Some(OsStr::new("localappdata"))),
    ] {
        let sandbox = Sandbox::new(name);
        let before = tree(&sandbox.root);

        let mut running = Running::start(sandbox.console_command(local_app_data));
        running.assert_stays_running(name);
        let finished = running.stop();

        assert!(
            finished.status.success(),
            "{name}: a clean stop exits with code 0: {}\n{}",
            finished.status,
            finished.stderr
        );
        assert!(
            finished.stderr.contains("LOCALAPPDATA"),
            "{name}: stderr must say that LOCALAPPDATA is the problem:\n{}",
            finished.stderr
        );
        assert_eq!(
            tree(&sandbox.root),
            before,
            "{name}: with no usable LOCALAPPDATA, console mode wrote files \
             (the sandbox holds the working folder and both stand-ins)"
        );
    }
}
