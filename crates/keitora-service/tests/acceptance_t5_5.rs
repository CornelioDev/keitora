// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.5, first part: the service tells the uninstaller
//! that a strict session is active. Test depth: critical. The MSI's side is
//! tested in `acceptance_t5_5_msi.rs`.
//!
//! # What these tests expect
//!
//! While a strict session is active, breaks included, the `REG_DWORD`
//! `StrictSessionActive` is 1 in `SOFTWARE\Keitora`, under the same root as
//! the browser policies: `HKEY_LOCAL_MACHINE` for the installed service, the
//! development root of `KEITORA_DEV_POLICY_ROOT` for `--console`. Otherwise
//! it doesn't exist. The library's `keitora_service::uninstall_guard`:
//!
//! ```text
//! pub const GUARD_KEY: &str = r"SOFTWARE\Keitora";      // under the root
//! pub const GUARD_VALUE: &str = "StrictSessionActive";
//! impl UninstallGuard {
//!     pub fn new(root: PolicyRoot) -> Self;
//!     // Sets the value, or removes it; doing it again is no error.
//!     pub fn publish(&self, strict_session_active: bool) -> Result<(), PolicyError>;
//! }
//! ```
//!
//! # Criteria covered
//!
//! - **G1 The value**: one `REG_DWORD`, and nothing else is touched:
//!   `publishing_sets_the_value_and_withdrawing_removes_only_it`,
//!   `putting_the_browser_policies_back_keeps_the_value`.
//! - **G2 Set before a client is told** the strict session started, or sees
//!   a restored one; left in place when the service stops, is killed or
//!   can't read its state:
//!   `the_value_is_set_before_the_start_is_answered_and_survives_the_service`.
//! - **G3 Breaks count, and it goes** once the session ends:
//!   `the_value_stays_through_a_break_and_goes_when_the_session_ends`.
//! - **G4 Only strict sessions**, and nothing stale survives a start without
//!   one: `a_stale_value_goes_and_sessions_that_are_not_strict_never_set_it`.
//! - **G5 A failed write** is logged and retried, and neither refuses nor
//!   ends the session:
//!   `a_value_that_cannot_be_written_is_logged_and_retried_and_the_session_goes_on`.
//!
//! # Not covered here
//!
//! - A removal that fails: it is the same retry as G5's.
//!
//! Nothing here writes `HKEY_LOCAL_MACHINE`: each test has a root of its own
//! under `HKEY_CURRENT_USER`, deleted when it ends. The end-to-end tests need
//! `\\.\pipe\keitora` free.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[cfg(debug_assertions)]
#[path = "../../keitora-nmh/tests/acceptance_nmh/native.rs"]
#[expect(dead_code, reason = "this file starts no fake browser")]
mod native;

#[cfg(debug_assertions)]
#[path = "acceptance_t4_6/browsers.rs"]
#[expect(
    dead_code,
    reason = "this file uses only the console services and the sessions"
)]
mod browsers;

#[path = "acceptance_t5_1/registry.rs"]
#[expect(dead_code, reason = "this file uses part of the registry helpers")]
mod registry;

#[cfg(debug_assertions)]
#[path = "acceptance_fixtures/raw_store.rs"]
mod raw_store;

#[cfg(debug_assertions)]
#[path = "acceptance_fixtures/test_clock.rs"]
mod test_clock;

use keitora_service::uninstall_guard::{GUARD_KEY, GUARD_VALUE, UninstallGuard};

use registry::{RECORD, TestRoot, dword, sz};

/// This file's task, for the names of its registry roots.
const TASK: &str = "t5-5";

// ---------------------------------------------------------------------------
// G1 — the value
// ---------------------------------------------------------------------------

#[test]
fn publishing_sets_the_value_and_withdrawing_removes_only_it() {
    assert_eq!(GUARD_KEY, r"SOFTWARE\Keitora");
    assert_eq!(GUARD_VALUE, "StrictSessionActive");
    let root = TestRoot::new(TASK, "lib_value");
    let guard = UninstallGuard::new(root.policy_root());

    guard.publish(false).expect("there is nothing to remove");
    assert_eq!(root.get(GUARD_KEY, GUARD_VALUE), None);

    // Something else in the value's place doesn't stay.
    root.set_sz(GUARD_KEY, GUARD_VALUE, "no");
    root.set_sz(GUARD_KEY, "Other", "kept");
    for attempt in ["the first time", "again"] {
        guard.publish(true).expect("sets the value");
        assert_eq!(root.get(GUARD_KEY, GUARD_VALUE), dword(1), "{attempt}");
    }
    for attempt in ["the first time", "again"] {
        guard.publish(false).expect("removes the value");
        assert_eq!(root.get(GUARD_KEY, GUARD_VALUE), None, "{attempt}");
    }
    assert_eq!(root.get(GUARD_KEY, "Other"), sz("kept"));

    root.lock(GUARD_KEY);
    guard
        .publish(true)
        .expect_err("a value it can't write is an error");
}

#[test]
fn putting_the_browser_policies_back_keeps_the_value() {
    let root = TestRoot::new(TASK, "lib_policies");
    let guard = UninstallGuard::new(root.policy_root());
    let policies = root.policies();
    policies.apply().expect("sets the policies");
    guard.publish(true).expect("sets the value");

    policies.restore().expect("puts the policies back");

    assert_eq!(
        root.get(GUARD_KEY, GUARD_VALUE),
        dword(1),
        "a strict session whose blocklist has no website any more is still strict"
    );

    policies.apply().expect("sets the policies");
    let recorded = root.values(RECORD);
    guard.publish(false).expect("removes the value");
    assert!(!recorded.is_empty(), "test setup: the record");
    assert_eq!(root.values(RECORD), recorded, "the policies' record stays");
}

// ---------------------------------------------------------------------------
// End to end, through `keitora-service --console`
// ---------------------------------------------------------------------------

#[cfg(debug_assertions)]
mod e2e {
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, Instant, UNIX_EPOCH};

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_core::model::Blocklist;
    use keitora_ipc::{Event, Phase, ProtocolError, Request, Response, SessionState};
    use keitora_service::engine::{EventSink, ServiceEngine};
    use keitora_service::pipe::RequestHandler as _;
    use keitora_service::policies::DEV_POLICY_ROOT_ENV;
    use keitora_service::store::Store;
    use keitora_sys::registry::{Access, Hive, Key, REG_DWORD};

    use super::browsers::{service, settings, start_session, start_session_with};
    use super::harness::{
        Client, ConsoleService, OBSERVE, Sandbox, app_blocklist, block_on, dummy_name,
        one_at_a_time, wait_for_engine,
    };
    use super::raw_store::replace_stored_text;
    use super::test_clock::TestClock;
    use super::*;
    use crate::registry::values_at;

    const SUITE: &str = "acceptance_t5_5";

    /// "Within a couple of seconds", on a loaded machine.
    const PROMPT: Duration = Duration::from_secs(5);

    /// How long a failed write may wait for its next attempt, and some more.
    const RETRY: Duration = Duration::from_secs(40);

    /// A blocklist whose one program never runs.
    fn work() -> Blocklist {
        app_blocklist("work", "Work", &[&dummy_name("t55-never-started")])
    }

    /// A console service, its engine up, that publishes under `root`.
    async fn guarded(sandbox: &Sandbox, root: &TestRoot) -> ConsoleService {
        service(sandbox, &environment(root)).await
    }

    fn environment(root: &TestRoot) -> Vec<(&'static str, String)> {
        settings(&[(DEV_POLICY_ROOT_ENV, root.subkey.clone())])
    }

    /// Whether the value is there now, read without starting a program,
    /// which would give a late service time to set it.
    fn is_set(root: &TestRoot) -> bool {
        let key = format!(r"{}\{GUARD_KEY}", root.subkey);
        let value = Key::open(Hive::CurrentUser, &key, Access::Read)
            .expect("opens the guard's key")
            .and_then(|key| key.query(GUARD_VALUE).expect("reads the value"));
        value.is_some_and(|value| {
            assert_eq!(value.kind, REG_DWORD, "{value:?}");
            assert_eq!(value.data, 1_u32.to_le_bytes(), "{value:?}");
            true
        })
    }

    async fn wait_until_set(root: &TestRoot, set: bool, limit: Duration, what: &str) {
        let start = Instant::now();
        while is_set(root) != set {
            assert!(start.elapsed() < limit, "{what}, {limit:?} later");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn assert_stays(root: &TestRoot, set: bool, what: &str) {
        let start = Instant::now();
        while start.elapsed() < OBSERVE {
            assert_eq!(is_set(root), set, "{what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn state(client: &mut Client) -> SessionState {
        match client.call(Request::GetState).await {
            Response::State { state } => state,
            other => panic!("get_state answered {other:?}"),
        }
    }

    #[test]
    fn the_value_is_set_before_the_start_is_answered_and_survives_the_service() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_start");
        let sandbox = Sandbox::new(SUITE, "start");
        let machine = || values_at(&format!(r"HKEY_LOCAL_MACHINE\{GUARD_KEY}"));
        let machine_before = machine();
        block_on(async {
            let running = guarded(&sandbox, &root).await;
            let mut client = Client::connect().await;
            assert_eq!(
                client
                    .call(Request::StartSession {
                        blocklist_id: "missing".to_owned(),
                        preset: PomodoroPreset::default(),
                        lock: LockKind::UntilTimerEnds,
                    })
                    .await,
                Response::Error {
                    error: ProtocolError::NotFound
                }
            );
            wait_until_set(&root, false, PROMPT, "a refused start sets nothing").await;

            start_session(&mut client, work(), LockKind::UntilTimerEnds).await;
            assert!(is_set(&root), "set by the time the start is answered");
            drop(client);
            running.stop();
            assert!(is_set(&root), "a stopped service leaves it");

            // Whoever sees the restored session finds the value too.
            UninstallGuard::new(root.policy_root())
                .publish(false)
                .expect("test setup: removes the value");
            let running = ConsoleService::start_with_env(&sandbox, &environment(&root)).await;
            let restored = wait_for_engine(PROMPT).await;
            assert!(is_set(&root), "set before a restored session is served");
            assert_eq!(restored.lock, Some(LockKind::UntilTimerEnds));
            assert_stays(&root, true, "it stays while the session runs").await;
            running.kill();
            assert!(is_set(&root), "a killed service leaves it");

            // A stored session it can't read may still be a strict one.
            assert_eq!(
                replace_stored_text(&sandbox.data(), "\"first_cycle\"", "\"first_cyclX\""),
                1,
                "test setup: damages the stored session"
            );
            let running = ConsoleService::start_with_env(&sandbox, &environment(&root)).await;
            let mut client = Client::connect().await;
            assert_stays(&root, true, "it stays while the service has no engine").await;
            assert_eq!(
                client.call(Request::GetState).await,
                Response::Error {
                    error: ProtocolError::Internal
                },
                "test setup: no engine"
            );
            drop(client);
            running.stop();
            assert!(is_set(&root));
        });
        assert_eq!(
            machine(),
            machine_before,
            "--console never writes HKEY_LOCAL_MACHINE"
        );
    }

    /// Hears nothing.
    struct Silent;

    impl EventSink for Silent {
        fn publish(&self, _event: Event) {}
    }

    /// Leaves in `sandbox` a stored strict session of one minute of focus and
    /// one of break, `elapsed` after its start.
    fn store_a_strict_session(sandbox: &Sandbox, elapsed: Duration) {
        let mut store = Store::open(sandbox.data()).expect("test setup: opens the store");
        store
            .put_blocklist(&work())
            .expect("test setup: stores the blocklist");
        let clock = TestClock::new(
            UNIX_EPOCH
                .checked_add(Duration::from_secs(1_800_000_000))
                .expect("a valid time"),
        );
        let engine = ServiceEngine::new(store, clock.shared(), Arc::new(Silent))
            .expect("test setup: starts an engine");
        assert_eq!(
            engine.handle(Request::StartSession {
                blocklist_id: work().id,
                preset: PomodoroPreset::new(1, 1, 1, 1).expect("a valid preset"),
                lock: LockKind::UntilTimerEnds,
            }),
            Response::Ok,
            "test setup: starts the session"
        );
        clock.advance(elapsed);
        engine.tick();
        engine.checkpoint();
    }

    #[test]
    fn the_value_stays_through_a_break_and_goes_when_the_session_ends() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_end");
        let sandbox = Sandbox::new(SUITE, "end");
        // Fifteen seconds of its break are left.
        store_a_strict_session(&sandbox, Duration::from_secs(105));
        block_on(async {
            let _service = guarded(&sandbox, &root).await;
            let mut client = Client::connect().await;
            assert_eq!(state(&mut client).await.phase, Phase::LongBreak);
            assert!(is_set(&root), "a break is part of the session");
            loop {
                let set = is_set(&root);
                if state(&mut client).await.phase == Phase::Idle {
                    break;
                }
                assert!(set, "it stays until the session ends");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            wait_until_set(&root, false, PROMPT, "it goes when the session ends").await;
            assert_stays(&root, false, "it doesn't come back").await;
        });
    }

    #[test]
    fn a_stale_value_goes_and_sessions_that_are_not_strict_never_set_it() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_not_strict");
        root.set_dword(GUARD_KEY, GUARD_VALUE, 1);
        let sandbox = Sandbox::new(SUITE, "not_strict");
        block_on(async {
            let _service = guarded(&sandbox, &root).await;
            wait_until_set(&root, false, PROMPT, "no session: the stale value goes").await;
            let mut client = Client::connect().await;
            start_session(&mut client, work(), LockKind::None).await;
            assert_stays(&root, false, "an unlocked session").await;
            assert_eq!(
                client.call(Request::StopSession { text: None }).await,
                Response::Ok
            );
            start_session(&mut client, work(), LockKind::RandomText { len: 8 }).await;
            assert_stays(&root, false, "a session that a typed text stops").await;
        });
    }

    #[test]
    fn a_value_that_cannot_be_written_is_logged_and_retried_and_the_session_goes_on() {
        let _turn = one_at_a_time();
        let root = TestRoot::new(TASK, "e2e_write_fails");
        root.lock(GUARD_KEY);
        let sandbox = Sandbox::new(SUITE, "write_fails");
        let mut logged = block_on(async {
            let service = guarded(&sandbox, &root).await;
            let mut client = Client::connect().await;
            // It fails the test unless the start is answered `ok`.
            start_session_with(
                &mut client,
                work(),
                PomodoroPreset::default(),
                LockKind::UntilTimerEnds,
            )
            .await;
            assert_stays(&root, false, "test setup: it can't be written").await;
            let now = state(&mut client).await;
            assert_eq!(now.phase, Phase::Focus, "the session goes on: {now:?}");
            assert_eq!(now.lock, Some(LockKind::UntilTimerEnds), "{now:?}");

            root.unlock(GUARD_KEY);
            wait_until_set(&root, true, RETRY, "it is tried again").await;
            drop(client);
            service.stop()
        });
        for entry in fs::read_dir(sandbox.logs()).expect("lists the service's logs") {
            let log = entry.expect("a log file").path();
            logged.push_str(&fs::read_to_string(log).expect("reads a log file"));
        }
        assert!(
            logged.lines().any(|line| {
                (line.contains("WARN") || line.contains("ERROR"))
                    && line.to_lowercase().contains("uninstall")
            }),
            "a warning or an error says that the uninstaller can't be told:\n{logged}"
        );
    }

    #[test]
    fn the_tests_read_the_value_as_reg_exe_shows_it() {
        let root = TestRoot::new(TASK, "reader");
        assert!(!is_set(&root));
        root.set_dword(GUARD_KEY, GUARD_VALUE, 1);
        assert!(is_set(&root));
        assert_eq!(root.get(GUARD_KEY, GUARD_VALUE), dword(1));
    }
}
