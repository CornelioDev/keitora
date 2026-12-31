// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the service does once it has started, the same in service and
//! console mode (ADR-0019):
//!
//! 1. It claims the pipe [`PIPE_NAME`] first, before anything can fail,
//!    so that no other process can serve the name meanwhile. Until the
//!    first attempt to start the engine has finished, a request waits for
//!    it, up to [`FIRST_START_WAIT`]; after a failed attempt, every request
//!    is answered at once with the `internal` error until the engine exists.
//!    `Subscribe` is the exception: the pipe server answers it itself,
//!    `Subscribed` even with no engine, and the subscriber gets the events
//!    once there is one. If the pipe can't be created, for instance because
//!    another process serves its name, it keeps running and tries again
//!    every [`PIPE_RETRY`]: what the engine enforces must never depend on
//!    the pipe (ADR-0015).
//! 2. It opens the store in the data folder and creates the
//!    [`ServiceEngine`] with the service's one [`SystemClock`], the only
//!    clock it ever creates; the engine restores the stored session before
//!    it is served. The data folder and the store's files are held and
//!    checked before the store opens, and checked again after
//!    (`open_store`, [`StoreFiles`], ADR-0032): in service mode, files
//!    anyone but `SYSTEM` or Administrators could have written aren't
//!    used, so a foreign journal is never played back. Under `--console`
//!    they are, and a restored session then keeps its starter only if it is
//!    the console's own user ([`OwnerTrust`]). If the files are refused,
//!    the store can't be opened, or its snapshot or the restored session's
//!    blocklists read, there is no engine: the pipe goes on answering `internal`,
//!    nothing writes the store, and it tries again after
//!    [`STORE_RETRY_FIRST`], a delay that doubles after each failure up to
//!    [`STORE_RETRY_MAX`]. Once the engine exists, the pipe's handler serves
//!    it: the same pipe server goes on, so the name is never free.
//! 3. It starts the [`ProcessMonitor`] on the engine, for the [`Owner`] its
//!    mode gives: whoever started the session in service mode, its own
//!    user under `--console`, with the browser extensions' statuses
//!    ([`Extensions`], T-4.6), so that it also ends a browser without an
//!    active extension during a session that blocks a website. If the
//!    monitor can't start, it tries again every tick.
//! 4. It calls [`ServiceEngine::tick`] every [`TICK_INTERVAL`] until it is
//!    told to stop; a tick that panics is logged, and the next one runs.
//!    Each tick also checks that the monitor's scans still finish
//!    ([`ProcessMonitor::check_progress`]), and lets the extensions'
//!    reports expire ([`Extensions::expire`]).
//!
//!    Each tick also keeps the browser policies in step with the session
//!    ([`crate::policies`], T-5.1): set while the session's blocklist has a
//!    website target, breaks included, and put back otherwise. Until the
//!    engine exists, what an earlier run left set stays set: a session it
//!    restores may block a website, and is then never left without them.
//!    A failure is logged and tried again every [`POLICY_RETRY`]; it never
//!    changes the session. After a change to the machine's policies, never
//!    under `--console`, it asks Windows to refresh Group Policy, on a
//!    thread of its own, so that running browsers read them at once.
//!
//!    Each tick also keeps the uninstall guard in step with the session
//!    ([`crate::uninstall_guard`], T-5.5): set while a strict session is
//!    active, removed otherwise. It is also set before the engine is served,
//!    so before anyone sees a restored session, and before a start is
//!    answered. Until the engine exists it stays as it is: a session that
//!    can't be read may be a strict one. A failure is logged and tried again
//!    every tick; it never changes the session.
//!
//!    In service mode, the Service Control Manager is told at the same moments
//!    whether it may stop the service (#298): not during a strict session.
//!    Until the engine exists, the guard that an earlier run left says so.
//! 5. When told to stop, it closes the pipe, stops the monitor and saves a
//!    last checkpoint. The uninstall guard stays set if a strict session is
//!    still active. The browser policies stay as they are: a session the
//!    next start restores keeps them, and otherwise that start puts them
//!    back.
//!
//! A panic while it starts the pipe server, the engine or the monitor is
//! logged and counted as a failed attempt, tried again like any other
//! (#192); so is a panic in a tick's work. In service mode the runtime runs
//! under an `extern "system"` function, where a panic would abort the
//! process, and the restart actions (T-5.2, [`crate::recovery`]) would then
//! restart it into the same panic, again and again.
//!
//! The extensions' statuses don't depend on the engine: `report_extension`
//! and `get_extension_status` are answered from the start, also while the
//! engine can't start. At the start, it also adds the extension to the
//! browsers' force-install lists ([`BrowserPolicies::ensure_forcelist`]).
//!
//! Starting the engine runs on the main loop, so while SQLite waits for a
//! lock another process holds on the database (up to its busy timeout, 5 s,
//! for each statement), a stop request waits too.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use keitora_core::clock::Clock;
use keitora_ipc::{Event, ProtocolError, Request, Response};
use keitora_sys::console::StopKey;

use crate::clock::SystemClock;
use crate::engine::{self, EngineStartError, EventSink, OwnerTrust, ServiceEngine};
use crate::error_chain;
use crate::extension::{ExtensionSettings, Extensions, identify};
use crate::monitor::{Owner, ProcessMonitor, SystemTools};
use crate::pipe::{ClientIdentity, PIPE_NAME, PipeServer, Reporter, RequestHandler};
use crate::policies::{BrowserPolicies, PolicyRoot, RELEASE_EXTENSION_IDS};
use crate::stop_gate::StopGate;
use crate::store::{Distrust, Store, StoreFiles};
use crate::uninstall_guard::GuardKeeper;

/// How often the engine is ticked.
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);

/// How long the service waits before trying again to create a pipe that it
/// couldn't. A whole number of [`TICK_INTERVAL`]s.
pub const PIPE_RETRY: Duration = Duration::from_secs(5);

/// How long the service waits before trying again to start its engine, the
/// first time the store can't be opened or its snapshot read. The delay
/// doubles after each further failure. A whole number of
/// [`TICK_INTERVAL`]s.
pub const STORE_RETRY_FIRST: Duration = Duration::from_secs(1);

/// The longest the service waits between two attempts to start its engine.
/// A whole number of [`TICK_INTERVAL`]s.
pub const STORE_RETRY_MAX: Duration = Duration::from_secs(30);

/// How long the service waits before trying again to set or put back the
/// browser policies after it couldn't. A whole number of [`TICK_INTERVAL`]s.
pub const POLICY_RETRY: Duration = Duration::from_secs(30);

/// Why the service stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The Service Control Manager sent a stop or shutdown request.
    ServiceControl,
    /// Console mode: standard input reached its end or couldn't be read.
    StdinClosed,
    /// Console mode: the user pressed a stop key.
    Key(StopKey),
    /// Every sender of stop requests is gone, so none can come any more.
    NoStopSource,
}

impl fmt::Display for StopReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ServiceControl => f.write_str("the Service Control Manager asked it to"),
            Self::StdinClosed => f.write_str("standard input was closed"),
            Self::Key(key) => write!(f, "{key} was pressed"),
            Self::NoStopSource => f.write_str("nothing can ask it to stop any more"),
        }
    }
}

/// Runs the service, with its files in `data_dir`, until a [`StopReason`]
/// arrives on `stop`, and returns it.
///
/// The process monitor ends `owner`'s blocked processes; with no `owner`,
/// as when console mode can't read its own user, it doesn't run, and
/// nothing is ended. `extension` says which programs are the browsers and
/// the heartbeat's times: the defaults in service mode. `policies` is where
/// the browser policies and the uninstall guard are written:
/// `HKEY_LOCAL_MACHINE` in service mode, never in console mode.
///
/// With no `data_dir`, as when `%ProgramData%` isn't set, there is never an
/// engine: the pipe answers every request with the `internal` error (see
/// the [module documentation](self)). If every sender of `stop` is dropped,
/// it returns [`StopReason::NoStopSource`] rather than run with no way to
/// stop.
pub fn run(
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<Owner>,
    extension: &ExtensionSettings,
    policies: &PolicyRoot,
) -> StopReason {
    run_with_system_tools(
        stop,
        data_dir,
        owner,
        extension,
        &SystemTools::default(),
        policies,
    )
}

/// [`run`], with `system_tools` saying which programs are the system tools
/// that a strict session may end (T-5.6): [`SystemTools::default`] in
/// service mode, and in console mode the development setting's prefixed
/// names, so that tests never end a real one.
pub fn run_with_system_tools(
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<Owner>,
    extension: &ExtensionSettings,
    system_tools: &SystemTools,
    policies: &PolicyRoot,
) -> StopReason {
    run_on(
        PIPE_NAME,
        &Arc::new(EngineSlot::default()),
        stop,
        data_dir,
        owner.as_ref(),
        (extension, system_tools),
        Outside {
            policies: Some(policies),
            stop_gate: None,
        },
    )
}

/// [`run`] in service mode: `stop_gate` tells the Service Control Manager
/// whether it may stop the service (#298).
pub(crate) fn run_with_stop_gate(
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<Owner>,
    extension: &ExtensionSettings,
    policies: &PolicyRoot,
    stop_gate: &Arc<StopGate>,
) -> StopReason {
    run_on(
        PIPE_NAME,
        &Arc::new(EngineSlot::default()),
        stop,
        data_dir,
        owner.as_ref(),
        (extension, &SystemTools::default()),
        Outside {
            policies: Some(policies),
            stop_gate: Some(stop_gate),
        },
    )
}

/// What the service keeps in step with the session outside its data folder:
/// nothing, by default.
#[derive(Debug, Clone, Copy, Default)]
struct Outside<'a> {
    /// Where the browser policies and the uninstall guard are written.
    policies: Option<&'a PolicyRoot>,
    /// What tells the Service Control Manager whether it may stop the service.
    stop_gate: Option<&'a Arc<StopGate>>,
}

/// [`run_with_system_tools`], serving `handler` on the pipe `pipe_name`:
/// the unit tests serve a name of their own, ask `handler` directly, and
/// write nothing in the registry (`outside` by default). The settings of the
/// programs the monitor ends by file name, the browsers' and the system
/// tools', come as one pair.
fn run_on(
    pipe_name: &str,
    handler: &Arc<EngineSlot>,
    stop: &Receiver<StopReason>,
    data_dir: Option<&Path>,
    owner: Option<&Owner>,
    (extension, system_tools): (&ExtensionSettings, &SystemTools),
    outside: Outside<'_>,
) -> StopReason {
    tracing::info!("running");
    if data_dir.is_none() {
        tracing::error!(
            "no data folder, so the service runs without its engine and answers every request \
             with an error"
        );
    }
    if owner.is_none() {
        tracing::error!("no user to enforce on, so the process monitor doesn't run");
    }
    // The service's one clock: no client chooses, moves or replaces it.
    let clock: Arc<dyn Clock + Send + Sync> = Arc::new(SystemClock::new());
    if data_dir.is_none() {
        handler.attempt_failed();
    }
    let events = Arc::new(PipeEvents::default());
    let extensions = Arc::new(Extensions::new(
        extension.clone(),
        Arc::clone(&clock),
        Arc::<PipeEvents>::clone(&events),
    ));
    let followers = Arc::new(Followers {
        guard: outside.policies.cloned().map(GuardKeeper::new),
        stop_gate: outside.stop_gate.cloned(),
    });
    let served: Arc<dyn RequestHandler> = Arc::new(ServiceHandler {
        engine: Arc::clone(handler),
        extensions: Arc::clone(&extensions),
        followers: Arc::clone(&followers),
    });
    let mut pipe_retry = Retry::default();
    let mut store_retry = Retry::default();
    let mut engine: Option<Arc<ServiceEngine>> = None;
    let mut monitor: Option<ProcessMonitor> = None;
    let mut monitor_failed = false;
    let mut policies = outside.policies.cloned().map(PolicyKeeper::start);
    let reason = loop {
        // The pipe first, so that its name is held while the store opens.
        if !events.is_serving() && pipe_retry.is_due() {
            let serving = catch_unwind(AssertUnwindSafe(|| {
                events.serve(pipe_name, &served, pipe_retry.failures)
            }))
            .unwrap_or_else(|_| {
                tracing::error!("starting the pipe server panicked; it is tried again later");
                false
            });
            if serving {
                pipe_retry.succeeded();
            } else {
                pipe_retry.failed(PIPE_RETRY);
            }
        }
        if engine.is_none()
            && let Some(data_dir) = data_dir
            && store_retry.is_due()
        {
            // A panic is a failed attempt like any other: in service mode
            // it would otherwise abort the process, and recovery would
            // restart it into the same panic (#192).
            let attempt = catch_unwind(AssertUnwindSafe(|| {
                start_engine(data_dir, &clock, &events, owner, extension)
            }))
            .unwrap_or_else(|_| Err("starting the engine panicked".to_owned()));
            match attempt {
                Ok(started) => {
                    if store_retry.failures > 0 {
                        tracing::info!(
                            failures = store_retry.failures,
                            "the engine started; the service serves it"
                        );
                    }
                    store_retry.succeeded();
                    // Before anyone can see a restored session.
                    followers.start(&started);
                    handler.install(&started);
                    engine = Some(started);
                }
                Err(failure) => {
                    let delay = store_retry_delay(store_retry.failures.saturating_add(1));
                    if store_retry.failures == 0 {
                        tracing::error!(
                            "{failure}, so the service runs without its engine, answers every \
                             request with an error and tries again, first in {} s",
                            delay.as_secs()
                        );
                    } else {
                        tracing::debug!(
                            "the engine still can't start, trying again in {} s: {failure}",
                            delay.as_secs()
                        );
                    }
                    store_retry.failed(delay);
                    handler.attempt_failed();
                }
            }
        }
        if let Some(engine) = &engine {
            if monitor.is_none()
                && let Some(owner) = owner
            {
                monitor = start_monitor(
                    engine,
                    owner,
                    &extensions,
                    system_tools,
                    &mut monitor_failed,
                );
            }
            if catch_unwind(AssertUnwindSafe(|| engine.tick())).is_err() {
                tracing::error!("a tick of the engine panicked; the next one runs as usual");
            }
            followers.follow(engine);
            if let Some(monitor) = monitor.as_mut()
                && catch_unwind(AssertUnwindSafe(|| monitor.check_progress())).is_err()
            {
                tracing::error!("checking the process monitor's progress panicked");
            }
            if let Some(policies) = policies.as_mut() {
                let follow = || {
                    let hold = engine
                        .enforcement()
                        .session_has_a_website_at(engine.clock());
                    policies.follow(hold);
                };
                if catch_unwind(AssertUnwindSafe(follow)).is_err() {
                    tracing::error!("keeping the browser policies in step panicked");
                }
            }
        } else {
            followers.update_stop_gate();
        }
        if catch_unwind(AssertUnwindSafe(|| extensions.expire())).is_err() {
            tracing::error!("expiring the extensions' reports panicked");
        }
        match stop.recv_timeout(TICK_INTERVAL) {
            Ok(reason) => break reason,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break StopReason::NoStopSource,
        }
    };
    events.stop_serving();
    if let Some(monitor) = monitor {
        monitor.shutdown();
    }
    if let Some(engine) = engine {
        if catch_unwind(AssertUnwindSafe(|| engine.checkpoint())).is_err() {
            tracing::error!("the last checkpoint panicked");
        }
        // A session that has just ended doesn't leave it set.
        followers.follow(&engine);
    }
    tracing::info!("stopping: {reason}");
    reason
}

/// What must know at once whether a strict session is active: the uninstall
/// guard and the Service Control Manager. A panic in either is logged, like one
/// in any other of the main loop's work, and doesn't keep the other from it.
#[derive(Debug)]
struct Followers {
    /// The uninstall guard.
    guard: Option<GuardKeeper>,
    /// What tells the Service Control Manager.
    stop_gate: Option<Arc<StopGate>>,
}

impl Followers {
    /// Follows `engine`, which has just started, from now on.
    fn start(&self, engine: &Arc<ServiceEngine>) {
        if let Some(gate) = &self.stop_gate {
            gate.engine_started(engine);
        }
        self.follow(engine);
    }

    /// Brings both in step with `engine`'s session.
    fn follow(&self, engine: &ServiceEngine) {
        if let Some(guard) = &self.guard
            && catch_unwind(AssertUnwindSafe(|| guard.follow(engine))).is_err()
        {
            tracing::error!("keeping the uninstall guard in step panicked");
        }
        self.update_stop_gate();
    }

    /// Tells the Service Control Manager whether it may stop the service, if
    /// that changed: by the engine's session, or by the uninstall guard while
    /// there is no engine.
    fn update_stop_gate(&self) {
        if let Some(gate) = &self.stop_gate
            && catch_unwind(AssertUnwindSafe(|| gate.update())).is_err()
        {
            tracing::error!("telling the Service Control Manager about the session panicked");
        }
    }
}

/// Opens the store in `data_dir` and creates the engine on it, which
/// restores the stored session, with `clock`, `events` as its sink, and the
/// browsers of `extension`.
///
/// # Errors
///
/// Why it couldn't, described for the logs: a store error by its own
/// message only, never SQLite's text or a stored value.
fn start_engine(
    data_dir: &Path,
    clock: &Arc<dyn Clock + Send + Sync>,
    events: &Arc<PipeEvents>,
    owner: Option<&Owner>,
    extension: &ExtensionSettings,
) -> Result<Arc<ServiceEngine>, String> {
    let (store, trust) = open_store(data_dir, owner)?;
    let sink: Arc<dyn EventSink> = Arc::<PipeEvents>::clone(events);
    match ServiceEngine::with_owner_trust(store, Arc::clone(clock), sink, &trust) {
        Ok(engine) => Ok(Arc::new(engine.with_browsers(extension.clone()))),
        Err(EngineStartError::LoadSnapshot(error)) => Err(format!(
            "couldn't read the stored engine snapshot ({})",
            engine::describe(&error)
        )),
        Err(EngineStartError::LoadBlocklist(error)) => Err(format!(
            "couldn't read the restored session's blocklists ({})",
            engine::describe(&error)
        )),
        Err(error) => Err(error_chain(&error)),
    }
}

/// Opens the store in `data_dir`, once its files are checked, and tells
/// which starter a restored session may keep (ADR-0019, ADR-0032).
///
/// The data folder and the store's files are held ([`StoreFiles`]) and
/// checked before the store opens, as opening plays back a hot journal, and
/// keeps the journal file as the store's; they stay held until it has
/// opened, so none can be swapped in between, but for the journal, released
/// just before (see [`StoreFiles::release_journal`]). They are checked
/// again after, as opening may create them. In service mode, files that
/// fail either check aren't used: before the open, the store isn't opened
/// at all, so a foreign journal is never played back; after it, the store
/// is closed again. Under `--console` nothing is refused: what the checks
/// find only limits which starter a restored session keeps.
///
/// # Errors
///
/// Why it couldn't, described for the logs with no account and no path:
/// the store couldn't be opened, or, in service mode, its files failed a
/// check or couldn't be checked.
fn open_store(data_dir: &Path, owner: Option<&Owner>) -> Result<(Store, OwnerTrust), String> {
    let mut held = StoreFiles::hold(data_dir);
    let before = held
        .as_ref()
        .map_err(|reason| *reason)
        .and_then(StoreFiles::check);
    if let (Some(Owner::InteractiveUser), Err(reason)) = (owner, before) {
        return Err(refusal(reason));
    }
    if let Ok(files) = held.as_mut() {
        files.release_journal();
    }
    let store = Store::open(data_dir)
        .map_err(|error| format!("couldn't open the database ({})", engine::describe(&error)))?;
    let after = StoreFiles::hold(data_dir).and_then(|files| files.check());
    drop(held);
    let trust = owner_trust(either_distrusted(before, after), owner)?;
    Ok((store, trust))
}

/// Why service mode doesn't use the store's files, for the logs.
fn refusal(reason: Distrust) -> String {
    if reason.is_definite() {
        format!(
            "the store's files aren't trusted, so the store isn't opened ({reason}); an              administrator should move the data folder away, then restart the service"
        )
    } else {
        format!("couldn't check who may write the store's files ({reason})")
    }
}

/// The worse of the two checks of the store's files: a definite reason
/// first, as one of them is enough to distrust the files.
fn either_distrusted(
    before: Result<(), Distrust>,
    after: Result<(), Distrust>,
) -> Result<(), Distrust> {
    match (before, after) {
        (Err(reason), _) | (_, Err(reason)) if reason.is_definite() => Err(reason),
        (before, after) => before.and(after),
    }
}

/// Which starter a restored session may keep, given what the checks of the
/// store's files found (ADR-0019, ADR-0032): any, if they can only have
/// been written by `SYSTEM` or Administrators. Otherwise, under
/// `--console` (`Owner::User`), only the console's own user, whose
/// processes are the only ones its monitor ever ends; with no owner,
/// nobody. The engine logs a starter it drops, with `files`' reason.
///
/// # Errors
///
/// In service mode, whatever the reason: the service doesn't use files
/// that fail the check, and tries again later, which helps if their
/// security couldn't be read ([`Distrust::Unreadable`]), which may not
/// last.
fn owner_trust(files: Result<(), Distrust>, owner: Option<&Owner>) -> Result<OwnerTrust, String> {
    let Err(reason) = files else {
        return Ok(OwnerTrust::Any);
    };
    match owner {
        Some(Owner::User { sid, .. }) => Ok(OwnerTrust::Only {
            sid: sid.clone(),
            reason: reason.to_string(),
        }),
        Some(Owner::InteractiveUser) => Err(refusal(reason)),
        None => Ok(OwnerTrust::Nobody {
            reason: reason.to_string(),
        }),
    }
}

/// Starts the process monitor on `engine` for `owner`, with the browsers'
/// `extensions`, or returns `None` if it can't. `failed` says whether the
/// attempt before failed too, so that only the first failure of a row is
/// logged as an error.
///
/// A panic while it starts is a failed attempt too (#192): the monitor
/// stops the threads it had started before the panic reaches here, so the
/// next attempt never runs beside them.
fn start_monitor(
    engine: &Arc<ServiceEngine>,
    owner: &Owner,
    extensions: &Arc<Extensions>,
    system_tools: &SystemTools,
    failed: &mut bool,
) -> Option<ProcessMonitor> {
    let attempt = catch_unwind(AssertUnwindSafe(|| {
        ProcessMonitor::start_with_extensions(
            Arc::clone(engine),
            owner.clone(),
            Arc::clone(extensions),
            system_tools.clone(),
        )
    }));
    let failure = match attempt {
        Ok(Ok(monitor)) => {
            *failed = false;
            return Some(monitor);
        }
        Ok(Err(error)) => error_chain(&error),
        Err(_) => "starting it panicked".to_owned(),
    };
    if *failed {
        tracing::debug!("still couldn't start the process monitor: {failure}");
    } else {
        tracing::error!("couldn't start the process monitor, trying again every tick: {failure}");
    }
    *failed = true;
    None
}

/// Keeps the browser policies in step with the session (T-5.1): held while
/// the session's blocklist has a website target, put back otherwise. It
/// does nothing until told which, so that what an earlier run left set stays
/// set until the engine knows whether a restored session needs it: then it
/// either puts it back or sets what is missing, never both.
#[derive(Debug)]
struct PolicyKeeper {
    /// The policies.
    policies: BrowserPolicies,
    /// What the last attempt aimed for: `Some(true)` to set them,
    /// `Some(false)` to put them back; `None` before the first.
    aim: Option<bool>,
    /// When to try again after the last attempt failed.
    retry: Retry,
    /// What asks Windows to refresh Group Policy after a change, for the
    /// machine's own policies only: `None` under `--console`, whose root no
    /// browser reads.
    refresher: Option<GroupPolicyRefresher>,
}

impl PolicyKeeper {
    /// The keeper of the policies under `root`. It adds the released
    /// extension to the browsers' force-install lists, and logs a failure.
    fn start(root: PolicyRoot) -> Self {
        let policies = BrowserPolicies::new(root);
        tracing::info!("the browser policies are written under {}", policies.root());
        match catch_unwind(AssertUnwindSafe(|| {
            policies.ensure_forcelist(&RELEASE_EXTENSION_IDS)
        })) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                "couldn't add the extension to the browsers' force-install policies: {}",
                error_chain(&error)
            ),
            Err(_) => tracing::error!(
                "adding the extension to the browsers' force-install policies panicked"
            ),
        }
        let refresher = policies.is_machine_wide().then(GroupPolicyRefresher::start);
        Self {
            policies,
            aim: None,
            retry: Retry::default(),
            refresher,
        }
    }

    /// Sets the policies if `hold`, puts them back otherwise, when that
    /// changed since the last attempt, or when the last attempt failed and
    /// [`POLICY_RETRY`] has passed. Only the first failure of a row is
    /// logged as a warning. If that changed a value of the machine's
    /// policies, even when another failed, it asks Windows to refresh Group
    /// Policy, off the main loop, so that running browsers read them at once.
    fn follow(&mut self, hold: bool) {
        if self.aim == Some(hold) {
            if self.retry.failures == 0 || !self.retry.is_due() {
                return;
            }
        } else {
            self.retry.succeeded();
        }
        self.aim = Some(hold);
        let (done, outcome) = if hold {
            ("set", self.policies.apply_counted())
        } else {
            ("put back", self.policies.restore_counted())
        };
        if outcome.changed > 0
            && let Some(refresher) = &self.refresher
        {
            refresher.request();
        }
        match outcome.result {
            Ok(()) if self.retry.failures > 0 => {
                tracing::info!(
                    failures = self.retry.failures,
                    "the browser policies are {done} now"
                );
                self.retry.succeeded();
            }
            Ok(()) => tracing::info!("the browser policies are {done}"),
            Err(error) if self.retry.failures == 0 => {
                tracing::warn!(
                    "couldn't {done} every browser policy, trying again every {} s: {}",
                    POLICY_RETRY.as_secs(),
                    error_chain(&error)
                );
                self.retry.failed(POLICY_RETRY);
            }
            Err(error) => {
                tracing::debug!(
                    "still couldn't {done} every browser policy: {}",
                    error_chain(&error)
                );
                self.retry.failed(POLICY_RETRY);
            }
        }
    }
}

/// Asks Windows to refresh the computer's Group Policy on a thread of its
/// own, after the service changed the machine's browser policies (T-5.1).
///
/// Chromium-based browsers don't watch their policy keys: they read them
/// again on Group Policy's machine notification, or on a timer of about 15
/// minutes, so without a refresh a running browser could go on without the
/// session's policies for most of a focus block. The refresh is a
/// synchronous call to the Group Policy service, so it runs on this thread,
/// never on the main loop. At most one request waits, as a refresh reads the
/// policies as they are when it runs. A failure is logged and changes
/// nothing else: the policies are already written, and the browsers read
/// them at their next start or timer.
#[derive(Debug)]
struct GroupPolicyRefresher {
    /// Where the requests go; `None` if the thread couldn't start, and then
    /// the refresh runs on the caller's thread.
    requests: Option<SyncSender<()>>,
}

impl GroupPolicyRefresher {
    /// Starts the thread, or falls back to refreshing on the caller's
    /// thread if it can't, which is logged.
    fn start() -> Self {
        let (requests, received) = mpsc::sync_channel::<()>(1);
        let spawned = thread::Builder::new()
            .name("group policy refresh".to_owned())
            .spawn(move || {
                // Ends once the keeper, and with it the sender, is dropped.
                while received.recv().is_ok() {
                    refresh_group_policy();
                }
            });
        match spawned {
            Ok(_) => Self {
                requests: Some(requests),
            },
            Err(error) => {
                tracing::warn!(
                    "couldn't start the thread that refreshes Group Policy after the browser                      policies change, so the service's main loop refreshes it: {}",
                    error_chain(&error)
                );
                Self { requests: None }
            }
        }
    }

    /// Asks for a refresh, without waiting for it.
    fn request(&self) {
        match self.requests.as_ref().map(|requests| requests.try_send(())) {
            // Sent, or a refresh that hasn't started yet is already asked
            // for, which reads the policies as they will be.
            Some(Ok(()) | Err(TrySendError::Full(()))) => {}
            Some(Err(TrySendError::Disconnected(()))) | None => refresh_group_policy(),
        }
    }
}

/// Asks Windows to refresh the computer's Group Policy, and logs a failure.
fn refresh_group_policy() {
    match keitora_sys::group_policy::refresh_machine_policy() {
        Ok(()) => tracing::debug!("asked Windows to refresh Group Policy for the browser policies"),
        Err(error) => tracing::warn!(
            "couldn't ask Windows to refresh Group Policy, so running browsers may read the              changed browser policies only at their next start or within about 15 minutes: {}",
            error_chain(&error)
        ),
    }
}

/// When to try again something that failed, counted in ticks of the main
/// loop.
#[derive(Debug, Default)]
struct Retry {
    /// How many attempts in a row failed.
    failures: u32,
    /// How many ticks to let pass before the next attempt.
    wait: u64,
}

impl Retry {
    /// Whether to try now; if not, one tick of the wait passes.
    fn is_due(&mut self) -> bool {
        if self.wait == 0 {
            return true;
        }
        self.wait = self.wait.saturating_sub(1);
        false
    }

    /// Records a failed attempt: the next one is due `delay` later.
    fn failed(&mut self, delay: Duration) {
        self.failures = self.failures.saturating_add(1);
        self.wait = ticks(delay).saturating_sub(1);
    }

    /// Records an attempt that worked.
    fn succeeded(&mut self) {
        *self = Self::default();
    }
}

/// `delay` in whole [`TICK_INTERVAL`]s, at least one.
fn ticks(delay: Duration) -> u64 {
    delay
        .as_secs()
        .checked_div(TICK_INTERVAL.as_secs())
        .unwrap_or(1)
        .max(1)
}

/// How long to wait after `failures` attempts in a row to start the engine
/// failed: [`STORE_RETRY_FIRST`] after the first, twice as long after each
/// further one, never more than [`STORE_RETRY_MAX`].
fn store_retry_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(31);
    let factor = 1_u32.checked_shl(doublings).unwrap_or(u32::MAX);
    STORE_RETRY_FIRST
        .saturating_mul(factor)
        .min(STORE_RETRY_MAX)
}

/// How long a request waits for the first attempt to start the engine
/// before it is answered `internal`: longer than SQLite's busy timeout
/// (5 s, for each statement), so that a first attempt that waits once on a
/// lock another process holds still answers the requests that wait for it.
pub const FIRST_START_WAIT: Duration = Duration::from_secs(10);

/// What the pipe serves: the engine once it exists, and until then the
/// `internal` error for every request, so that the service holds the pipe's
/// name while it can't open its store. The engine is set once and never
/// replaced, so the pipe server that answered `internal` goes on to serve
/// it, and the name is never free in between.
///
/// While the first attempt to start the engine runs, as when a fresh store
/// is created, a request waits for it, up to [`FIRST_START_WAIT`], rather
/// than get `internal` from a service that is about to answer. Once an
/// attempt failed, requests are answered at once until the engine exists.
/// `Subscribe` never reaches this: the pipe server answers it itself.
#[derive(Debug, Default)]
struct EngineSlot {
    /// Where the engine stands, behind a lock only held to read or change it.
    state: Mutex<Slot>,
    /// Signalled when `state` leaves [`Slot::Starting`].
    changed: Condvar,
}

/// Where the engine stands, for [`EngineSlot`].
#[derive(Debug, Default)]
enum Slot {
    /// The first attempt to start it hasn't finished.
    #[default]
    Starting,
    /// An attempt failed, or none can be made; a later one may still work.
    Down,
    /// It runs.
    Up(Arc<ServiceEngine>),
}

impl EngineSlot {
    /// The state, behind its lock. Nothing panics while it is held.
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serves `engine` from now on. Only the first engine is ever served;
    /// the service creates one.
    fn install(&self, engine: &Arc<ServiceEngine>) {
        let mut state = self.lock();
        if matches!(*state, Slot::Up(_)) {
            tracing::error!("a second engine was created; the first one is still served");
            return;
        }
        *state = Slot::Up(Arc::clone(engine));
        drop(state);
        self.changed.notify_all();
    }

    /// Records that an attempt to start the engine failed, or that none can
    /// be made: requests no longer wait.
    fn attempt_failed(&self) {
        let mut state = self.lock();
        if matches!(*state, Slot::Starting) {
            *state = Slot::Down;
        }
        drop(state);
        self.changed.notify_all();
    }

    /// The engine, waiting up to [`FIRST_START_WAIT`] while the first
    /// attempt to start it runs; `None` if there is none.
    fn engine(&self) -> Option<Arc<ServiceEngine>> {
        let state = self.lock();
        let (state, _) = self
            .changed
            .wait_timeout_while(state, FIRST_START_WAIT, |state| {
                matches!(state, Slot::Starting)
            })
            .unwrap_or_else(PoisonError::into_inner);
        match &*state {
            Slot::Up(engine) => Some(Arc::clone(engine)),
            Slot::Starting | Slot::Down => None,
        }
    }
}

/// The answer to every request while there is no engine.
fn engine_down() -> Response {
    Response::Error {
        error: ProtocolError::Internal,
    }
}

impl RequestHandler for EngineSlot {
    fn handle(&self, request: Request) -> Response {
        self.engine()
            .map_or_else(engine_down, |engine| engine.handle(request))
    }

    fn handle_from(&self, client: Option<&ClientIdentity>, request: Request) -> Response {
        self.engine()
            .map_or_else(engine_down, |engine| engine.handle_from(client, request))
    }
}

/// What the pipe serves: the extensions' heartbeat and statuses, which need
/// no engine, and every other request through the [`EngineSlot`].
#[derive(Debug)]
struct ServiceHandler {
    /// The engine, once it exists.
    engine: Arc<EngineSlot>,
    /// The browsers' extension statuses.
    extensions: Arc<Extensions>,
    /// What knows of a strict session before its start is answered.
    followers: Arc<Followers>,
}

impl ServiceHandler {
    /// The answer to `request` if it is about the extensions.
    fn extension_answer(&self, request: &Request) -> Option<Response> {
        matches!(request, Request::GetExtensionStatus).then(|| Response::ExtensionStatus {
            browsers: self.extensions.statuses(),
        })
    }

    /// The engine's answer to `request`, as `handle` gets it. If it starts a
    /// session, the uninstall guard and the Service Control Manager know it
    /// before the answer is sent, once the engine's lock is free again. The
    /// request itself plays no part in what they are told: only the engine's
    /// session does.
    fn engine_answer(
        &self,
        request: Request,
        handle: impl FnOnce(&EngineSlot, Request) -> Response,
    ) -> Response {
        let starts = matches!(request, Request::StartSession { .. });
        let answer = handle(&self.engine, request);
        if starts
            && answer == Response::Ok
            && let Some(engine) = self.engine.engine()
        {
            self.followers.follow(&engine);
        }
        answer
    }
}

impl RequestHandler for ServiceHandler {
    fn handle(&self, request: Request) -> Response {
        self.extension_answer(&request)
            .unwrap_or_else(|| self.engine_answer(request, EngineSlot::handle))
    }

    fn handle_from(&self, client: Option<&ClientIdentity>, request: Request) -> Response {
        self.extension_answer(&request).unwrap_or_else(|| {
            self.engine_answer(request, |engine, request| {
                engine.handle_from(client, request)
            })
        })
    }

    /// Accepts the report only from a client that a supported browser
    /// started, by the process tree ([`identify`]); anything the client
    /// says about the browser plays no part.
    fn report_extension(&self, reporter: &Reporter, site_access: bool) -> Response {
        match identify(reporter, self.extensions.settings()) {
            Some(browser) => {
                self.extensions
                    .report(reporter.connection, browser, site_access);
                Response::Ok
            }
            None => {
                tracing::debug!("refused an extension report from a client no browser started");
                Response::Error {
                    error: ProtocolError::NotPermitted,
                }
            }
        }
    }

    fn connection_closed(&self, connection: u64) {
        self.extensions.disconnected(connection);
    }
}

/// Sends the engine's events to the subscribers of the pipe server, while
/// one runs; events published while none does reach no one.
#[derive(Debug, Default)]
struct PipeEvents {
    /// The running pipe server, if any.
    server: Mutex<Option<PipeServer>>,
}

impl PipeEvents {
    /// The server, behind its lock. A panic while it was held changes
    /// nothing a later call relies on.
    fn server(&self) -> MutexGuard<'_, Option<PipeServer>> {
        self.server.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a pipe server runs.
    fn is_serving(&self) -> bool {
        self.server().is_some()
    }

    /// Starts serving `handler` on `pipe_name`. Returns whether it could.
    /// `failures` is how many attempts in a row failed before, so that only
    /// the first failure of a row is logged as a warning.
    fn serve(&self, pipe_name: &str, handler: &Arc<dyn RequestHandler>, failures: u32) -> bool {
        match PipeServer::start(pipe_name, Arc::clone(handler)) {
            Ok(server) => {
                *self.server() = Some(server);
                tracing::info!("serving clients on the pipe");
                true
            }
            Err(error) if failures == 0 => {
                tracing::warn!(
                    "couldn't serve the pipe, trying again every {} s: {}",
                    PIPE_RETRY.as_secs(),
                    error_chain(&error)
                );
                false
            }
            Err(error) => {
                tracing::debug!("still couldn't serve the pipe: {}", error_chain(&error));
                false
            }
        }
    }

    /// Stops the pipe server, if one runs.
    fn stop_serving(&self) {
        // Taken out first, so that the lock isn't held while the server
        // waits for the requests in progress, which may publish events.
        let server = self.server().take();
        if let Some(server) = server {
            server.shutdown();
        }
    }
}

impl EventSink for PipeEvents {
    fn publish(&self, event: Event) {
        if let Some(server) = &*self.server() {
            server.publish(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    use keitora_core::engine::{LockKind, PomodoroPreset};
    use keitora_core::model::{Blocklist, SitePattern, Target};
    use keitora_ipc::Phase;

    use super::*;
    use crate::uninstall_guard::UninstallGuard;

    /// A pipe name of this test's own, so that no test serves the real one.
    fn test_pipe(test_name: &str) -> String {
        format!(
            r"\\.\pipe\keitora-runtime-unit-{test_name}-{}",
            std::process::id()
        )
    }

    #[test]
    fn run_returns_the_first_stop_reason() {
        let (sender, receiver) = mpsc::channel();
        sender
            .send(StopReason::StdinClosed)
            .expect("the receiver is alive");
        sender
            .send(StopReason::ServiceControl)
            .expect("the receiver is alive");
        assert_eq!(
            run_on(
                &test_pipe("first-reason"),
                &Arc::new(EngineSlot::default()),
                &receiver,
                None,
                None,
                (&ExtensionSettings::default(), &SystemTools::default()),
                Outside::default()
            ),
            StopReason::StdinClosed
        );
    }

    #[test]
    fn run_returns_when_nothing_can_stop_it_any_more() {
        let (sender, receiver) = mpsc::channel();
        drop(sender);
        assert_eq!(
            run_on(
                &test_pipe("no-stop-source"),
                &Arc::new(EngineSlot::default()),
                &receiver,
                None,
                None,
                (&ExtensionSettings::default(), &SystemTools::default()),
                Outside::default()
            ),
            StopReason::NoStopSource
        );
    }

    #[test]
    fn stop_reasons_read_as_sentences() {
        assert_eq!(
            StopReason::Key(StopKey::CtrlBreak).to_string(),
            "Ctrl+Break was pressed"
        );
    }

    #[test]
    fn events_with_no_server_go_nowhere() {
        let events = PipeEvents::default();
        assert!(!events.is_serving());
        events.publish(Event::BlocklistChanged {
            id: "work".to_owned(),
        });
        events.stop_serving();
        assert!(!events.is_serving());
    }

    #[test]
    fn the_retries_are_whole_ticks() {
        for delay in [PIPE_RETRY, STORE_RETRY_FIRST, STORE_RETRY_MAX, POLICY_RETRY] {
            assert!(delay >= TICK_INTERVAL);
            assert_eq!(delay.subsec_nanos(), 0);
        }
        assert_eq!(TICK_INTERVAL.subsec_nanos(), 0);
    }

    #[test]
    fn the_store_is_retried_ever_later_up_to_the_cap() {
        let delays: Vec<u64> = (1..=8)
            .map(|failures| store_retry_delay(failures).as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(store_retry_delay(u32::MAX), STORE_RETRY_MAX);
        assert_eq!(store_retry_delay(0), STORE_RETRY_FIRST);
    }

    #[test]
    fn the_browser_policies_are_tried_again_only_after_their_retry() {
        // A NUL makes every registry call fail before it is made, so this
        // test writes nothing.
        let root = PolicyRoot::current_user("Software\0Keitora-test").expect("no empty part");
        let mut keeper = PolicyKeeper::start(root);
        assert_eq!(keeper.aim, None, "nothing is done until told");
        assert!(
            keeper.refresher.is_none(),
            "only the machine's own policies refresh Group Policy"
        );

        keeper.follow(true);
        assert_eq!((keeper.aim, keeper.retry.failures), (Some(true), 1));
        for _ in 1..ticks(POLICY_RETRY) {
            keeper.follow(true);
        }
        assert_eq!(keeper.retry.failures, 1, "not tried again before the retry");
        keeper.follow(true);
        assert_eq!(keeper.retry.failures, 2, "tried again once it is due");

        keeper.follow(false);
        assert_eq!(
            (keeper.aim, keeper.retry.failures),
            (Some(false), 1),
            "a change is tried at once, as a first attempt"
        );
    }

    #[test]
    fn a_retry_is_due_after_its_delay_in_ticks() {
        let mut retry = Retry::default();
        assert!(retry.is_due(), "the first attempt is due at once");
        retry.failed(Duration::from_secs(3));
        assert_eq!(retry.failures, 1);
        // Two ticks pass without an attempt; the third tick tries again.
        assert!(!retry.is_due());
        assert!(!retry.is_due());
        assert!(retry.is_due());
        retry.failed(TICK_INTERVAL);
        assert!(
            retry.is_due(),
            "a one-tick delay tries again at the next tick"
        );
        retry.succeeded();
        assert_eq!(retry.failures, 0);
    }

    #[test]
    fn an_engine_whose_store_cant_be_opened_isnt_created() {
        // A file where the data folder should be: the store can't create it.
        let blocker = std::env::temp_dir().join(format!(
            "keitora-runtime-unit-blocker-{}",
            std::process::id()
        ));
        std::fs::write(&blocker, b"not a folder").expect("writes the file");
        let clock: Arc<dyn Clock + Send + Sync> = Arc::new(SystemClock::new());
        let events = Arc::new(PipeEvents::default());
        let browsers = ExtensionSettings::default();
        let failure = start_engine(&blocker.join("data"), &clock, &events, None, &browsers)
            .expect_err("no engine without a store");
        let _ = std::fs::remove_file(&blocker);
        assert!(
            failure.starts_with("couldn't open the database"),
            "{failure}"
        );
    }

    #[test]
    fn without_an_engine_every_request_is_an_internal_error() {
        let slot = EngineSlot::default();
        slot.attempt_failed();
        let started = Instant::now();
        for request in [
            Request::GetState,
            Request::StopSession { text: None },
            Request::DeleteBlocklist {
                id: "work".to_owned(),
            },
        ] {
            assert_eq!(slot.handle(request.clone()), engine_down());
            assert_eq!(slot.handle_from(None, request), engine_down());
        }
        assert!(
            started.elapsed() < FIRST_START_WAIT,
            "once an attempt failed, requests don't wait"
        );
        assert_eq!(
            engine_down(),
            Response::Error {
                error: ProtocolError::Internal
            }
        );
    }

    /// A fresh folder named after a test, under the system's temporary
    /// folder, deleted when dropped.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(test_name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join("keitora-runtime-unit-tests")
                .join(format!("{test_name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("creates the sandbox");
            Self(dir)
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An engine on a store in `dir`, holding the blocklist `work`.
    fn engine_in(dir: &Path) -> ServiceEngine {
        let mut store = Store::open(dir).expect("opens");
        store
            .put_blocklist(&Blocklist {
                id: "work".to_owned(),
                name: "Work".to_owned(),
                color: "#112233".to_owned(),
                targets: vec![Target::Site {
                    pattern: SitePattern::new("example.com"),
                }],
                exceptions: Vec::new(),
                block_during_breaks: false,
            })
            .expect("stores");
        ServiceEngine::new(
            store,
            Arc::new(SystemClock::new()),
            Arc::new(PipeEvents::default()),
        )
        .expect("starts")
    }

    #[test]
    fn a_request_waits_for_the_first_attempt_to_start_the_engine() {
        let sandbox = Sandbox::new("slot-waits");
        let slot = Arc::new(EngineSlot::default());
        let engine = Arc::new(engine_in(&sandbox.0.join("data")));
        let installer = {
            let slot = Arc::clone(&slot);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                slot.install(&engine);
            })
        };
        assert!(matches!(
            slot.handle(Request::GetState),
            Response::State { .. }
        ));
        installer.join().expect("installs");

        let slot = Arc::new(EngineSlot::default());
        let failer = {
            let slot = Arc::clone(&slot);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                slot.attempt_failed();
            })
        };
        let started = Instant::now();
        assert_eq!(slot.handle(Request::GetState), engine_down());
        assert!(
            started.elapsed() < FIRST_START_WAIT,
            "a failed attempt answers the waiting request at once"
        );
        failer.join().expect("fails");
    }

    /// What a [`StopGate`] told the Service Control Manager, in order.
    type Reports = Arc<Mutex<Vec<bool>>>;

    /// A gate whose uninstall guard is under `HKEY_CURRENT_USER\<subkey>`, and
    /// what it reports. While `broken` is set, reporting fails.
    fn gate(subkey: &str, broken: &Arc<AtomicBool>) -> (Arc<StopGate>, Reports) {
        let reports = Reports::default();
        let gate = StopGate::new(
            UninstallGuard::new(PolicyRoot::current_user(subkey).expect("no empty part")),
            {
                let (reports, broken) = (Arc::clone(&reports), Arc::clone(broken));
                move |strict| {
                    if broken.load(Ordering::SeqCst) {
                        return Err(windows_service::Error::LaunchArgumentsNotSupported);
                    }
                    reports.lock().expect("not poisoned").push(strict);
                    Ok(())
                }
            },
        );
        (Arc::new(gate), reports)
    }

    fn reported(reports: &Reports) -> Vec<bool> {
        reports.lock().expect("not poisoned").clone()
    }

    /// A subkey that nothing creates: no uninstall guard is there.
    const NO_GUARD: &str = r"Software\Keitora-test\t6-9-never-created";

    #[test]
    fn a_strict_start_is_answered_once_no_stop_is_accepted() {
        let sandbox = Sandbox::new("stop-gate");
        let broken = Arc::new(AtomicBool::new(true));
        // A NUL makes every registry call fail before it is made.
        let (stop_gate, reports) = gate("Software\0Keitora-test", &broken);
        assert!(
            stop_gate.strict_session_active(),
            "a guard that can't be read counts as a strict session"
        );
        stop_gate.update();
        broken.store(false, Ordering::SeqCst);
        assert!(
            reported(&reports).is_empty(),
            "test setup: the report failed"
        );
        stop_gate.update();
        stop_gate.update();
        assert_eq!(reported(&reports), [true], "tried again, then said once");

        let engine = Arc::new(engine_in(&sandbox.0.join("data")));
        let slot = Arc::new(EngineSlot::default());
        slot.install(&engine);
        let followers = Arc::new(Followers {
            guard: None,
            stop_gate: Some(Arc::clone(&stop_gate)),
        });
        followers.start(&engine);
        assert_eq!(reported(&reports), [true, false], "the engine knows better");
        let clock = Arc::new(SystemClock::new());
        let handler = ServiceHandler {
            engine: slot,
            extensions: Arc::new(Extensions::new(
                ExtensionSettings::default(),
                clock,
                Arc::new(PipeEvents::default()),
            )),
            followers,
        };
        let start = |lock| Request::StartSession {
            blocklist_id: "work".to_owned(),
            preset: PomodoroPreset::default(),
            lock,
        };
        assert_eq!(handler.handle(start(LockKind::None)), Response::Ok);
        assert_eq!(reported(&reports), [true, false], "it isn't strict");
        let stopped = handler.handle(Request::StopSession { text: None });
        assert_eq!(stopped, Response::Ok);
        assert_eq!(
            handler.handle(start(LockKind::UntilTimerEnds)),
            Response::Ok
        );
        assert!(stop_gate.strict_session_active());
        assert_eq!(reported(&reports), [true, false, true]);

        // Once the service says that it stops, nothing says otherwise.
        let (closed, reports) = gate(NO_GUARD, &broken);
        closed.close();
        closed.update();
        assert!(reported(&reports).is_empty());
    }

    /// The SID of a console's user in these tests.
    const CONSOLE_SID: &str = "S-1-5-21-1-2-3-1001";

    fn console() -> Owner {
        Owner::User {
            sid: CONSOLE_SID.to_owned(),
            session_id: 1,
        }
    }

    fn nobody(reason: Distrust) -> Result<OwnerTrust, String> {
        Ok(OwnerTrust::Nobody {
            reason: reason.to_string(),
        })
    }

    #[test]
    fn trusted_files_trust_any_starter() {
        for owner in [None, Some(Owner::InteractiveUser), Some(console())] {
            assert_eq!(owner_trust(Ok(()), owner.as_ref()), Ok(OwnerTrust::Any));
        }
    }

    #[test]
    fn untrusted_files_are_refused_in_service_mode_and_trust_only_the_console_user() {
        for reason in [
            Distrust::Owner,
            Distrust::NullDacl,
            Distrust::MalformedDacl,
            Distrust::UnknownAce,
            Distrust::WritableByOthers,
            Distrust::ReparsePoint,
            Distrust::LinkCount,
            Distrust::NotAFile,
        ] {
            let refused = owner_trust(Err(reason), Some(&Owner::InteractiveUser))
                .expect_err("the service doesn't use files a user could write");
            assert!(refused.contains("aren't trusted"), "{refused}");
            assert!(refused.contains(&reason.to_string()), "{refused}");
            assert_eq!(owner_trust(Err(reason), None), nobody(reason));
            assert_eq!(
                owner_trust(Err(reason), Some(&console())),
                Ok(OwnerTrust::Only {
                    sid: CONSOLE_SID.to_owned(),
                    reason: reason.to_string(),
                })
            );
        }
    }

    #[test]
    fn files_whose_security_cant_be_read_are_retried_in_service_mode() {
        let unreadable = Err(Distrust::Unreadable);
        let failure = owner_trust(unreadable, Some(&Owner::InteractiveUser))
            .expect_err("the service tries again");
        assert_eq!(refusal(Distrust::Unreadable), failure);
        assert!(failure.contains("couldn't check"), "{failure}");
        assert!(matches!(
            owner_trust(unreadable, Some(&console())),
            Ok(OwnerTrust::Only { .. })
        ));
        assert_eq!(owner_trust(unreadable, None), nobody(Distrust::Unreadable));
    }

    #[test]
    fn files_distrusted_before_the_store_opens_stay_distrusted() {
        // A planted hot journal is played back and replaced by opening, so
        // the check after opening may pass: the one before still counts.
        assert_eq!(
            either_distrusted(Err(Distrust::Owner), Ok(())),
            Err(Distrust::Owner)
        );
        assert_eq!(
            either_distrusted(Ok(()), Err(Distrust::ReparsePoint)),
            Err(Distrust::ReparsePoint)
        );
        // A definite reason wins over one that may not last.
        assert_eq!(
            either_distrusted(Err(Distrust::Unreadable), Err(Distrust::WritableByOthers)),
            Err(Distrust::WritableByOthers)
        );
        assert_eq!(
            either_distrusted(Err(Distrust::Unreadable), Ok(())),
            Err(Distrust::Unreadable)
        );
        assert_eq!(either_distrusted(Ok(()), Ok(())), Ok(()));
    }

    #[test]
    fn a_journal_planted_before_the_store_opens_is_never_opened_in_service_mode() {
        let sandbox = Sandbox::new("planted-journal");
        let data_dir = sandbox.0.join("data");
        std::fs::create_dir_all(&data_dir).expect("creates the folder");
        // A journal planted before the database exists: this test's user
        // owns it, or, elevated, may write it.
        let journal = data_dir.join("keitora.db-journal");
        std::fs::write(&journal, b"planted").expect("plants it");
        let refused = open_store(&data_dir, Some(&Owner::InteractiveUser))
            .map(drop)
            .expect_err("the store isn't opened");
        assert!(refused.contains("aren't trusted"), "{refused}");
        assert!(
            !refused.contains(&data_dir.display().to_string()),
            "no path is logged: {refused}"
        );
        assert!(
            !data_dir.join("keitora.db").exists(),
            "SQLite never created the database"
        );
        assert_eq!(std::fs::read(&journal).expect("reads"), b"planted");

        // Under --console the same files are opened, trusting only the
        // console's user.
        let (store, trust) = open_store(&data_dir, Some(&console())).expect("opens");
        drop(store);
        assert!(matches!(trust, OwnerTrust::Only { .. }), "{trust:?}");
    }

    #[test]
    fn an_engine_that_failed_to_start_is_started_and_restored_later() {
        let sandbox = Sandbox::new("restore-after-failure");
        let parent = sandbox.0.join("parent");
        let data_dir = parent.join("data");
        {
            let engine = engine_in(&data_dir);
            assert_eq!(
                engine.handle(Request::StartSession {
                    blocklist_id: "work".to_owned(),
                    preset: PomodoroPreset::default(),
                    lock: LockKind::UntilTimerEnds,
                }),
                Response::Ok
            );
        }
        // A file where the data folder's parent should be: the store can't
        // be opened until it is moved back.
        let aside = sandbox.0.join("aside");
        std::fs::rename(&parent, &aside).expect("moves the folder aside");
        std::fs::write(&parent, b"not a folder").expect("writes the file");

        let slot = Arc::new(EngineSlot::default());
        let (stop, receiver) = mpsc::channel();
        let (stop_gate, reports) = gate(NO_GUARD, &Arc::default());
        let reason = std::thread::scope(|scope| {
            let (slot, data_dir, stop_gate) = (&slot, &data_dir, &stop_gate);
            // The receiver moves: it can't be shared between threads.
            let runner = scope.spawn(move || {
                run_on(
                    &test_pipe("restore-after-failure"),
                    slot,
                    &receiver,
                    Some(data_dir),
                    None,
                    (&ExtensionSettings::default(), &SystemTools::default()),
                    Outside {
                        policies: None,
                        stop_gate: Some(stop_gate),
                    },
                )
            });
            // The first attempt fails: the request waits for it, then gets
            // the error.
            assert_eq!(slot.handle(Request::GetState), engine_down());
            std::fs::remove_file(&parent).expect("removes the file");
            std::fs::rename(&aside, &parent).expect("moves the folder back");

            let deadline = Instant::now() + Duration::from_secs(30);
            let restored = loop {
                match slot.handle(Request::GetState) {
                    Response::State { state } => break state,
                    response => {
                        assert_eq!(response, engine_down());
                        assert!(Instant::now() < deadline, "the engine never started");
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            };
            assert_eq!(
                reported(&reports),
                [false, true],
                "a stop is accepted without an engine, as no uninstall guard is there, and no \
                 longer by the time the restored session is served"
            );
            assert_eq!(restored.phase, Phase::Focus);
            assert_eq!(restored.blocklist_id.as_deref(), Some("work"));
            assert_eq!(
                slot.handle(Request::StopSession { text: None }),
                Response::Error {
                    error: ProtocolError::StrictSessionLocked {
                        reason: keitora_ipc::LockReason::UntilTimerEnds
                    }
                },
                "the restored session keeps its lock"
            );
            stop.send(StopReason::StdinClosed).expect("the loop runs");
            runner.join().expect("runs")
        });
        assert_eq!(reason, StopReason::StdinClosed);
    }
}
