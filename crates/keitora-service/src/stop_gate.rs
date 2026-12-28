// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether the Service Control Manager (SCM) may stop the service (#298,
//! ADR-0037): not while a strict session is active, breaks included.
//!
//! The service tells the SCM which requests it accepts, and the SCM then
//! refuses the others itself (error 1052). [`StopGate`] keeps that up to date.
//! A request that slips through before the SCM knows is refused by the
//! service's handler, which asks [`StopGate::strict_session_active`] each time.
//!
//! No client chooses any of this: only the engine's session decides.

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use crate::engine::ServiceEngine;
use crate::error_chain;
use crate::uninstall_guard::UninstallGuard;

/// Tells the SCM whether a strict session is active, and so whether a stop is
/// accepted.
type Report = Box<dyn Fn(bool) -> windows_service::Result<()> + Send + Sync>;

/// See the [module documentation](self).
pub(crate) struct StopGate {
    /// What says so until the engine exists.
    guard: UninstallGuard,
    /// The engine, once it exists. Weak, as the SCM's handler outlives it.
    engine: OnceLock<Weak<ServiceEngine>>,
    /// Tells the SCM.
    report: Report,
    /// What the SCM was last told. Its lock is held while the session is read
    /// and the SCM told, so that a thread that read an older session never
    /// tells it last. The handler never takes it, so the SCM never waits for
    /// it, and neither the engine's lock nor the guard keeper's is taken under
    /// it or held when it is taken.
    told: Mutex<Told>,
}

/// What the SCM was last told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// Nothing yet.
    Nothing,
    /// Whether a strict session is active.
    Strict(bool),
    /// The last attempt failed.
    Failed,
    /// That the service stops: nothing more is said.
    Stopping,
}

impl StopGate {
    /// The gate of a service whose uninstall guard is `guard`. It tells the SCM
    /// nothing until [`StopGate::update`].
    pub(crate) fn new(
        guard: UninstallGuard,
        report: impl Fn(bool) -> windows_service::Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            guard,
            engine: OnceLock::new(),
            report: Box::new(report),
            told: Mutex::new(Told::Nothing),
        }
    }

    /// Asks `engine` from now on whether a strict session is active.
    pub(crate) fn engine_started(&self, engine: &Arc<ServiceEngine>) {
        // The service creates one engine; were there another, the first stands.
        let _ = self.engine.set(Arc::downgrade(engine));
    }

    /// Whether a strict session is active now. It takes neither the engine's
    /// lock nor this gate's.
    ///
    /// Until the engine exists, the uninstall guard that an earlier run
    /// published says so: the stored session may be a strict one that can't be
    /// read yet, but a service that never had one stays stoppable even if its
    /// store is broken. A guard that can't be read counts as a strict session.
    pub(crate) fn strict_session_active(&self) -> bool {
        match self.engine.get().and_then(Weak::upgrade) {
            Some(engine) => engine.enforcement().strict_session_at(engine.clock()),
            None => self.guard.is_published().unwrap_or(true),
        }
    }

    /// Tells the SCM whether a stop is accepted, if that changed since it was
    /// last told or the last attempt failed. Only the first failure of a row is
    /// logged as a warning.
    pub(crate) fn update(&self) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let strict = self.strict_session_active();
        if matches!(*told, Told::Stopping) || *told == Told::Strict(strict) {
            return;
        }
        *told = match (self.report)(strict) {
            Ok(()) => Told::Strict(strict),
            Err(error) => {
                if *told != Told::Failed {
                    tracing::warn!(
                        "couldn't tell the Service Control Manager whether the service can be \
                         stopped, trying again: {}",
                        error_chain(&error)
                    );
                }
                Told::Failed
            }
        };
    }

    /// Tells the SCM nothing more: the service is about to say that it stopped,
    /// and a client's request still in progress mustn't say otherwise after it.
    pub(crate) fn close(&self) {
        *self.told.lock().unwrap_or_else(PoisonError::into_inner) = Told::Stopping;
    }
}

impl fmt::Debug for StopGate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StopGate")
            .field("told", &self.told)
            .finish_non_exhaustive()
    }
}
