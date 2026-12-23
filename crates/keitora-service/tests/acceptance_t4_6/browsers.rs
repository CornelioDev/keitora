// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the browser tests of T-4.6 and T-4.7 share: fake browsers that start
//! the real native messaging host, console services that take the browsers
//! to be programs no one else runs, and sessions that block a website.
//!
//! # Reuse
//!
//! An integration test of this package includes it, after T-2.9's harness
//! and the native messaging host's browser side, with
//!
//! ```text
//! #[cfg(debug_assertions)]
//! #[path = "acceptance_t2_9/harness.rs"]
//! mod harness;
//!
//! #[cfg(debug_assertions)]
//! #[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
//! mod native;
//!
//! #[cfg(debug_assertions)]
//! #[path = "acceptance_t4_6/browsers.rs"]
//! mod browsers;
//! ```
//!
//! all three at the test crate's root: this module uses them as
//! `super::harness` and `super::native`. The fake browser is the ignored
//! test `fake_browser_process` of this module, wherever the module is
//! declared: [`FakeBrowser::launch`] finds its name with `module_path!`.
//!
//! This file is under `tests/acceptance_t4_6/`, so it is an acceptance test
//! (`**/tests/acceptance*`): only the QA engineer changes it, in a `test(`
//! commit of its own.
//!
//! # The fake browser
//!
//! A fake browser is a hard link to the running test binary under the
//! browser's file name; it starts the real host (directly, or through
//! launchers, as Chrome may start it through `cmd.exe`), and reports
//! through it what the test writes to its standard input. So the service
//! sees the process tree it sees in real use.

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{Blocklist, SitePattern, Target};
use keitora_ipc::{
    BlockEvent, Browser, BrowserStatus, Event, ExtensionState, PageRequest, Request, Response,
    TargetKind, ValidatedBlocklist,
};
use serde_json::{Value, json};

use super::harness::{
    BROWSER_PREFIX_ENV, Client, ConsoleService, Sandbox, WAIT, browser_prefix, wait_for_engine,
};
use super::native::Host;

/// The development setting (T-4.6) that sets the browsers' grace, in
/// milliseconds.
pub(crate) const GRACE_ENV: &str = "KEITORA_DEV_BROWSER_GRACE_MS";

/// The development setting (T-4.6) that sets the reports' expiry, in
/// milliseconds.
pub(crate) const EXPIRY_ENV: &str = "KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS";

/// Set in a fake browser's environment: it acts only then.
const FAKE_ENV: &str = "KEITORA_T46_FAKE_BROWSER";
/// The host a fake browser starts.
const HOST_ENV: &str = "KEITORA_T46_HOST";
/// The launchers still to start before the host, separated by `|`.
const CHAIN_ENV: &str = "KEITORA_T46_CHAIN";
/// Set for the browser itself, which keeps running once its host is
/// gone, as a browser does when its extension is.
const LINGER_ENV: &str = "KEITORA_T46_LINGER";
/// What starts each answer a fake browser prints on its standard output.
const ANSWER_PREFIX: &str = "T46-ANSWER ";

/// How long a fake browser keeps running unless something ends it.
const LIFETIME: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------
// The fake browser
// ---------------------------------------------------------------------------

/// What every fake browser and launcher runs: this test binary, asked to
/// run only this test. Started with [`FAKE_ENV`], it starts the next
/// launcher of [`CHAIN_ENV`], or, at the end of the chain, the host, and
/// then writes one `report_extension` through the host for each line
/// `true` or `false` of its standard input, printing each answer. It does
/// nothing when run with `cargo test -- --ignored`.
#[test]
#[ignore = "run only as a fake browser by the browser tests"]
fn fake_browser_process() {
    if std::env::var_os(FAKE_ENV).is_none() {
        return;
    }
    let chain = std::env::var(CHAIN_ENV).unwrap_or_default();
    let mut launchers = chain.split('|').filter(|part| !part.is_empty());
    if let Some(next) = launchers.next() {
        let rest: Vec<&str> = launchers.collect();
        let _ = Command::new(next)
            .args(fake_browser_args())
            .env(CHAIN_ENV, rest.join("|"))
            .env_remove(LINGER_ENV)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::null())
            .status();
    } else {
        let host = std::env::var_os(HOST_ENV).expect("the host's path");
        let mut host = Host::spawn(Path::new(&host), |_| {});
        let mut count = 0_u32;
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            let site_access = match line.trim() {
                "true" => true,
                "false" => false,
                _ => continue,
            };
            count += 1;
            let id = format!("t46-report-{count}");
            host.send(&json!({
                "v": 1, "id": id, "kind": "request",
                "payload": { "type": "report_extension", "site_access": site_access }
            }));
            let answer = host.response_to(&id);
            println!("{ANSWER_PREFIX}{}", answer["payload"]);
        }
        drop(host);
    }
    if std::env::var_os(LINGER_ENV).is_some() {
        thread::sleep(LIFETIME);
    }
}

/// The name the test harness knows `fake_browser_process` by: its path
/// without the crate's name, wherever this module is declared.
fn fake_browser_test_name() -> String {
    match module_path!().split_once("::") {
        Some((_crate, module)) => format!("{module}::fake_browser_process"),
        None => "fake_browser_process".to_owned(),
    }
}

fn fake_browser_args() -> Vec<String> {
    let mut args = vec![fake_browser_test_name()];
    args.extend(
        [
            "--exact",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
            "-q",
        ]
        .map(str::to_owned),
    );
    args
}

/// `keitora-nmh.exe`, next to the service's binary.
fn host_binary() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_keitora-service")).with_file_name("keitora-nmh.exe")
}

fn path_text(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

/// A running fake browser, ended when dropped.
pub(crate) struct FakeBrowser {
    child: Child,
    stdin: Option<ChildStdin>,
    answers: Receiver<Value>,
    /// When its process existed.
    pub(crate) launched: Instant,
    /// Its file name, for messages.
    name: String,
}

impl Drop for FakeBrowser {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl FakeBrowser {
    /// Starts the browser at `browser`, which starts the launchers of
    /// `chain` in turn, the last of which (or the browser itself) starts
    /// the host.
    pub(crate) fn launch(browser: &Path, chain: &[&Path]) -> Self {
        let host = host_binary();
        assert!(
            host.is_file(),
            "{} doesn't exist; build it first (`cargo build -p keitora-nmh`)",
            host.display()
        );
        let chain: Vec<&str> = chain.iter().map(|path| path_text(path)).collect();
        let mut child = Command::new(browser)
            .args(fake_browser_args())
            .env(FAKE_ENV, "1")
            .env(HOST_ENV, &host)
            .env(CHAIN_ENV, chain.join("|"))
            .env(LINGER_ENV, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| {
                panic!(
                    "couldn't start the fake browser {}: {error}",
                    browser.display()
                )
            });
        let launched = Instant::now();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().expect("piped");
        let (sender, answers) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                if let Some(answer) = line.strip_prefix(ANSWER_PREFIX) {
                    let value: Value =
                        serde_json::from_str(answer).expect("the fake browser prints JSON");
                    if sender.send(value).is_err() {
                        return;
                    }
                }
            }
        });
        let name = browser
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a file name")
            .to_owned();
        Self {
            child,
            stdin,
            answers,
            launched,
            name,
        }
    }

    /// Reports `site_access` through the host and returns the payload of
    /// the service's answer.
    pub(crate) fn report(&mut self, site_access: bool) -> Value {
        let stdin = self.stdin.as_mut().expect("still connected");
        writeln!(stdin, "{site_access}").expect("writes to the fake browser");
        stdin.flush().expect("flushes");
        self.answers.recv_timeout(WAIT).unwrap_or_else(|_| {
            panic!(
                "{}: no answer to report_extension within {WAIT:?} (did the host start and \
                 forward it?)",
                self.name
            )
        })
    }

    /// Reports `site_access` and fails the test unless the service accepts
    /// it.
    pub(crate) fn report_ok(&mut self, site_access: bool) {
        let answer = self.report(site_access);
        assert_eq!(
            answer,
            json!({ "type": "ok" }),
            "{}: the service accepts a report from a host the browser started",
            self.name
        );
    }

    /// The extension goes away: the host's input closes, so the host ends
    /// and its connection closes. The browser keeps running.
    pub(crate) fn disconnect(&mut self) {
        drop(self.stdin.take());
    }

    fn exited(&mut self) -> bool {
        self.child
            .try_wait()
            .expect("checks the fake browser")
            .is_some()
    }

    /// Fails the test if the browser exits before `until`.
    pub(crate) fn assert_running_until(&mut self, until: Instant, what: &str) {
        while Instant::now() < until {
            assert!(
                !self.exited(),
                "{what}: {} was ended {:?} after it started, too early",
                self.name,
                self.launched.elapsed()
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!self.exited(), "{what}: {} was ended too early", self.name);
    }

    /// Fails the test unless the browser exits within `limit` of `from`.
    pub(crate) fn assert_ended_within(&mut self, from: Instant, limit: Duration, what: &str) {
        let deadline = from.checked_add(limit).expect("a deadline");
        loop {
            if self.exited() {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {} still runs {limit:?} later; it should have been ended",
                self.name
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

// ---------------------------------------------------------------------------
// Console services and browsers' names
// ---------------------------------------------------------------------------

/// The settings of a console service with the test prefix and `extra`.
pub(crate) fn settings(extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
    let mut env = vec![(BROWSER_PREFIX_ENV, browser_prefix())];
    env.extend(extra.iter().cloned());
    env
}

/// The setting that makes the browsers' grace `grace`.
pub(crate) fn grace_setting(grace: Duration) -> (&'static str, String) {
    (
        GRACE_ENV,
        u64::try_from(grace.as_millis())
            .expect("a short grace")
            .to_string(),
    )
}

/// A console service with `env`, its engine up.
pub(crate) async fn service(sandbox: &Sandbox, env: &[(&'static str, String)]) -> ConsoleService {
    let service = ConsoleService::start_with_env(sandbox, env).await;
    wait_for_engine(WAIT).await;
    service
}

/// The test's name for a browser's executable `base` (`chrome.exe`,
/// `firefox.exe`…): what the service takes for it under
/// [`browser_prefix`].
pub(crate) fn browser_exe(sandbox: &Sandbox, base: &str) -> PathBuf {
    sandbox.dummy(&format!("{}{base}", browser_prefix()))
}

/// The answer the service gives a report it refuses.
pub(crate) fn not_permitted() -> Value {
    json!({ "type": "error", "error": { "code": "not_permitted" } })
}

/// The statuses of Chrome, Edge and Brave in a list the service sent, which
/// must name exactly the three supported browsers, in that order (T-4.6;
/// Brave since T-4.7).
pub(crate) fn listed(browsers: &[BrowserStatus]) -> [ExtensionState; 3] {
    let named: Vec<Browser> = browsers.iter().map(|entry| entry.browser).collect();
    assert_eq!(
        named,
        vec![Browser::Chrome, Browser::Edge, Browser::Brave],
        "the service always lists every supported browser: Chrome, Edge, then Brave"
    );
    [browsers[0].status, browsers[1].status, browsers[2].status]
}

/// The statuses of Chrome, Edge and Brave, as `get_extension_status` reads
/// them.
pub(crate) async fn statuses(client: &mut Client) -> [ExtensionState; 3] {
    match client.call(Request::GetExtensionStatus).await {
        Response::ExtensionStatus { browsers } => listed(&browsers),
        other => panic!("get_extension_status answered {other:?}"),
    }
}

/// Waits at most `limit` for Chrome, Edge and Brave to read `expected`.
pub(crate) async fn wait_for(
    client: &mut Client,
    expected: [ExtensionState; 3],
    limit: Duration,
    what: &str,
) {
    let start = Instant::now();
    loop {
        let seen = statuses(client).await;
        if seen == expected {
            return;
        }
        assert!(
            start.elapsed() < limit,
            "{what}: the browsers read {seen:?}, not {expected:?}, {limit:?} later"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits for the `extension_status_changed` that says `expected`.
pub(crate) async fn wait_for_event(
    subscriber: &mut Client,
    expected: [ExtensionState; 3],
    what: &str,
) {
    subscriber
        .events_until(what, |event| {
            matches!(event, Event::ExtensionStatusChanged { browsers } if listed(browsers) == expected)
        })
        .await;
}

/// Fails the test if `subscriber` hears of a status change within
/// `window`.
pub(crate) async fn assert_no_status_event(subscriber: &mut Client, window: Duration, what: &str) {
    let deadline = Instant::now().checked_add(window).expect("a deadline");
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        match subscriber.next_event(left).await {
            Some(Event::ExtensionStatusChanged { browsers }) => {
                panic!("{what}: unexpected extension_status_changed {browsers:?}")
            }
            Some(_) => {}
            None => return,
        }
    }
}

/// A new connection, subscribed to the service's events.
pub(crate) async fn subscriber() -> Client {
    let mut client = Client::connect().await;
    client.subscribe().await;
    client
}

// ---------------------------------------------------------------------------
// Sessions that block a website
// ---------------------------------------------------------------------------

/// A blocklist `sites` that blocks one website.
pub(crate) fn site_blocklist() -> Blocklist {
    let blocklist = Blocklist {
        id: "sites".to_owned(),
        name: "Sites".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::Site {
            pattern: SitePattern::new("news.example.com"),
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

/// Stores `blocklist` and starts a session on it with `preset` and `lock`.
pub(crate) async fn start_session_with(
    client: &mut Client,
    blocklist: Blocklist,
    preset: PomodoroPreset,
    lock: LockKind,
) {
    let id = blocklist.id.clone();
    assert_eq!(
        client
            .call(Request::UpsertBlocklist {
                blocklist: ValidatedBlocklist::new(blocklist).expect("a valid blocklist"),
            })
            .await,
        Response::Ok
    );
    assert_eq!(
        client
            .call(Request::StartSession {
                blocklist_id: id,
                preset,
                lock,
            })
            .await,
        Response::Ok,
        "the session starts"
    );
}

/// Stores `blocklist` and starts a 25-minute focus on it with `lock`.
pub(crate) async fn start_session(client: &mut Client, blocklist: Blocklist, lock: LockKind) {
    start_session_with(
        client,
        blocklist,
        PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset"),
        lock,
    )
    .await;
}

/// Every block event recorded so far (at most 100).
pub(crate) async fn block_events(client: &mut Client) -> Vec<BlockEvent> {
    match client
        .call(Request::GetBlockEvents {
            page: PageRequest::new(0, 100).expect("a valid page"),
        })
        .await
    {
        Response::BlockEvents { items, .. } => items,
        other => panic!("get_block_events answered {other:?}"),
    }
}

/// Waits for a block event of kind `app` named `target`, and checks that
/// no block event names a path or an executable.
pub(crate) async fn wait_for_block_event(client: &mut Client, target: &str) {
    let start = Instant::now();
    loop {
        let events = block_events(client).await;
        for event in &events {
            assert!(
                !event.target.contains('\\') && !event.target.contains(".exe"),
                "a block event never names a path or an executable: {event:?}"
            );
        }
        if events
            .iter()
            .any(|event| event.kind == TargetKind::App && event.target == target)
        {
            return;
        }
        assert!(
            start.elapsed() < WAIT,
            "no block event of kind app named {target:?}; events: {events:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// `from` plus `by`.
pub(crate) fn later(from: Instant, by: Duration) -> Instant {
    from.checked_add(by).expect("an instant")
}
