// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the monitor's unit tests share: an engine on a store of its own,
//! and dummy programs to block, which are hard links to the test binary
//! that only sleep.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use keitora_core::model::{AppIdentifiers, Blocklist, Target};
use keitora_ipc::Event;

use crate::clock::SystemClock;
use crate::engine::{EventSink, ServiceEngine};
use crate::store::Store;

/// Set in a dummy's environment, so that the ignored dummy test sleeps only
/// when it runs as a dummy.
pub(super) const DUMMY_ENV: &str = "KEITORA_MONITOR_UNIT_DUMMY";

/// Drops every event.
#[derive(Debug)]
pub(super) struct NoEvents;

impl EventSink for NoEvents {
    fn publish(&self, _event: Event) {}
}

/// A fresh folder for one test, next to the test binary, so that a hard
/// link to the binary can be made in it.
pub(super) fn sandbox(test_name: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test binary's path");
    let dir = exe
        .parent()
        .expect("a folder")
        .join("keitora-monitor-unit-tests")
        .join(format!("{test_name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("creates the sandbox");
    dir
}

/// An engine with the service's clock on a store in `dir/data` holding
/// `blocklists`.
pub(super) fn engine(dir: &Path, blocklists: &[Blocklist]) -> Arc<ServiceEngine> {
    let mut store = Store::open(dir.join("data")).expect("opens");
    for blocklist in blocklists {
        store.put_blocklist(blocklist).expect("stores");
    }
    Arc::new(
        ServiceEngine::new(store, Arc::new(SystemClock::new()), Arc::new(NoEvents))
            .expect("starts"),
    )
}

/// The blocklist `work`, blocking the program named `exe`.
pub(super) fn blocking(exe: &str) -> Blocklist {
    Blocklist {
        id: "work".to_owned(),
        name: "Work".to_owned(),
        color: "#112233".to_owned(),
        targets: vec![Target::App {
            name: exe.to_owned(),
            ids: AppIdentifiers {
                windows_exe: Some(exe.to_owned()),
                ..AppIdentifiers::default()
            },
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    }
}

/// A running dummy, killed when dropped.
#[derive(Debug)]
pub(super) struct Dummy(Child);

impl Drop for Dummy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Dummy {
    /// Starts a dummy named `exe` in `dir`: a hard link to the test binary
    /// (a copy if linking fails) that runs the ignored test `test`, which
    /// sleeps while [`DUMMY_ENV`] is set.
    pub(super) fn launch(dir: &Path, exe: &str, test: &str) -> Self {
        let own = std::env::current_exe().expect("the test binary's path");
        let path = dir.join(exe);
        if fs::hard_link(&own, &path).is_err() {
            fs::copy(&own, &path).expect("copies the test binary");
        }
        let child = Command::new(&path)
            .args([test, "--exact", "--ignored", "--test-threads=1", "-q"])
            .env(DUMMY_ENV, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("starts the dummy");
        Self(child)
    }

    /// Whether it exits within `limit`.
    pub(super) fn exits_within(&mut self, limit: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < limit {
            if self.0.try_wait().expect("checks the dummy").is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }
}
