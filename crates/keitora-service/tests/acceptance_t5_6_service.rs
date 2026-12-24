// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.6, end to end: the real `keitora-service
//! --console`, over the real pipe, ends Task Manager and the service
//! management tools during a strict session when the setting was on at its
//! start, and only then. Test depth: critical. The decisions, the setting,
//! the snapshot and the engine's side, breaks included, are in
//! `acceptance_t5_6.rs`; these tests drive the service through T-2.9's
//! harness (`acceptance_t2_9/harness.rs`).
//!
//! # No real tool is ever ended
//!
//! The service matches the tools by file name in any folder, so a test
//! that turned the setting on with the real names could end the Task
//! Manager, a console or an `sc.exe` of whoever runs the tests, or of a
//! test running in another checkout. So, as for the browsers (T-4.6,
//! T-4.7), every console service here is started with a development
//! setting that makes it take the tools to be `<prefix>Taskmgr.exe`,
//! `<prefix>mmc.exe` and so on, and the tools are dummy programs (hard links
//! to this test binary) with those names. A dummy named exactly
//! `Taskmgr.exe`, in the sandbox, checks that under the prefix the real
//! names are left alone.
//!
//! # What these tests expect
//!
//! - What `acceptance_t5_6.rs` expects (the setting in `get_settings` and
//!   `update_settings`, captured by a strict session at its start, saved in
//!   its snapshot).
//! - `KEITORA_DEV_SYSTEM_TOOL_EXE_PREFIX=<prefix>`, a development setting
//!   read only by builds with debug assertions under `--console`, like
//!   `KEITORA_DEV_BROWSER_EXE_PREFIX` and with the same rules for a valid
//!   prefix: the service then takes the tools to be the programs named
//!   `<prefix>` + each name of `keitora_service::monitor::SYSTEM_TOOLS`,
//!   matched without regard to case, instead of the names alone. Release
//!   builds and the installed service ignore it.
//! - The process monitor ends a tool like a blocked app: in under a second
//!   (T-2.6), only processes of the session's starter, whether or not the
//!   session's blocklist has app targets.
//!
//! # Criteria covered
//!
//! - **E1** a strict session started with the setting on ends each of the
//!   eight tools in under a second, one already running at the start and
//!   ones launched during it, whatever the letter case of the file name,
//!   with a blocklist that has only a website; nothing is ended before the
//!   start; a name that only starts like a tool's, and under the prefix the
//!   real `Taskmgr.exe`, keep running; the blocklist is unchanged:
//!   `a_strict_session_with_the_setting_on_ends_each_system_tool_in_under_a_second`.
//! - **E2** with the setting on, an unlocked or a `RandomText` session
//!   leaves the tools running (while it ends its blocklist's app); with the
//!   setting off, a strict session leaves them running:
//!   `the_tools_keep_running_in_sessions_that_are_not_strict_or_with_the_setting_off`.
//! - **E3** the value captured at the start holds for the whole session: a
//!   change of the setting during it is accepted and changes nothing, and
//!   after the service is killed and started again the restored session
//!   still ends the tools; one captured off still doesn't:
//!   `the_value_captured_at_the_start_holds_across_a_change_and_a_restart`.

#![cfg(test)]
// `--console` exists only in builds with debug assertions (T-2.1).
#![cfg(debug_assertions)]

#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

use std::path::PathBuf;
use std::time::Instant;

use keitora_core::engine::{LockKind, PomodoroPreset};
use keitora_core::model::{Blocklist, SitePattern, Target};
use keitora_ipc::{Request, Response, Settings, ValidatedBlocklist};

use self::harness::{
    BROWSER_PREFIX_ENV, Client, ConsoleService, Dummy, LIMIT, Sandbox, WAIT, app_blocklist,
    block_on, browser_prefix, dummy_name, file_name, one_at_a_time, wait_for_engine,
};

/// The name of this suite's folder under Cargo's temporary folder.
const SUITE: &str = "acceptance_t5_6_service";

/// The development setting that renames the tools (see the file's docs).
const TOOL_PREFIX_ENV: &str = "KEITORA_DEV_SYSTEM_TOOL_EXE_PREFIX";

/// The id of the blocklist the sessions use.
const WORK: &str = "work";

/// The eight tools, in letter cases other than the usual ones, as the
/// dummies are named after the prefix.
const TOOLS: [&str; 8] = [
    "Taskmgr.exe",
    "MMC.EXE",
    "sc.exe",
    "Net.exe",
    "NET1.exe",
    "taskKill.exe",
    "MSConfig.exe",
    "ResMon.EXE",
];

/// The prefix the tools get: the harness's own (`zq-e2e-<process id>-`),
/// which no real program has.
fn tool_prefix() -> String {
    browser_prefix()
}

/// Starts the console service on `sandbox` with the browsers and the tools
/// both renamed, so that nothing real is ever ended.
async fn start_service(sandbox: &Sandbox) -> ConsoleService {
    ConsoleService::start_with_env(
        sandbox,
        &[
            (BROWSER_PREFIX_ENV, browser_prefix()),
            (TOOL_PREFIX_ENV, tool_prefix()),
        ],
    )
    .await
}

/// The dummy tool named `<prefix>name` in `sandbox`.
fn tool(sandbox: &Sandbox, name: &str) -> PathBuf {
    sandbox.dummy(&format!("{}{name}", tool_prefix()))
}

/// 25 minutes of focus: nothing in these tests reaches a break.
fn preset() -> PomodoroPreset {
    PomodoroPreset::new(25, 5, 15, 4).expect("a valid preset")
}

fn start(lock: LockKind) -> Request {
    Request::StartSession {
        blocklist_id: WORK.to_owned(),
        preset: preset(),
        lock,
    }
}

/// The blocklist `WORK` with a website only.
fn site_list() -> Blocklist {
    let blocklist = Blocklist {
        id: WORK.to_owned(),
        name: "Work".to_owned(),
        color: "#336699".to_owned(),
        targets: vec![Target::Site {
            pattern: SitePattern::new("example.com"),
        }],
        exceptions: Vec::new(),
        block_during_breaks: false,
    };
    blocklist.validate().expect("test setup: a valid blocklist");
    blocklist
}

fn validated(blocklist: Blocklist) -> ValidatedBlocklist {
    ValidatedBlocklist::new(blocklist).expect("test setup: a valid blocklist")
}

async fn upsert(client: &mut Client, blocklist: &Blocklist) {
    assert_eq!(
        client
            .call(Request::UpsertBlocklist {
                blocklist: validated(blocklist.clone()),
            })
            .await,
        Response::Ok,
        "test setup: stores the blocklist"
    );
}

async fn set_block_system_tools(client: &mut Client, on: bool) {
    assert_eq!(
        client
            .call(Request::UpdateSettings {
                settings: Settings {
                    default_preset: preset(),
                    block_system_tools: on,
                },
            })
            .await,
        Response::Ok,
        "update_settings with block_system_tools = {on} is accepted"
    );
}

async fn block_system_tools_setting(client: &mut Client) -> bool {
    match client.call(Request::GetSettings).await {
        Response::Settings { settings } => settings.block_system_tools,
        other => panic!("GetSettings answered {other:?}"),
    }
}

async fn ok(client: &mut Client, request: Request, what: &str) {
    assert_eq!(client.call(request).await, Response::Ok, "{what}");
}

// ---------------------------------------------------------------------------
// E1
// ---------------------------------------------------------------------------

#[test]
fn a_strict_session_with_the_setting_on_ends_each_system_tool_in_under_a_second() {
    let _one = one_at_a_time();
    let s = Sandbox::new(SUITE, "strict_on_ends_each_tool");
    let tools: Vec<PathBuf> = TOOLS.iter().map(|name| tool(&s, name)).collect();
    let real_name = s.dummy("Taskmgr.exe");
    let near_miss = tool(&s, "Taskmgr2.exe");

    block_on(async {
        let service = start_service(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &site_list()).await;
        assert!(
            !block_system_tools_setting(&mut client).await,
            "off on a fresh service"
        );
        set_block_system_tools(&mut client, true).await;
        assert!(block_system_tools_setting(&mut client).await, "now on");

        let mut before = Dummy::launch(tools.first().expect("a tool"));
        before.assert_left_running("a tool with the setting on but no session: nothing is ended");

        ok(
            &mut client,
            start(LockKind::UntilTimerEnds),
            "a strict session starts",
        )
        .await;
        let started = Instant::now();
        before.assert_closed_within(
            started,
            LIMIT,
            "a tool already running when the strict session started",
        );

        for path in &tools {
            Dummy::launch(path).assert_closed_in_time(&format!(
                "{} launched during the strict session",
                file_name(path)
            ));
        }

        let mut real = Dummy::launch(&real_name);
        let mut near = Dummy::launch(&near_miss);
        real.assert_left_running(
            "a program named Taskmgr.exe, while the console takes the tools to be prefixed",
        );
        near.assert_left_running("a name that only starts like a tool's");

        match client
            .call(Request::GetBlocklist {
                id: WORK.to_owned(),
            })
            .await
        {
            Response::Blocklist { blocklist } => assert_eq!(
                blocklist,
                validated(site_list()),
                "the session's blocklist gained no target"
            ),
            other => panic!("GetBlocklist answered {other:?}"),
        }

        drop(client);
        service.stop();
    });
}

// ---------------------------------------------------------------------------
// E2
// ---------------------------------------------------------------------------

#[test]
fn the_tools_keep_running_in_sessions_that_are_not_strict_or_with_the_setting_off() {
    let _one = one_at_a_time();
    let s = Sandbox::new(SUITE, "tools_keep_running");
    let task_manager = tool(&s, "Taskmgr.exe");
    let services_console = tool(&s, "mmc.exe");
    let app = s.dummy(&dummy_name("t56-app"));
    let work = app_blocklist(WORK, "Work", &[&file_name(&app)]);

    block_on(async {
        // The setting on, sessions that aren't strict.
        let service = start_service(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &work).await;
        set_block_system_tools(&mut client, true).await;

        for (what, lock) in [
            ("an unlocked session", LockKind::None),
            ("a RandomText session", LockKind::RandomText { len: 12 }),
        ] {
            let unlocked = matches!(lock, LockKind::None);
            let mut tool = Dummy::launch(&task_manager);
            ok(&mut client, start(lock), &format!("{what} starts")).await;
            Dummy::launch(&app)
                .assert_closed_in_time(&format!("test setup: {what} ends its blocklist's app"));
            tool.assert_left_running(&format!("Task Manager during {what}"));
            Dummy::launch(&services_console)
                .assert_left_running(&format!("mmc.exe launched during {what}"));
            if unlocked {
                ok(
                    &mut client,
                    Request::StopSession { text: None },
                    "the unlocked session stops",
                )
                .await;
            }
        }
        drop(client);
        service.kill();

        // The setting off, a strict session.
        let s = Sandbox::new(SUITE, "tools_keep_running_strict_off");
        let task_manager = tool(&s, "Taskmgr.exe");
        let service = start_service(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &site_list()).await;
        set_block_system_tools(&mut client, false).await;
        let mut running = Dummy::launch(&task_manager);
        ok(
            &mut client,
            start(LockKind::UntilTimerEnds),
            "a strict session starts",
        )
        .await;
        running.assert_left_running("Task Manager in a strict session with the setting off");
        Dummy::launch(&task_manager)
            .assert_left_running("Task Manager launched in a strict session with the setting off");
        drop(client);
        service.stop();
    });
}

// ---------------------------------------------------------------------------
// E3
// ---------------------------------------------------------------------------

#[test]
fn the_value_captured_at_the_start_holds_across_a_change_and_a_restart() {
    let _one = one_at_a_time();

    block_on(async {
        // Captured on, then turned off, then the service killed.
        let s = Sandbox::new(SUITE, "captured_on_holds");
        let task_manager = tool(&s, "Taskmgr.exe");
        let service = start_service(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &site_list()).await;
        set_block_system_tools(&mut client, true).await;
        ok(
            &mut client,
            start(LockKind::UntilTimerEnds),
            "a strict session starts",
        )
        .await;
        set_block_system_tools(&mut client, false).await;
        assert!(
            !block_system_tools_setting(&mut client).await,
            "the change is stored, for later sessions"
        );
        Dummy::launch(&task_manager)
            .assert_closed_in_time("Task Manager after the setting was turned off mid-session");
        drop(client);
        service.kill();

        let service = start_service(&s).await;
        let state = wait_for_engine(WAIT).await;
        assert_eq!(
            state.lock,
            Some(LockKind::UntilTimerEnds),
            "test setup: the strict session is restored"
        );
        Dummy::launch(&task_manager)
            .assert_closed_in_time("Task Manager after the service was killed and restarted");
        service.stop();

        // Captured off, then turned on, then the service restarted.
        let s = Sandbox::new(SUITE, "captured_off_holds");
        let task_manager = tool(&s, "Taskmgr.exe");
        let service = start_service(&s).await;
        let mut client = Client::connect().await;
        upsert(&mut client, &site_list()).await;
        ok(
            &mut client,
            start(LockKind::UntilTimerEnds),
            "a strict session starts with the setting off",
        )
        .await;
        set_block_system_tools(&mut client, true).await;
        Dummy::launch(&task_manager)
            .assert_left_running("Task Manager after the setting was turned on mid-session");
        drop(client);
        service.stop();

        let service = start_service(&s).await;
        let state = wait_for_engine(WAIT).await;
        assert_eq!(
            state.lock,
            Some(LockKind::UntilTimerEnds),
            "test setup: the strict session is restored"
        );
        let mut client = Client::connect().await;
        assert!(
            block_system_tools_setting(&mut client).await,
            "the setting itself is on"
        );
        Dummy::launch(&task_manager)
            .assert_left_running("Task Manager after a restart, the session captured off");
        drop(client);
        service.stop();
    });
}
