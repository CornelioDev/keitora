// SPDX-License-Identifier: MIT OR Apache-2.0

//! Acceptance tests for T-5.2, issue #192: a panic while the service starts
//! its engine or its process monitor doesn't end the process. Test depth:
//! critical.
//!
//! With recovery actions (T-5.2), the Service Control Manager restarts a
//! service that dies. In service mode the runtime runs under
//! `service_main`, which `windows-service` calls from an `extern "system"`
//! function, so a panic that escapes it aborts the process, and recovery
//! would turn a panic that happens at every start into a restart loop. So a
//! panic in `start_engine` or `start_monitor` (`runtime.rs`) is treated as a
//! failed attempt and retried, like the failures those functions already
//! return: the store's backoff for the engine, the next tick for the
//! monitor.
//!
//! The SCM configuration the service asserts is tested in
//! `acceptance_t5_2.rs`.
//!
//! # The API these tests expect
//!
//! No new public item: `keitora_service::runtime::run` (T-2.7, T-5.1),
//! `runtime::StopReason`, `monitor::Owner::current_process`,
//! `extension::ExtensionSettings::default` and
//! `policies::PolicyRoot::current_user`. The tests run the runtime
//! in-process, on a thread of their own, as `service_main` does, with the
//! T-2.9 harness's client on the real pipe `\\.\pipe\keitora`, which must be
//! free. They are compiled only with debug assertions, like the harness.
//!
//! # How a panic is caused
//!
//! The workspace lints ban panicking operations, so no input makes these
//! functions panic. The runtime's thread gets a `tracing` subscriber of the
//! test's (`tracing::subscriber::with_default`, which covers only that
//! thread) that panics the first time it receives a record from a given
//! module, and never again. The panic unwinds through whatever logged it:
//!
//! - **Engine:** the first record from `keitora_service::store` or
//!   `keitora_service::engine`. On a fresh data folder, opening the store
//!   logs that it migrated the schema, inside `start_engine`, before the
//!   engine exists; the engine's ticks don't log. The test waits for that
//!   panic before it asks the engine anything.
//! - **Monitor:** the first record from `keitora_service::monitor`
//!   (and its submodules): starting the monitor logs that it started, on
//!   the calling thread, inside `start_monitor`. That a later attempt
//!   started it is seen from the same record coming again.
//!
//! If a change stops those records from being logged there, the tests fail
//! saying so, and need a new way to cause the panic, not a weaker check.
//!
//! The runtime gets no session, and the policies' root is a key of the
//! test's under `HKEY_CURRENT_USER`, so nothing is blocked and no browser
//! policy is written.
//!
//! # Criteria covered
//!
//! - **P1** (#192) — a panic while starting the engine doesn't unwind out
//!   of the runtime; a later attempt starts the engine, which then serves
//!   the pipe, and the runtime still stops cleanly:
//!   `e2e::a_panic_while_starting_the_engine_is_contained_and_a_later_attempt_starts_it`.
//! - **P2** (#192) — a panic while starting the process monitor doesn't
//!   unwind out of the runtime; a later attempt starts the monitor, and the
//!   runtime still stops cleanly:
//!   `e2e::a_panic_while_starting_the_monitor_is_contained_and_a_later_attempt_starts_it`.

#![cfg(test)]

#[cfg(debug_assertions)]
#[path = "acceptance_t2_9/harness.rs"]
#[expect(dead_code, reason = "this file uses part of the harness")]
mod harness;

#[cfg(debug_assertions)]
mod e2e {
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use keitora_service::extension::ExtensionSettings;
    use keitora_service::monitor::Owner;
    use keitora_service::policies::PolicyRoot;
    use keitora_service::runtime::{self, StopReason};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event as LogRecord, Metadata, Subscriber};

    use crate::harness::{self, Sandbox, WAIT};

    /// This file's name, for its sandboxes.
    const SUITE: &str = "acceptance_t5_2_panics";

    /// The key, under `HKEY_CURRENT_USER`, the runtime gets as the root of
    /// the browser policies: never the real policies of a browser.
    const POLICY_SUBKEY: &str = r"Software\Keitora-tests\acceptance_t5_2_panics";

    /// The modules whose first record panics in the engine's test: what
    /// `start_engine` runs.
    const ENGINE_MODULES: &[&str] = &["keitora_service::store", "keitora_service::engine"];

    /// The module whose first record panics in the monitor's test: what
    /// `start_monitor` runs.
    const MONITOR_MODULES: &[&str] = &["keitora_service::monitor"];

    /// What the panicking subscriber saw.
    #[derive(Debug, Default)]
    struct Seen {
        /// The record it panicked on: its level and module.
        panicked_on: Option<String>,
        /// How many records from the same modules came after that one.
        after_panic: u32,
    }

    /// A subscriber that panics on the first record from one of `modules`,
    /// and only counts the later ones.
    struct PanicOnce {
        modules: &'static [&'static str],
        seen: Arc<Mutex<Seen>>,
    }

    impl Subscriber for PanicOnce {
        fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _span: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _span: &Id, _values: &Record<'_>) {}

        fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

        fn event(&self, record: &LogRecord<'_>) {
            let metadata = record.metadata();
            let module = metadata.target();
            if !self
                .modules
                .iter()
                .any(|watched| module.starts_with(watched))
            {
                return;
            }
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            if seen.panicked_on.is_some() {
                seen.after_panic = seen
                    .after_panic
                    .checked_add(1)
                    .expect("fewer than 2^32 records");
                return;
            }
            seen.panicked_on = Some(format!("{} {module}", metadata.level()));
            drop(seen);
            panic!("a panic injected by the test, on a record from {module} (#192)");
        }

        fn enter(&self, _span: &Id) {}

        fn exit(&self, _span: &Id) {}
    }

    /// `runtime::run`, in this process, on a thread whose records go to a
    /// [`PanicOnce`].
    struct InProcess {
        stop: Sender<StopReason>,
        thread: JoinHandle<StopReason>,
        seen: Arc<Mutex<Seen>>,
    }

    impl InProcess {
        /// Runs the runtime on `data`, for `owner`, panicking on the first
        /// record from `modules`, once nothing else serves the pipe.
        fn start(data: PathBuf, owner: Option<Owner>, modules: &'static [&'static str]) -> Self {
            harness::block_on(harness::wait_until_the_pipe_is_free());
            let seen = Arc::new(Mutex::new(Seen::default()));
            let subscriber = PanicOnce {
                modules,
                seen: Arc::clone(&seen),
            };
            let policies = PolicyRoot::current_user(POLICY_SUBKEY).expect("a valid test subkey");
            let (stop, stop_requests) = mpsc::channel();
            let thread = thread::Builder::new()
                .name("t5_2 runtime".to_owned())
                .spawn(move || {
                    tracing::subscriber::with_default(subscriber, || {
                        runtime::run(
                            &stop_requests,
                            Some(data.as_path()),
                            owner,
                            &ExtensionSettings::default(),
                            &policies,
                        )
                    })
                })
                .expect("starts the runtime's thread");
            Self { stop, thread, seen }
        }

        /// The record the subscriber panicked on, if it has.
        fn panicked_on(&self) -> Option<String> {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .panicked_on
                .clone()
        }

        /// How many records from the watched modules came after the panic.
        fn after_panic(&self) -> u32 {
            self.seen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .after_panic
        }

        /// Fails the test if the runtime's thread has ended: nothing was
        /// asked to stop it, so a panic unwound out of `runtime::run`.
        fn assert_running(&self, what: &str) {
            assert!(
                !self.thread.is_finished(),
                "{what}: runtime::run ended without being asked to stop, so the panic injected \
                 on {:?} unwound out of it; in service mode it would abort the process, which \
                 recovery restarts into the same panic (#192)",
                self.panicked_on()
            );
        }

        /// Waits until `condition` holds, failing the test if the runtime's
        /// thread ends first or it doesn't within [`WAIT`].
        fn wait_until(&self, what: &str, condition: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !condition(self) {
                self.assert_running(what);
                assert!(start.elapsed() < WAIT, "{what}: not within {WAIT:?}");
                thread::sleep(Duration::from_millis(20));
            }
        }

        /// Waits until the engine answers `GetState` on the pipe, failing
        /// the test if the runtime's thread ends first.
        fn wait_for_engine(&self) {
            harness::block_on(async {
                let ended = async {
                    while !self.thread.is_finished() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                };
                tokio::select! {
                    _state = harness::wait_for_engine(WAIT) => {}
                    () = ended => self.assert_running("waiting for the engine"),
                }
            });
        }

        /// Asks the runtime to stop, as the SCM does, and returns why it
        /// stopped; fails the test if its thread panicked.
        fn stop(self) -> StopReason {
            // An error means the runtime already stopped; `join` tells why.
            let _ = self.stop.send(StopReason::ServiceControl);
            match self.thread.join() {
                Ok(reason) => reason,
                Err(_) => panic!(
                    "runtime::run panicked: the panic injected on {:?} wasn't contained (#192)",
                    self.seen
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .panicked_on
                ),
            }
        }
    }

    /// Deletes the test's policy root, if anything created it.
    fn delete_policy_root() {
        let reg = Path::new(&std::env::var_os("SystemRoot").expect("SystemRoot is set"))
            .join(r"System32\reg.exe");
        let _ = Command::new(reg)
            .args([
                "delete",
                &format!(r"HKEY_CURRENT_USER\{POLICY_SUBKEY}"),
                "/f",
            ])
            .output();
    }

    #[test]
    fn a_panic_while_starting_the_engine_is_contained_and_a_later_attempt_starts_it() {
        let _one = harness::one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "engine");
        let run = InProcess::start(sandbox.data(), None, ENGINE_MODULES);

        // If this times out, nothing in keitora_service::store or ::engine
        // logged while the engine started: the test needs another way to
        // cause the panic (see the module documentation).
        run.wait_until("the panic injected while starting the engine", |run| {
            run.panicked_on().is_some()
        });
        run.wait_for_engine();

        assert_eq!(run.stop(), StopReason::ServiceControl);
        delete_policy_root();
    }

    #[test]
    fn a_panic_while_starting_the_monitor_is_contained_and_a_later_attempt_starts_it() {
        let _one = harness::one_at_a_time();
        let sandbox = Sandbox::new(SUITE, "monitor");
        let owner = Owner::current_process().expect("reads this process's user and session");
        let run = InProcess::start(sandbox.data(), Some(owner), MONITOR_MODULES);

        run.wait_until(
            "the panic injected while starting the process monitor",
            |run| run.panicked_on().is_some(),
        );
        run.wait_until(
            "a later attempt starts the process monitor (it logs from keitora_service::monitor \
             again)",
            |run| run.after_panic() >= 1,
        );
        run.wait_for_engine();

        assert_eq!(run.stop(), StopReason::ServiceControl);
        delete_policy_root();
    }
}
