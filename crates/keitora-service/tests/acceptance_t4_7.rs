// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-4.7, service part: "Unsupported browsers are
//! blocked as apps during focus", and Brave, which reads Chrome's native
//! messaging hosts and so runs the extension, as a third supported browser
//! (D7). Test depth: critical.
//!
//! The protocol's side (`Browser::Brave`, on the wire `"brave"`) is tested
//! in `crates/keitora-ipc/tests/acceptance_t4_7.rs`, the desktop app's
//! Brave row in `apps/desktop/tests/acceptance/t4-7-brave-status.spec.ts`.
//!
//! The end-to-end tests run as T-4.6's do (`acceptance_t4_6.rs`), with
//! T-2.9's harness and T-4.6's fake browsers
//! (`acceptance_t4_6/browsers.rs`): the real `keitora-service --console`
//! over the real pipe, the real `keitora-nmh.exe`, and programs that are
//! hard links to this test binary under a browser's file name. Every
//! console service here takes the browsers to be the programs whose names
//! start with the harness's prefix (`KEITORA_DEV_BROWSER_EXE_PREFIX`), so
//! no test ends a real browser; the one test without the prefix starts no
//! session.
//!
//! # What these tests expect
//!
//! - `keitora_service::extension::UNSUPPORTED_BROWSERS:
//!   &[(&str, &str)]`, a public constant: each unsupported browser's
//!   executable file name, in lowercase, and the name a block event gives
//!   it.
//! - `keitora_ipc::Browser::Brave`, with `Browser::ALL` listing Chrome,
//!   Edge, then Brave; `keitora_service::extension::display_name` gives
//!   Brave the name `Brave`.
//! - `KEITORA_DEV_BROWSER_EXE_PREFIX=<prefix>` (debug `--console` only, as
//!   in T-4.6) applies to every browser's name: `<prefix>brave.exe` and
//!   `<prefix>firefox.exe`, `<prefix>vivaldi.exe`… instead of `brave.exe`,
//!   `firefox.exe`, `vivaldi.exe`.
//!
//! # Criteria covered
//!
//! - **U1 (D1) The list.** A fixed list of unsupported browsers, matched by
//!   the kernel image file name, in any folder, without regard to case,
//!   each with a display name; Brave, Chrome, Edge and WebView2 aren't on
//!   it.
//!   - `the_unsupported_browsers_are_the_thirteen_listed_with_their_names`
//!   - `an_unsupported_browser_is_ended_at_once_during_a_website_session`
//!     (two in different folders, one in another case)
//! - **U2 (D2) When.** Exactly while what the session blocks now includes a
//!   website target, strict or not; a browser already running when such a
//!   session starts is ended too. Without a session, with only app
//!   targets, or in a break that doesn't block, they are left alone, and
//!   blocking applies again with the next focus.
//!   - `an_unsupported_browser_is_ended_at_once_during_a_website_session`
//!   - `an_unsupported_browser_already_running_is_ended_when_a_strict_session_with_a_site_starts`
//!   - `unsupported_browsers_are_left_alone_without_a_session_or_with_only_apps_blocked`
//!   - `a_break_that_does_not_block_leaves_unsupported_browsers_alone`
//! - **U3 (D3) No grace.** An unsupported browser is ended as soon as the
//!   monitor sees it, like a blocked app (in under a second, T-2.6), not
//!   after the browsers' grace; a host it started may not report
//!   (`not_permitted`), changes no status, and doesn't save it.
//!   - `an_unsupported_browser_is_ended_at_once_during_a_website_session`
//!   - `a_host_started_by_an_unsupported_browser_is_not_permitted_and_does_not_save_it`
//! - **U4 (D4) What is recorded.** Each ending is one block event of kind
//!   `app` named with the display name, one per process (#262), never a
//!   path or an executable.
//!   - `an_unsupported_browser_is_ended_at_once_during_a_website_session`
//! - **U5 (D5, D6) What is left alone.** Chrome and Brave without an
//!   extension keep the grace; `msedgewebview2.exe`, which runs the desktop
//!   app, a name that only starts like an unsupported browser's, and, under
//!   the prefix, the unprefixed `firefox.exe` are never ended.
//!   - `an_unsupported_browser_is_ended_at_once_during_a_website_session`
//! - **B1 (D7) Brave is a supported browser.** Identified from the process
//!   tree as `brave.exe` (any folder, as Chrome and Edge), listed third with
//!   its status, active, no site access or inactive, and its changes
//!   published; ended after the grace without an active extension during a
//!   website session, as a block event named `Brave`; left alone while its
//!   extension is active.
//!   - `brave_is_the_third_supported_browser_and_is_named_brave`
//!   - `a_host_started_by_brave_reports_for_brave_and_subscribers_hear_of_it`
//!   - `brave_without_its_extension_is_ended_after_the_grace_as_brave`
//!   - `brave_with_its_extension_active_is_left_alone_during_a_website_session`
//!   - `the_real_brave_file_name_is_recognized_and_firefox_s_is_not`
//!
//! # Not covered here
//!
//! - Only the session starter's processes, and the owner, protected and
//!   PPL rules (D4): unchanged from T-2.6 and T-4.6, and every process here
//!   runs as one user. For review.
//! - A renamed copy of a browser isn't identified (#259): accepted, not a
//!   requirement.
//! - The real file names of the unsupported browsers end to end: that needs
//!   a website session without the prefix, which would end the real
//!   browsers of whoever runs the tests. The list is checked by its public
//!   constant, and the prefix by the tests that end `<prefix>firefox.exe`.
//!
//! It needs `\\.\pipe\keitora` free and `keitora-nmh.exe` built next to the
//! service (`cargo test --workspace` builds both), like `acceptance_t4_6.rs`.
//! The break test waits for a one-minute focus to end.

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
#[expect(dead_code, reason = "this file doesn't use the reports' expiry")]
mod browsers;

use std::collections::BTreeSet;

use keitora_ipc::Browser;
use keitora_service::extension::{UNSUPPORTED_BROWSERS, display_name};

#[test]
fn the_unsupported_browsers_are_the_thirteen_listed_with_their_names() {
    let expected: BTreeSet<(&str, &str)> = [
        ("firefox.exe", "Mozilla Firefox"),
        ("opera.exe", "Opera"),
        ("vivaldi.exe", "Vivaldi"),
        ("waterfox.exe", "Waterfox"),
        ("librewolf.exe", "LibreWolf"),
        ("floorp.exe", "Floorp"),
        ("zen.exe", "Zen Browser"),
        ("palemoon.exe", "Pale Moon"),
        ("mullvadbrowser.exe", "Mullvad Browser"),
        ("thorium.exe", "Thorium"),
        ("arc.exe", "Arc"),
        ("seamonkey.exe", "SeaMonkey"),
        ("iexplore.exe", "Internet Explorer"),
    ]
    .into_iter()
    .collect();

    let listed: BTreeSet<(&str, &str)> = UNSUPPORTED_BROWSERS.iter().copied().collect();
    assert_eq!(
        listed, expected,
        "the built-in list of unsupported browsers"
    );
    assert_eq!(
        UNSUPPORTED_BROWSERS.len(),
        expected.len(),
        "each unsupported browser is listed once"
    );
    for (exe, _) in UNSUPPORTED_BROWSERS {
        for supported in [
            "chrome.exe",
            "msedge.exe",
            "brave.exe",
            "msedgewebview2.exe",
        ] {
            assert!(
                !exe.eq_ignore_ascii_case(supported),
                "{supported} is not an unsupported browser"
            );
        }
    }
}

#[test]
fn brave_is_the_third_supported_browser_and_is_named_brave() {
    assert_eq!(
        Browser::ALL,
        [Browser::Chrome, Browser::Edge, Browser::Brave],
        "the supported browsers, in the order the service lists them"
    );
    assert_eq!(display_name(Browser::Brave), "Brave");
    assert_eq!(display_name(Browser::Chrome), "Google Chrome");
    assert_eq!(display_name(Browser::Edge), "Microsoft Edge");
}

#[cfg(debug_assertions)]
mod e2e {
    use std::fs;
    use std::time::{Duration, Instant};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_core::model::{Blocklist, SitePattern, Target};
    use keitora_ipc::{BlockEvent, Phase, Request, Response, TargetKind};

    use super::browsers::{
        FakeBrowser, assert_no_status_event, block_events, browser_exe, grace_setting, later,
        not_permitted, service, settings, site_blocklist, start_session, start_session_with,
        statuses, subscriber, wait_for, wait_for_block_event, wait_for_event,
    };
    use super::harness::{
        Client, ConsoleService, Dummy, LIMIT, OBSERVE, Sandbox, WAIT, app_blocklist, block_on,
        browser_prefix, dummy_name, one_at_a_time,
    };

    use keitora_ipc::ExtensionState::{Active, Inactive, NoSiteAccess};

    /// The name of this suite's folder under Cargo's temporary folder.
    const SUITE: &str = "acceptance_t4_7";

    /// A grace far longer than any ending here should take: an
    /// unsupported browser that is ended only after a grace fails the
    /// tests, and Chrome and Brave keep running through them.
    const LONG_GRACE: Duration = Duration::from_secs(60);

    /// The grace of the tests in which Brave is ended after it.
    const GRACE: Duration = Duration::from_secs(3);

    /// How much later than due an ending after the grace may come: a scan
    /// every 500 ms, and a loaded machine.
    const SLACK: Duration = Duration::from_secs(4);

    /// How long a status may take to follow a report or a closed
    /// connection.
    const PROMPT: Duration = Duration::from_secs(3);

    /// The display names these tests expect, as the list gives them.
    const FIREFOX: &str = "Mozilla Firefox";
    const VIVALDI: &str = "Vivaldi";
    const INTERNET_EXPLORER: &str = "Internet Explorer";
    const BRAVE: &str = "Brave";

    // -----------------------------------------------------------------------
    // Helpers
    // -----------------------------------------------------------------------

    /// A blocklist `mixed` that blocks an app no test starts and one
    /// website.
    fn mixed_blocklist() -> Blocklist {
        let never = dummy_name("t47-never-started");
        let mut blocklist = app_blocklist("mixed", "Mixed", &[&never]);
        blocklist.targets.push(Target::Site {
            pattern: SitePattern::new("news.example.com"),
        });
        blocklist.validate().expect("test setup: a valid blocklist");
        blocklist
    }

    fn preset(focus: u32, short_break: u32, long_break: u32, cycles: u32) -> PomodoroPreset {
        PomodoroPreset::new(focus, short_break, long_break, cycles)
            .expect("test setup: a valid preset")
    }

    /// A console service with the test prefix and a grace of `grace`, its
    /// engine up.
    async fn service_with_grace(sandbox: &Sandbox, grace: Duration) -> ConsoleService {
        service(sandbox, &settings(&[grace_setting(grace)])).await
    }

    /// How many block events are named `target`, all of kind `app`.
    fn count_named(events: &[BlockEvent], target: &str) -> usize {
        events
            .iter()
            .filter(|event| {
                if event.target == target {
                    assert_eq!(event.kind, TargetKind::App, "{event:?}");
                    true
                } else {
                    false
                }
            })
            .count()
    }

    /// Waits for exactly `expected` block events, as (name, count), and no
    /// other, still so after [`OBSERVE`].
    async fn assert_block_events_exactly(client: &mut Client, expected: &[(&str, usize)]) {
        let start = Instant::now();
        loop {
            let events = block_events(client).await;
            if expected
                .iter()
                .all(|&(target, count)| count_named(&events, target) >= count)
            {
                break;
            }
            assert!(
                start.elapsed() < WAIT,
                "block events {expected:?} expected; recorded: {events:?}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(OBSERVE).await;
        let events = block_events(client).await;
        for event in &events {
            assert!(
                expected.iter().any(|&(target, _)| event.target == target),
                "nothing else is blocked: {event:?}"
            );
            assert!(
                !event.target.contains('\\') && !event.target.contains(".exe"),
                "a block event never names a path or an executable: {event:?}"
            );
        }
        for &(target, count) in expected {
            assert_eq!(
                count_named(&events, target),
                count,
                "one block event of {target:?} per process ended; recorded: {events:?}"
            );
        }
    }

    /// Waits until the session is in `phase`, for at most `limit`.
    async fn wait_for_phase(client: &mut Client, phase: Phase, limit: Duration) {
        let start = Instant::now();
        loop {
            match client.call(Request::GetState).await {
                Response::State { state } if state.phase == phase => return,
                Response::State { state } => assert!(
                    start.elapsed() < limit,
                    "the session is still in {:?}, not {phase:?}, {limit:?} later",
                    state.phase
                ),
                other => panic!("get_state answered {other:?}"),
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    // -----------------------------------------------------------------------
    // U1–U5: unsupported browsers
    // -----------------------------------------------------------------------

    #[test]
    fn an_unsupported_browser_is_ended_at_once_during_a_website_session() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "ended_at_once");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::None).await;

            // Programs that must keep running: Chrome and Brave without an
            // extension (they get the grace), WebView2, a name that only
            // starts like Firefox's, and the real name, which under the
            // prefix is not a browser.
            let mut chrome = Dummy::launch(&browser_exe(&sandbox, "chrome.exe"));
            let mut brave = Dummy::launch(&browser_exe(&sandbox, "brave.exe"));
            let mut webview = Dummy::launch(&browser_exe(&sandbox, "msedgewebview2.exe"));
            let mut lookalike = Dummy::launch(&browser_exe(&sandbox, "firefox.exe.exe"));
            let mut unprefixed = Dummy::launch(&sandbox.dummy("firefox.exe"));

            // Firefox, in two folders, and Vivaldi, its name in other case.
            let firefox = browser_exe(&sandbox, "firefox.exe");
            Dummy::launch(&firefox).assert_closed_in_time(
                "an unsupported browser during a website session, with no grace",
            );
            let folder = firefox.parent().expect("a folder").join("Mozilla Firefox");
            fs::create_dir_all(&folder).expect("creates a second folder");
            let nested =
                sandbox.dummy(&format!("Mozilla Firefox\\{}firefox.exe", browser_prefix()));
            Dummy::launch(&nested).assert_closed_in_time("Firefox in another folder");
            Dummy::launch(&browser_exe(&sandbox, "Vivaldi.EXE"))
                .assert_closed_in_time("an unsupported browser whose name is in other case");

            chrome.assert_left_running("Chrome without its extension gets the grace");
            brave.assert_left_running("Brave is supported: it gets the grace");
            webview.assert_left_running("WebView2 runs the desktop app");
            lookalike.assert_left_running("a name that only starts like Firefox's");
            unprefixed.assert_left_running("under the prefix, firefox.exe is not a browser");

            assert_block_events_exactly(&mut client, &[(FIREFOX, 2), (VIVALDI, 1)]).await;
        });
    }

    #[test]
    fn an_unsupported_browser_already_running_is_ended_when_a_strict_session_with_a_site_starts() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "already_running");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            let mut firefox = Dummy::launch(&browser_exe(&sandbox, "firefox.exe"));
            firefox.assert_left_running("no session");

            start_session(&mut client, mixed_blocklist(), LockKind::UntilTimerEnds).await;
            let started = Instant::now();

            firefox.assert_closed_within(
                started,
                LIMIT,
                "an unsupported browser already running when a strict session that blocks \
                 a website and an app starts",
            );
            wait_for_block_event(&mut client, FIREFOX).await;
        });
    }

    #[test]
    fn unsupported_browsers_are_left_alone_without_a_session_or_with_only_apps_blocked() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "left_alone");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            let firefox_exe = browser_exe(&sandbox, "firefox.exe");
            let mut firefox = Dummy::launch(&firefox_exe);
            let mut explorer = Dummy::launch(&browser_exe(&sandbox, "iexplore.exe"));
            firefox.assert_left_running("no session");
            explorer.assert_left_running("no session");

            let never = dummy_name("t47-never-started");
            start_session(
                &mut client,
                app_blocklist("apps", "Apps", &[&never]),
                LockKind::UntilTimerEnds,
            )
            .await;
            firefox.assert_left_running("a strict session that blocks only apps");
            explorer.assert_left_running("a strict session that blocks only apps");
            Dummy::launch(&firefox_exe)
                .assert_left_running("Firefox started during a session that blocks only apps");
            assert!(
                block_events(&mut client).await.is_empty(),
                "nothing was blocked"
            );
        });
    }

    #[test]
    fn a_break_that_does_not_block_leaves_unsupported_browsers_alone() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "break");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            // One minute of focus, then a break; the blocklist doesn't
            // block during breaks.
            start_session_with(
                &mut client,
                site_blocklist(),
                preset(1, 1, 15, 4),
                LockKind::None,
            )
            .await;
            Dummy::launch(&browser_exe(&sandbox, "iexplore.exe"))
                .assert_closed_in_time("an unsupported browser during the focus");

            wait_for_phase(&mut client, Phase::ShortBreak, Duration::from_secs(90)).await;
            let mut firefox = Dummy::launch(&browser_exe(&sandbox, "firefox.exe"));
            firefox.assert_left_running("an unsupported browser during a break that doesn't block");

            assert_eq!(client.call(Request::SkipBreak).await, Response::Ok);
            let resumed = Instant::now();
            firefox.assert_closed_within(
                resumed,
                LIMIT,
                "an unsupported browser left from the break, when the next focus starts",
            );
            assert_block_events_exactly(&mut client, &[(INTERNET_EXPLORER, 1), (FIREFOX, 1)]).await;
        });
    }

    #[test]
    fn a_host_started_by_an_unsupported_browser_is_not_permitted_and_does_not_save_it() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "unsupported_host");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            let mut events = subscriber().await;
            let mut firefox = FakeBrowser::launch(&browser_exe(&sandbox, "firefox.exe"), &[]);

            assert_eq!(
                firefox.report(true),
                not_permitted(),
                "an unsupported browser can't have an active extension"
            );
            assert_eq!(
                statuses(&mut client).await,
                [Inactive, Inactive, Inactive],
                "a refused report changes no status"
            );
            assert_no_status_event(&mut events, Duration::from_secs(1), "a refused report").await;

            start_session(&mut client, site_blocklist(), LockKind::None).await;
            let started = Instant::now();
            firefox.assert_ended_within(
                started,
                LIMIT,
                "an unsupported browser whose host is still connected",
            );
            wait_for_block_event(&mut client, FIREFOX).await;
        });
    }

    // -----------------------------------------------------------------------
    // B1: Brave, a supported browser
    // -----------------------------------------------------------------------

    #[test]
    fn a_host_started_by_brave_reports_for_brave_and_subscribers_hear_of_it() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "brave_reports");
        block_on(async {
            let _service = service_with_grace(&sandbox, LONG_GRACE).await;
            let mut client = Client::connect().await;
            let mut events = subscriber().await;
            let mut brave = FakeBrowser::launch(&browser_exe(&sandbox, "brave.exe"), &[]);

            brave.report_ok(true);
            wait_for(
                &mut client,
                [Inactive, Inactive, Active],
                PROMPT,
                "Brave reported",
            )
            .await;
            wait_for_event(
                &mut events,
                [Inactive, Inactive, Active],
                "Brave became active",
            )
            .await;

            brave.report_ok(false);
            wait_for(
                &mut client,
                [Inactive, Inactive, NoSiteAccess],
                PROMPT,
                "Brave's site access withheld",
            )
            .await;

            brave.disconnect();
            wait_for(
                &mut client,
                [Inactive, Inactive, Inactive],
                PROMPT,
                "Brave's host disconnected",
            )
            .await;
        });
    }

    #[test]
    fn brave_without_its_extension_is_ended_after_the_grace_as_brave() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "brave_ended");
        block_on(async {
            let _service = service_with_grace(&sandbox, GRACE).await;
            let mut client = Client::connect().await;
            start_session(&mut client, site_blocklist(), LockKind::UntilTimerEnds).await;

            let mut brave = FakeBrowser::launch(&browser_exe(&sandbox, "brave.exe"), &[]);
            let launched = brave.launched;
            brave.assert_running_until(
                later(launched, GRACE - Duration::from_millis(500)),
                "Brave just started gets the whole grace to connect",
            );
            brave.assert_ended_within(launched, GRACE + SLACK, "Brave without its extension");
            wait_for_block_event(&mut client, BRAVE).await;
        });
    }

    #[test]
    fn brave_with_its_extension_active_is_left_alone_during_a_website_session() {
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "brave_active");
        block_on(async {
            let _service = service_with_grace(&sandbox, GRACE).await;
            let mut client = Client::connect().await;
            let mut brave = FakeBrowser::launch(&browser_exe(&sandbox, "brave.exe"), &[]);
            brave.report_ok(true);
            start_session(&mut client, site_blocklist(), LockKind::None).await;

            brave.assert_running_until(
                later(Instant::now(), GRACE + Duration::from_secs(3)),
                "Brave whose extension is active",
            );
            assert!(
                block_events(&mut client).await.is_empty(),
                "nothing was blocked"
            );
        });
    }

    #[test]
    fn the_real_brave_file_name_is_recognized_and_firefox_s_is_not() {
        // No prefix: the browsers have their real names. No session is
        // started, so nothing is ended.
        let _turn = one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "real_names");
        block_on(async {
            let _service = service(&sandbox, &[]).await;
            let mut client = Client::connect().await;

            let mut brave = FakeBrowser::launch(&sandbox.dummy("brave.exe"), &[]);
            brave.report_ok(true);
            let mut firefox = FakeBrowser::launch(&sandbox.dummy("firefox.exe"), &[]);
            assert_eq!(
                firefox.report(true),
                not_permitted(),
                "firefox.exe is not a supported browser"
            );

            wait_for(
                &mut client,
                [Inactive, Inactive, Active],
                PROMPT,
                "brave.exe reported",
            )
            .await;
        });
    }
}
