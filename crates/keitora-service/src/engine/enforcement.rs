// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the engine publishes for enforcement: an immutable [`Enforcement`],
//! replaced as a whole whenever the session changes, and read without the
//! engine's lock (ADR-0017, ADR-0018).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keitora_core::clock::Clock;
use keitora_core::engine::{Engine, Phase};
use keitora_core::model::{Blocklist, Target};

use crate::pipe::ClientIdentity;

/// The session as enforcement needs it: a copy of the core engine, whose
/// schedule tells focus from break at any instant of the service's clock;
/// the session's blocklist; who started the session; and whether it also
/// ends the system tools (T-5.6).
///
/// It changes only when the session does (a start, a pause, a resume, a
/// skipped break, a stop or an end, or an edit of an unlocked session's
/// blocklist), never at a phase boundary: the reader computes the phase
/// itself from the clock, so a phase change reaches it without waiting for
/// a tick, the engine's lock or the store.
#[derive(Debug, Clone, Default)]
pub struct Enforcement {
    /// The session, if any.
    session: Option<Enforced>,
    /// The core engine of a strict session, as its last change left it. Kept
    /// apart from `session`, as a strict session whose starter isn't known
    /// enforces nothing but is still strict.
    strict: Option<Engine>,
}

/// A session to enforce.
#[derive(Debug, Clone)]
struct Enforced {
    /// The core engine as the session's last change left it.
    engine: Engine,
    /// The session's blocklist; `None` once it was deleted.
    blocklist: Option<Arc<Blocklist>>,
    /// Who started the session: only their processes are ended.
    owner: ClientIdentity,
    /// Whether the session captured the system tools setting on.
    block_system_tools: bool,
}

/// What is blocked at one instant: a blocklist, on the processes of one
/// owner.
#[derive(Debug, Clone, Copy)]
pub struct Blocking<'a> {
    /// The blocklist.
    blocklist: &'a Arc<Blocklist>,
    /// Who started the session.
    owner: &'a ClientIdentity,
}

impl Blocking<'_> {
    /// The blocklist to enforce.
    #[must_use]
    pub fn blocklist(&self) -> &Arc<Blocklist> {
        self.blocklist
    }

    /// Who started the session, as the pipe identified them: only
    /// processes of their SID may be ended (`monitor::Owner` says in which
    /// Windows sessions).
    #[must_use]
    pub fn owner(&self) -> &ClientIdentity {
        self.owner
    }
}

impl Enforcement {
    /// Enforces nothing.
    pub(crate) fn idle() -> Self {
        Self::default()
    }

    /// Enforces the session of `engine`, with `blocklist`, for `owner`,
    /// and the system tools too if `block_system_tools` and the session is
    /// strict.
    pub(crate) fn session(
        engine: Engine,
        blocklist: Option<Arc<Blocklist>>,
        owner: ClientIdentity,
        block_system_tools: bool,
    ) -> Self {
        Self {
            session: Some(Enforced {
                engine,
                blocklist,
                owner,
                block_system_tools,
            }),
            strict: None,
        }
    }

    /// The same, for a strict session if `strict` is its core engine.
    pub(crate) fn with_strict(self, strict: Option<Engine>) -> Self {
        Self { strict, ..self }
    }

    /// Whether a strict (`UntilTimerEnds`) session is active at the instant
    /// `clock` reads now, in focus or in a break, whoever started it.
    ///
    /// While it is, the uninstaller is told so ([`crate::uninstall_guard`],
    /// T-5.5). Like [`Enforcement::blocking_at`], it is false once the
    /// schedule has run out, even before a tick records the end.
    #[must_use]
    pub fn strict_session_at(&self, clock: &(dyn Clock + Send + Sync)) -> bool {
        // `can_stop` refuses exactly while a strict session's schedule runs.
        self.strict
            .as_ref()
            .is_some_and(|engine| engine.can_stop(clock).is_err())
    }

    /// Who started the session, if there is one. Only their processes may
    /// be ended.
    pub(crate) fn owner(&self) -> Option<&ClientIdentity> {
        self.session.as_ref().map(|session| &session.owner)
    }

    /// Whether Task Manager and the service management tools are to be
    /// ended at the instant `clock` reads now (T-5.6).
    ///
    /// True while a strict (`UntilTimerEnds`) session is active, in focus or
    /// in a break, whatever its blocklist holds or its
    /// `block_during_breaks` says, if it captured the setting on when it
    /// started. Like [`Enforcement::blocking_at`], it is false once the
    /// schedule has run out, even before a tick records the end.
    #[must_use]
    pub fn blocks_system_tools_at(&self, clock: &(dyn Clock + Send + Sync)) -> bool {
        self.session.as_ref().is_some_and(|session| {
            // `can_stop` refuses exactly while a strict session's schedule
            // runs.
            session.block_system_tools && session.engine.can_stop(clock).is_err()
        })
    }

    /// What is blocked at the instant `clock` reads now, or `None`.
    ///
    /// Blocking applies while the session is in focus, paused or not, and
    /// in a break when its blocklist sets `block_during_breaks`
    /// (`docs/architecture.md`, "Session lifecycle"); never once its
    /// schedule has run out, even before a tick records the end. Pausing
    /// never lifts it.
    #[must_use]
    pub fn blocking_at(&self, clock: &(dyn Clock + Send + Sync)) -> Option<Blocking<'_>> {
        let session = self.session.as_ref()?;
        let blocklist = session.blocklist.as_ref()?;
        let applies = match session.engine.status(clock).phase() {
            Phase::Focus => true,
            Phase::ShortBreak | Phase::LongBreak => blocklist.block_during_breaks,
            Phase::Idle => false,
        };
        applies.then_some(Blocking {
            blocklist,
            owner: &session.owner,
        })
    }

    /// Whether a session runs at the instant `clock` reads now, in focus or
    /// in a break, paused or not, and its blocklist has a website target.
    ///
    /// While it does, the service holds its browser policies (T-5.1),
    /// breaks included whatever `block_during_breaks` says, so that a break
    /// never lifts them only to set them again minutes later. Like
    /// [`Enforcement::blocking_at`], it is false once the schedule has run
    /// out, even before a tick records the end.
    #[must_use]
    pub fn session_has_a_website_at(&self, clock: &(dyn Clock + Send + Sync)) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let Some(blocklist) = session.blocklist.as_ref() else {
            return false;
        };
        session.engine.status(clock).phase() != Phase::Idle
            && blocklist
                .targets
                .iter()
                .any(|target| matches!(target, Target::Site { .. }))
    }
}

/// The published [`Enforcement`], behind a lock of its own that is only
/// ever held to clone or swap an `Arc`: no I/O, no logging, no other lock
/// taken while holding it. So a reader never waits on the engine's lock,
/// the store or the logs.
#[derive(Debug, Default)]
pub(crate) struct Published {
    /// The latest copy.
    current: Mutex<Arc<Enforcement>>,
}

impl Published {
    /// The lock. Nothing can panic while it is held, but should it be
    /// poisoned, the `Arc` inside is still whole.
    fn lock(&self) -> MutexGuard<'_, Arc<Enforcement>> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The latest copy.
    pub(crate) fn get(&self) -> Arc<Enforcement> {
        Arc::clone(&self.lock())
    }

    /// Publishes `next` in place of the latest copy. The engine calls it
    /// only when the session changes, so a reader can tell a change by
    /// comparing pointers.
    pub(crate) fn publish(&self, next: Enforcement) {
        let next = Arc::new(next);
        let previous = std::mem::replace(&mut *self.lock(), next);
        // Dropped outside the lock: it may free a whole blocklist.
        drop(previous);
    }
}
