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
//! input. So the service sees the process tree it sees in real use. The
//! fake browser and the session helpers are in `acceptance_t4_6/browsers.rs`,
//! which `acceptance_t4_7.rs` shares.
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
//!   then Edge (then Brave, a supported browser since T-4.7, which these
//!   tests expect to stay `inactive`);
//!   `extension_status_changed { browsers }` reaches subscribers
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

#[cfg(debug_assertions)]
#[path = "acceptance_t4_6/browsers.rs"]
mod browsers;

use std::time::Duration;

use keitora_service::extension::{BROWSER_GRACE, REPORT_EXPIRY};

#[test]
fn the_grace_and_the_expiry_are_15_and_90_seconds() {
    assert_eq!(BROWSER_GRACE, Duration::from_secs(15));
    assert_eq!(REPORT_EXPIRY, Duration::from_secs(90));
}

#[cfg(debug_assertions)]
mod e2e {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use keitora_core::engine::LockKind;
    use keitora_ipc::{ProtocolError, Request, Response};

    use super::browsers::{
        EXPIRY_ENV, FakeBrowser, assert_no_status_event, block_events, browser_exe, grace_setting,
        later, not_permitted, service, settings, site_blocklist, start_session, statuses,
        subscriber, wait_for, wait_for_block_event, wait_for_event,
    };
    use super::harness::{
        Client, Dummy, Sandbox, app_blocklist, block_on, dummy_name, one_at_a_time,
    };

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

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// A launcher between the browser and the host, like `cmd.exe`.
    fn launcher(sandbox: &Sandbox, n: u32) -> PathBuf {
        sandbox.dummy(&dummy_name(&format!("t46-launcher-{n}")))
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

            assert_eq!(statuses(&mut client).await, [Inactive, Inactive, Inactive]);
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
                [Inactive, Inactive, Inactive],
                "no browser has reported yet"
            );

            let mut chrome = FakeBrowser::launch(&browser_exe(&sandbox, "chrome.exe"), &[]);
            chrome.report_ok(true);
            wait_for(
                &mut client,
                [Active, Inactive, Inactive],
                PROMPT,
                "Chrome reported",
            )
            .await;
            wait_for_event(
                &mut events,
                [Active, Inactive, Inactive],
                "Chrome became active",
            )
            .await;

            // The same report again changes nothing, so nobody hears of it.
            chrome.report_ok(true);
            assert_eq!(statuses(&mut client).await, [Active, Inactive, Inactive]);
            assert_no_status_event(&mut events, Duration::from_secs(1), "a repeated report").await;

            // The extension goes away: its report goes with its connection.
            chrome.disconnect();
            wait_for(
                &mut client,
                [Inactive, Inactive, Inactive],
                PROMPT,
                "Chrome's host disconnected",
            )
            .await;
            wait_for_event(
                &mut events,
                [Inactive, Inactive, Inactive],
                "Chrome became inactive",
            )
            .await;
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

            wait_for(
                &mut client,
                [Inactive, Active, Inactive],
                PROMPT,
                "Edge reported",
            )
            .await;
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
            assert_eq!(statuses(&mut client).await, [Inactive, Inactive, Inactive]);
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
                [Active, NoSiteAccess, Inactive],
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
                [NoSiteAccess, Inactive, Inactive],
                PROMPT,
                "access withheld",
            )
            .await;
            second.report_ok(true);
            wait_for(
                &mut client,
                [Active, Inactive, Inactive],
                PROMPT,
                "one with access",
            )
            .await;
            second.disconnect();
            wait_for(
                &mut client,
                [NoSiteAccess, Inactive, Inactive],
                PROMPT,
                "the one with access left",
            )
            .await;

            // A connection's last report is the one that counts.
            first.report_ok(true);
            wait_for(
                &mut client,
                [Active, Inactive, Inactive],
                PROMPT,
                "access granted",
            )
            .await;
            first.report_ok(false);
            wait_for(
                &mut client,
                [NoSiteAccess, Inactive, Inactive],
                PROMPT,
                "access withheld again",
            )
            .await;
            first.disconnect();
            wait_for(
                &mut client,
                [Inactive, Inactive, Inactive],
                PROMPT,
                "no connection",
            )
            .await;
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
            wait_for(
                &mut client,
                [Active, Inactive, Inactive],
                PROMPT,
                "Chrome reported",
            )
            .await;
            wait_for_event(
                &mut events,
                [Active, Inactive, Inactive],
                "Chrome became active",
            )
            .await;

            // Reported again well within the expiry, it stays active, and
            // nobody hears of a change.
            let mut last = Instant::now();
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_secs(1)).await;
                chrome.report_ok(true);
                last = Instant::now();
                assert_eq!(
                    statuses(&mut client).await,
                    [Active, Inactive, Inactive],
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
                [Active, Inactive, Inactive],
                "a report lasts until it expires"
            );
            wait_for(
                &mut client,
                [Inactive, Inactive, Inactive],
                expiry + PROMPT,
                "the last report expired",
            )
            .await;
            assert!(
                last.elapsed() >= expiry,
                "the report expired only after {:?}, before the expiry of {expiry:?}",
                last.elapsed()
            );
            wait_for_event(
                &mut events,
                [Inactive, Inactive, Inactive],
                "the report expired",
            )
            .await;

            // A new report on the same connection counts again.
            chrome.report_ok(true);
            wait_for(
                &mut client,
                [Active, Inactive, Inactive],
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
            let _service = service(&sandbox, &settings(&[grace_setting(GRACE)])).await;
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
            let _service = service(&sandbox, &settings(&[grace_setting(GRACE)])).await;
            let mut client = Client::connect().await;
            let mut edge = FakeBrowser::launch(&browser_exe(&sandbox, "msedge.exe"), &[]);
            edge.report_ok(false);
            wait_for(
                &mut client,
                [Inactive, NoSiteAccess, Inactive],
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
            let _service = service(&sandbox, &settings(&[grace_setting(GRACE)])).await;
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
            let _service = service(&sandbox, &settings(&[grace_setting(GRACE)])).await;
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
            let _service = service(&sandbox, &settings(&[grace_setting(GRACE)])).await;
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
