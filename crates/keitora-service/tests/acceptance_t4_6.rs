// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.6, service part: the extension ⇄ service
//! heartbeat. A supported browser without an active extension during a
//! session that blocks a website, or one whose site access the user has
//! withheld (#241), is treated as a blocked app. Test depth: critical.
//!
//! The protocol is tested in `crates/keitora-ipc/tests/acceptance_t4_6.rs`,
//! the native messaging host's forwarding in
//! `crates/keitora-nmh/tests/acceptance_t4_6.rs`, the extension's side in
//! `extension/tests/acceptance/t4-6-*.spec.ts` and the desktop app's in
//! `apps/desktop/tests/acceptance/t4-6-extension-status.spec.ts` and
//! `apps/desktop/src-tauri/tests/acceptance_t4_6.rs`.
//!
//! Everything here runs end to end, as T-2.9's harness does: the real
//! `keitora-service --console` over the real pipe, the real
//! `keitora-nmh.exe`, and fake browsers. A fake browser is a hard link to
//! this test binary under the browser's file name; it starts the real host
//! (directly, or through launchers, as Chrome may start it through
//! `cmd.exe`), and reports through it what the test writes to its standard
//! input. So the service sees the process tree it sees in real use.
//!
//! # What these tests expect beyond the protocol
//!
//! - `keitora_service::extension::BROWSER_GRACE` (15 s) and
//!   `keitora_service::extension::REPORT_EXPIRY` (90 s), public
//!   `std::time::Duration` constants.
//! - Three development settings, environment variables read once at start
//!   by `--console`, in builds with debug assertions only (never in a
//!   release build, never from a client), like `keitora-nmh`'s
//!   `KEITORA_NMH_PIPE`:
//!   - `KEITORA_DEV_BROWSER_EXE_PREFIX=<prefix>`: the browsers are the
//!     programs named `<prefix>chrome.exe` and `<prefix>msedge.exe` instead
//!     of `chrome.exe` and `msedge.exe`, both to tell which browser started
//!     the host and to end a browser. T-2.9's harness sets it for every
//!     console service it starts (`ConsoleService::start`), so that no test
//!     ends the real Chrome or Edge of whoever runs the tests;
//!   - `KEITORA_DEV_BROWSER_GRACE_MS=<ms>`: the grace instead of
//!     `BROWSER_GRACE`;
//!   - `KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS=<ms>`: the expiry instead of
//!     `REPORT_EXPIRY`.
//!
//! # Criteria covered
//!
//! - **S1 (D1, #238) The service tells the browser from the process tree,
//!   never from the message.** `report_extension` is accepted (`ok`) only
//!   from a pipe client one of whose first three ancestors is the browser's
//!   executable (matched by file name, in any folder); from any other client
//!   it is answered `not_permitted` and changes nothing. A `browser` field
//!   in the message changes nothing either.
//!   - `a_client_no_browser_started_is_not_permitted_to_report`
//!   - `a_host_started_by_chrome_reports_for_chrome_and_subscribers_hear_of_it`
//!   - `a_host_three_processes_below_edge_reports_for_edge`
//!   - `a_host_four_processes_below_the_browser_is_not_permitted`
//!   - `the_real_browser_file_names_are_recognized`
//! - **S2 (D2) The status of a browser.** `active` while at least one open
//!   connection from it last reported `site_access: true`;
//!   `no_site_access` while its connections report `false` and none `true`;
//!   `inactive` with none. Closing a connection clears its report at once; a
//!   report expires `REPORT_EXPIRY` after it arrived unless repeated.
//!   - `one_connection_with_site_access_makes_the_browser_active`
//!   - `a_host_started_by_chrome_reports_for_chrome_and_subscribers_hear_of_it`
//!     (closing clears at once)
//!   - `a_report_expires_unless_it_is_repeated`
//!   - `the_grace_and_the_expiry_are_15_and_90_seconds`
//! - **S3 (D3) Reading it.** `get_extension_status` always lists Chrome
//!   then Edge; `extension_status_changed { browsers }` reaches subscribers
//!   when a status changes, and not when a report changes nothing.
//!   - every status test (`statuses` checks the list), and
//!     `a_host_started_by_chrome_reports_for_chrome_and_subscribers_hear_of_it`,
//!     `a_report_expires_unless_it_is_repeated` (events)
//! - **S4 (D4, #241) Enforcement.** While what is blocked now includes a
//!   website, the session starter's browser processes are ended once the
//!   browser has not been `active` for a whole grace, and only processes
//!   seen running for at least the grace; each ending is a block event of
//!   kind `app` named `Google Chrome` or `Microsoft Edge`. Strict or not,
//!   the same. Programs whose names only look like a browser's
//!   (`msedgewebview2.exe`, which the desktop app itself runs, and
//!   `chrome_proxy.exe`) are never ended. Without a session, or with one
//!   that blocks only apps, browsers are left alone.
//!   - `a_browser_without_its_extension_is_ended_after_the_grace_during_a_website_session`
//!   - `withheld_site_access_gets_the_browser_ended_in_a_strict_session`
//!   - `a_browser_whose_extension_reports_within_the_grace_is_left_alone`
//!   - `a_browser_is_ended_only_after_its_extension_is_gone_for_a_whole_grace`
//!   - `browsers_are_left_alone_without_a_session_or_with_only_apps_blocked`
//!   - `the_default_grace_is_15_seconds`
//!
//! # Not covered here
//!
//! - The ancestor must run as the same user as the client, and each
//!   ancestor must have been created before its child (a guard against a
//!   reused process id): every process here runs as one user, and a reused
//!   id can't be staged reliably. For review.
//! - Release builds ignoring the development settings: `--console` only
//!   exists in debug builds. For review.
//!
//! It needs `\\.\pipe\keitora` free and `keitora-nmh.exe` built next to the
//! service (`cargo test --workspace` builds both; alone: `cargo build -p
//! keitora-nmh` first), like `acceptance_t4_1.rs`.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[cfg(debug_assertions)]
#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file uses only part of the browser's side")]
mod native;

use std::time::Duration;

use keitora_service::extension::{BROWSER_GRACE, REPORT_EXPIRY};

#[test]
fn the_grace_and_the_expiry_are_15_and_90_seconds() {
    assert_eq!(BROWSER_GRACE, Duration::from_secs(15));
    assert_eq!(REPORT_EXPIRY, Duration::from_secs(90));
}

#[cfg(debug_assertions)]
mod e2e {
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::mpsc::{self, Receiver};
    use std::thread;
    use std::time::{Duration, Instant};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_core::model::{Blocklist, SitePattern, Target};
    use keitora_ipc::{
        BlockEvent, Browser, BrowserStatus, Event, ExtensionState, PageRequest, ProtocolError,
        Request, Response, TargetKind, ValidatedBlocklist,
    };
    use serde_json::{Value, json};

    use super::harness::{
        BROWSER_PREFIX_ENV, Client, ConsoleService, Dummy, Sandbox, WAIT, app_blocklist, block_on,
        browser_prefix, dummy_name, one_at_a_time, wait_for_engine,
    };
    use super::native::Host;

    use keitora_ipc::ExtensionState::{Active, Inactive, NoSiteAccess};

    /// The name of this suite's folder under Cargo's temporary folder.
    const SUITE: &str = "acceptance_t4_6";

    /// The grace given to the console services of the enforcement tests.
    const GRACE: Duration = Duration::from_secs(3);

    /// How much later than due an ending may come: a scan every 500 ms,
    /// and a loaded machine.
    const SLACK: Duration = Duration::from_secs(4);

    /// How long a status may take to follow a report or a closed
    /// connection: "at once", far less than any expiry.
    const PROMPT: Duration = Duration::from_secs(3);

    const GRACE_ENV: &str = "KEITORA_DEV_BROWSER_GRACE_MS";
    const EXPIRY_ENV: &str = "KEITORA_DEV_EXTENSION_REPORT_EXPIRY_MS";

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

    // -----------------------------------------------------------------------
    // The fake browser
    // -----------------------------------------------------------------------

    /// What every fake browser and launcher runs: this test binary, asked to
    /// run only this test. Started with [`FAKE_ENV`], it starts the next
    /// launcher of [`CHAIN_ENV`], or, at the end of the chain, the host,
    /// and then writes one `report_extension` through the host for each
    /// line `true` or `false` of its standard input, printing each answer.
    /// It does nothing when run with `cargo test -- --ignored`.
    #[test]
    #[ignore = "run only as a fake browser by T-4.6's end-to-end tests"]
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

    fn fake_browser_args() -> [&'static str; 6] {
        [
            "e2e::fake_browser_process",
            "--exact",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
            "-q",
        ]
    }

    /// `keitora-nmh.exe`, next to the service's binary.
    fn host_binary() -> PathBuf {
        Path::new(env!("CARGO_BIN_EXE_keitora-service")).with_file_name("keitora-nmh.exe")
    }

    fn path_text(path: &Path) -> &str {
        path.to_str().expect("a path in UTF-8")
    }

    /// A running fake browser, ended when dropped.
    struct FakeBrowser {
        child: Child,
        stdin: Option<ChildStdin>,
        answers: Receiver<Value>,
        /// When its process existed.
        launched: Instant,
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
        fn launch(browser: &Path, chain: &[&Path]) -> Self {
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

        /// Reports `site_access` through the host and returns the payload
        /// of the service's answer.
        fn report(&mut self, site_access: bool) -> Value {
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

        /// Reports `site_access` and fails the test unless the service
        /// accepts it.
        fn report_ok(&mut self, site_access: bool) {
            let answer = self.report(site_access);
            assert_eq!(
                answer,
                json!({ "type": "ok" }),
                "{}: the service accepts a report from a host the browser started",
                self.name
            );
        }

        /// The extension goes away: the host's input closes, so the host
        /// ends and its connection closes. The browser keeps running.
        fn disconnect(&mut self) {
            drop(self.stdin.take());
        }

        fn exited(&mut self) -> bool {
            self.child
                .try_wait()
                .expect("checks the fake browser")
                .is_some()
        }

        /// Fails the test if the browser exits before `until`.
        fn assert_running_until(&mut self, until: Instant, what: &str) {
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

        /// Fails the test unless the browser exits within `limit` of
        /// `from`.
        fn assert_ended_within(&mut self, from: Instant, limit: Duration, what: &str) {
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

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// The statuses of Chrome and Edge in a list the service sent, which
    /// must name exactly both, Chrome first.
    fn pair(browsers: &[BrowserStatus]) -> [ExtensionState; 2] {
        let named: Vec<Browser> = browsers.iter().map(|entry| entry.browser).collect();
        assert_eq!(
            named,
            vec![Browser::Chrome, Browser::Edge],
            "the service always lists both browsers, Chrome then Edge"
        );
        [browsers[0].status, browsers[1].status]
    }

    async fn statuses(client: &mut Client) -> [ExtensionState; 2] {
        match client.call(Request::GetExtensionStatus).await {
            Response::ExtensionStatus { browsers } => pair(&browsers),
            other => panic!("get_extension_status answered {other:?}"),
        }
    }

    /// Waits at most `limit` for Chrome and Edge to read `expected`.
    async fn wait_for(
        client: &mut Client,
        expected: [ExtensionState; 2],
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
                "{what}: Chrome and Edge read {seen:?}, not {expected:?}, {limit:?} later"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits for the `extension_status_changed` that says `expected`.
    async fn wait_for_event(subscriber: &mut Client, expected: [ExtensionState; 2], what: &str) {
        subscriber
            .events_until(what, |event| {
                matches!(event, Event::ExtensionStatusChanged { browsers } if pair(browsers) == expected)
            })
            .await;
    }

    /// Fails the test if `subscriber` hears of a status change within
    /// `window`.
    async fn assert_no_status_event(subscriber: &mut Client, window: Duration, what: &str) {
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

    async fn subscriber() -> Client {
        let mut client = Client::connect().await;
        client.subscribe().await;
        client
    }

    fn not_permitted() -> Value {
        json!({ "type": "error", "error": { "code": "not_permitted" } })
    }

    /// The settings of a console service with the test prefix and `extra`.
    fn settings(extra: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        let mut env = vec![(BROWSER_PREFIX_ENV, browser_prefix())];
        env.extend(extra.iter().cloned());
        env
    }

    fn grace_setting() -> (&'static str, String) {
        (
            GRACE_ENV,
            u64::try_from(GRACE.as_millis())
                .expect("a short grace")
                .to_string(),
        )
    }

    /// A console service with `env`, its engine up.
    async fn service(sandbox: &Sandbox, env: &[(&'static str, String)]) -> ConsoleService {
        let service = ConsoleService::start_with_env(sandbox, env).await;
        wait_for_engine(WAIT).await;
        service
    }

    /// The test's name for Chrome's or Edge's executable: what the service
    /// takes for it under [`browser_prefix`].
    fn browser_exe(sandbox: &Sandbox, base: &str) -> PathBuf {
        sandbox.dummy(&format!("{}{base}", browser_prefix()))
    }

    /// A launcher between the browser and the host, like `cmd.exe`.
    fn launcher(sandbox: &Sandbox, n: u32) -> PathBuf {
        sandbox.dummy(&dummy_name(&format!("t46-launcher-{n}")))
    }

    /// A blocklist `sites` that blocks one website.
    fn site_blocklist() -> Blocklist {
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

    async fn start_session(client: &mut Client, blocklist: Blocklist, lock: LockKind) {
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
                    preset: PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset"),
                    lock,
                })
                .await,
            Response::Ok,
            "the session starts"
        );
    }

    async fn block_events(client: &mut Client) -> Vec<BlockEvent> {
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

    /// Waits for a block event of kind `app` named `target`, and checks
    /// that no block event names a path or an executable.
    async fn wait_for_block_event(client: &mut Client, target: &str) {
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

    fn later(from: Instant, by: Duration) -> Instant {
        from.checked_add(by).expect("an instant")
    }

    // -----------------------------------------------------------------------
    // S1: who may report, for which browser
    // -----------------------------------------------------------------------

    #[test]
    fn a_client_no_browser_started_is_not_permitted_to_report() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "not_started_by_a_browser");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut events = subscriber().await;
            let mut client = Client::connect().await;

            // This test process, as the desktop app or any program would.
            assert_eq!(
                client
                    .call(Request::ReportExtension { site_access: true })
                    .await,
                Response::Error {
                    error: ProtocolError::NotPermitted
                },
                "a client that no browser started can't report"
            );
            assert_eq!(
                client
                    .call_raw(
                        r#"{"v":1,"id":"t46-named","kind":"request","payload":{"type":"report_extension","site_access":true,"browser":"chrome"}}"#
                    )
                    .await,
                Response::Error {
                    error: ProtocolError::NotPermitted
                },
                "naming the browser in the message changes nothing"
            );

            // A host started by programs whose names only look like a
            // browser's: Chrome's own proxy, and WebView2, which the desktop
            // app runs.
            for base in ["chrome_proxy.exe", "msedgewebview2.exe", "chrome.exe.exe"] {
                let mut fake = FakeBrowser::launch(&browser_exe(&sandbox, base), &[]);
                assert_eq!(
                    fake.report(true),
                    not_permitted(),
                    "a host under {base} can't report"
                );
            }

            assert_eq!(statuses(&mut client).await, [Inactive, Inactive]);
            assert_no_status_event(&mut events, Duration::from_secs(1), "refused reports").await;
        });
    }

    #[test]
    fn a_host_started_by_chrome_reports_for_chrome_and_subscribers_hear_of_it() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "chrome_reports");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut events = subscriber().await;
            let mut client = Client::connect().await;
            assert_eq!(
                statuses(&mut client).await,
                [Inactive, Inactive],
                "no browser has reported yet"
            );

            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            chrome.report_ok(true);
            wait_for(&mut client, [Active, Inactive], PROMPT, "Chrome reported").await;
            wait_for_event(&mut events, [Active, Inactive], "Chrome became active").await;

            // The same report again changes nothing, so nobody hears of it.
            chrome.report_ok(true);
            assert_eq!(statuses(&mut client).await, [Active, Inactive]);
            assert_no_status_event(&mut events, Duration::from_secs(1), "a repeated report").await;

            // The extension goes away: its report goes with its connection.
            chrome.disconnect();
            wait_for(
                &mut client,
                [Inactive, Inactive],
                PROMPT,
                "Chrome's host disconnected",
            )
            .await;
            wait_for_event(&mut events, [Inactive, Inactive], "Chrome became inactive").await;
        });
    }

    #[test]
    fn a_host_three_processes_below_edge_reports_for_edge() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "edge_through_launchers");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut client = Client::connect().await;
            let first = launcher(&sandbox, 1);
            let second = launcher(&sandbox, 2);

            // Edge, then two launchers, then the host: Edge is the host's
            // third ancestor.
            let mut edge = FakeBrowser::launch(
                &browser_exe(&sandbox, "msedge.exe"),
                &[first.as_path(), second.as_path()],
            );
            edge.report_ok(true);

            wait_for(&mut client, [Inactive, Active], PROMPT, "Edge reported").await;
        });
    }

    #[test]
    fn a_host_four_processes_below_the_browser_is_not_permitted() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "too_far_below");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut client = Client::connect().await;
            let launchers = [
                launcher(&sandbox, 1),
                launcher(&sandbox, 2),
                launcher(&sandbox, 3),
            ];
            let chain: Vec<&Path> = launchers.iter().map(PathBuf::as_path).collect();

            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &chain);

            assert_eq!(
                chrome.report(true),
                not_permitted(),
                "only the host's first three ancestors are looked at"
            );
            assert_eq!(statuses(&mut client).await, [Inactive, Inactive]);
        });
    }

    #[test]
    fn the_real_browser_file_names_are_recognized() {
        // No prefix: the browsers are `chrome.exe` and `msedge.exe`. No
        // session is started, so nothing is ended.
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "real_names");
        block_on(async {
            let _service = service(&sandbox, &[]).await;
            let mut client = Client::connect().await;

            let mut chrome = FakeBrowser::launch(&sandbox.dummy("chrome.exe"), &[]);
            chrome.report_ok(true);
            let mut edge = FakeBrowser::launch(&sandbox.dummy("msedge.exe"), &[]);
            edge.report_ok(false);

            wait_for(
                &mut client,
                [Active, NoSiteAccess],
                PROMPT,
                "chrome.exe and msedge.exe reported",
            )
            .await;
        });
    }

    // -----------------------------------------------------------------------
    // S2: the status of a browser
    // -----------------------------------------------------------------------

    #[test]
    fn one_connection_with_site_access_makes_the_browser_active() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "connections");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut client = Client::connect().await;
            let exe = browser_exe(&sandbox, "chrome.exe");
            let mut first = FakeBrowser::launch(&exe, &[]);
            let mut second = FakeBrowser::launch(&exe, &[]);

            first.report_ok(false);
            wait_for(
                &mut client,
                [NoSiteAccess, Inactive],
                PROMPT,
                "access withheld",
            )
            .await;
            second.report_ok(true);
            wait_for(&mut client, [Active, Inactive], PROMPT, "one with access").await;
            second.disconnect();
            wait_for(
                &mut client,
                [NoSiteAccess, Inactive],
                PROMPT,
                "the one with access left",
            )
            .await;

            // A connection's last report is the one that counts.
            first.report_ok(true);
            wait_for(&mut client, [Active, Inactive], PROMPT, "access granted").await;
            first.report_ok(false);
            wait_for(
                &mut client,
                [NoSiteAccess, Inactive],
                PROMPT,
                "access withheld again",
            )
            .await;
            first.disconnect();
            wait_for(&mut client, [Inactive, Inactive], PROMPT, "no connection").await;
        });
    }

    #[test]
    fn a_report_expires_unless_it_is_repeated() {
        let expiry = Duration::from_secs(3);
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "expiry");
        block_on(async {
            let expiry_ms = u64::try_from(expiry.as_millis()).expect("short");
            let _service =
                service(&sandbox, &settings(&[(EXPIRY_ENV, expiry_ms.to_string())])).await;
            let mut events = subscriber().await;
            let mut client = Client::connect().await;
            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);

            chrome.report_ok(true);
            wait_for(&mut client, [Active, Inactive], PROMPT, "Chrome reported").await;
            wait_for_event(&mut events, [Active, Inactive], "Chrome became active").await;

            // Reported again well within the expiry, it stays active, and
            // nobody hears of a change.
            let mut last = Instant::now();
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                chrome.report_ok(true);
                last = Instant::now();
                assert_eq!(
                    statuses(&mut client).await,
                    [Active, Inactive],
                    "a repeated report keeps Chrome active"
                );
            }
            assert_no_status_event(&mut events, Duration::from_millis(500), "repeated reports")
                .await;

            // Then the extension stops reporting, its connection still open.
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(
                last.elapsed() < expiry,
                "test timing: still within the expiry"
            );
            assert_eq!(
                statuses(&mut client).await,
                [Active, Inactive],
                "a report lasts until it expires"
            );
            wait_for(
                &mut client,
                [Inactive, Inactive],
                expiry + PROMPT,
                "the last report expired",
            )
            .await;
            assert!(
                last.elapsed() >= expiry,
                "the report expired only after {:?}, before the expiry of {expiry:?}",
                last.elapsed()
            );
            wait_for_event(&mut events, [Inactive, Inactive], "the report expired").await;

            // A new report on the same connection counts again.
            chrome.report_ok(true);
            wait_for(
                &mut client,
                [Active, Inactive],
                PROMPT,
                "Chrome reported again",
            )
            .await;
        });
    }

    // -----------------------------------------------------------------------
    // S4: enforcement
    // -----------------------------------------------------------------------

    #[test]
    fn a_browser_without_its_extension_is_ended_after_the_grace_during_a_website_session() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "ended_after_grace");
        block_on(async {
            let _service = service(&sandbox, &settings(&[grace_setting()])).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;

            let mut proxy = Dummy::launch(&browser_exe(&sandbox, "chrome_proxy.exe"));
            let mut webview = Dummy::launch(&browser_exe(&sandbox, "msedgewebview2.exe"));
            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            let launched = chrome.launched;

            chrome.assert_running_until(
                later(launched, GRACE - Duration::from_millis(500)),
                "a browser just started gets the whole grace to connect",
            );
            chrome.assert_ended_within(launched, GRACE + SLACK, "Chrome without its extension");
            wait_for_block_event(&mut client, "Google Chrome").await;

            proxy.assert_running("a program named like Chrome's proxy is not Chrome");
            webview.assert_running("WebView2 is not Edge");
            proxy.assert_left_running("chrome_proxy.exe");
            webview.assert_left_running("msedgewebview2.exe");
        });
    }

    #[test]
    fn withheld_site_access_gets_the_browser_ended_in_a_strict_session() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "withheld_access_strict");
        block_on(async {
            let _service = service(&sandbox, &settings(&[grace_setting()])).await;
            let mut client = Client::connect().await;
            let mut edge = FakeBrowser::launch(&browser_exe(&sandbox, "msedge.exe"), &[]);
            edge.report_ok(false);
            wait_for(
                &mut client,
                [Inactive, NoSiteAccess],
                PROMPT,
                "access withheld",
            )
            .await;
            // Connected, but without site access for longer than the grace.
            tokio::time::sleep(GRACE + Duration::from_secs(1)).await;
            edge.assert_running_until(Instant::now(), "nothing is ended without a session");

            let started = Instant::now();
            start_session(&mut client, site_blocklist(), LockKind::UntilTimerEnds).await;

            edge.assert_ended_within(
                started,
                GRACE + SLACK,
                "Edge with its extension connected but its site access withheld",
            );
            wait_for_block_event(&mut client, "Microsoft Edge").await;
        });
    }

    #[test]
    fn a_browser_whose_extension_reports_within_the_grace_is_left_alone() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "reports_within_grace");
        block_on(async {
            let _service = service(&sandbox, &settings(&[grace_setting()])).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;

            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            let launched = chrome.launched;
            tokio::time::sleep(Duration::from_secs(1)).await;
            chrome.report_ok(true);

            chrome.assert_running_until(
                later(launched, GRACE + Duration::from_secs(3)),
                "Chrome whose extension connected within the grace",
            );
            assert!(
                block_events(&mut client).await.is_empty(),
                "nothing was blocked"
            );
        });
    }

    #[test]
    fn a_browser_is_ended_only_after_its_extension_is_gone_for_a_whole_grace() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "gone_for_a_whole_grace");
        block_on(async {
            let _service = service(&sandbox, &settings(&[grace_setting()])).await;
            let mut client = Client::connect().await;
            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            chrome.report_ok(true);
            start_session(&mut client, site_blocklist(), LockKind::None).await;
            tokio::time::sleep(GRACE + Duration::from_secs(1)).await;
            chrome.assert_running_until(Instant::now(), "an active browser is left alone");

            // Site access withheld for less than the grace, then given back.
            chrome.report_ok(false);
            let withheld = Instant::now();
            tokio::time::sleep(GRACE / 2).await;
            chrome.report_ok(true);
            chrome.assert_running_until(
                later(withheld, GRACE + Duration::from_secs(2)),
                "a browser without its extension for less than the grace",
            );

            // The extension goes away for good.
            chrome.disconnect();
            let gone = Instant::now();
            chrome.assert_running_until(
                later(gone, GRACE - Duration::from_millis(500)),
                "the grace counts from when the extension went away",
            );
            chrome.assert_ended_within(gone, GRACE + SLACK, "Chrome after its extension left");
            wait_for_block_event(&mut client, "Google Chrome").await;
        });
    }

    #[test]
    fn browsers_are_left_alone_without_a_session_or_with_only_apps_blocked() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "left_alone");
        block_on(async {
            let _service = service(&sandbox, &settings(&[grace_setting()])).await;
            let mut client = Client::connect().await;
            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            let mut edge = FakeBrowser::launch(&browser_exe(&sandbox, "msedge.exe"), &[]);
            edge.report_ok(false);

            let until = later(Instant::now(), GRACE + Duration::from_secs(2));
            chrome.assert_running_until(until, "no session");
            edge.assert_running_until(until, "no session");

            let never = dummy_name("t46-never-started");
            start_session(
                &mut client,
                app_blocklist("apps", "Apps", &[&never]),
                LockKind::UntilTimerEnds,
            )
            .await;
            let until = later(Instant::now(), GRACE + Duration::from_secs(2));
            chrome.assert_running_until(until, "a session that blocks only apps");
            edge.assert_running_until(until, "a session that blocks only apps");
            assert!(
                block_events(&mut client).await.is_empty(),
                "nothing was blocked"
            );
        });
    }

    #[test]
    fn the_default_grace_is_15_seconds() {
        let grace = Duration::from_secs(15);
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "default_grace");
        block_on(async {
            let _service = service(&sandbox, &settings(&[])).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;

            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            let launched = chrome.launched;

            chrome.assert_running_until(
                later(launched, grace - Duration::from_secs(1)),
                "the default grace",
            );
            chrome.assert_ended_within(launched, grace + SLACK, "Chrome after the default grace");
            wait_for_block_event(&mut client, "Google Chrome").await;
        });
    }
}
