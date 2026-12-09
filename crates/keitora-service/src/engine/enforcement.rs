// SPDX-License-Identifier: MIT OR Apache-2.0

//! What the engine publishes for enforcement: an immutable [`Enforcement`],
//! replaced as a whole whenever what must be blocked changes, and read
//! without the engine's lock (ADR-0017, ADR-0018).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keitora_core::model::Blocklist;

/// What must be blocked right now: the blocklist of the session, while
/// blocking applies, or nothing.
///
/// Blocking applies while a session is in focus, paused or not, and in a
/// break when its blocklist sets `block_during_breaks`
/// (`docs/architecture.md`, "Session lifecycle"). Pausing never lifts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Enforcement {
    /// The blocklist to enforce; `None` when nothing is blocked.
    blocklist: Option<Arc<Blocklist>>,
}

impl Enforcement {
    /// Enforces `blocklist`, or nothing.
    pub(crate) fn new(blocklist: Option<Arc<Blocklist>>) -> Self {
        Self { blocklist }
    }

    /// The blocklist to enforce, or `None` when nothing is blocked.
    #[must_use]
    pub fn blocklist(&self) -> Option<&Blocklist> {
        self.blocklist.as_deref()
    }

    /// Whether `self` and `other` enforce the very same blocklist, or both
    /// nothing. A blocklist replaced by an edit is a new one, even with the
    /// same content.
    fn same_as(&self, other: &Self) -> bool {
        match (&self.blocklist, &other.blocklist) {
            (None, None) => true,
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        }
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

    /// Publishes `next` unless it enforces the same as the latest copy, so
    /// that readers can tell a change by comparing pointers.
    pub(crate) fn publish(&self, next: Enforcement) {
        let next = Arc::new(next);
        let previous = {
            let mut current = self.lock();
            if current.same_as(&next) {
                return;
            }
            std::mem::replace(&mut *current, next)
        };
        // Dropped outside the lock: it may free a whole blocklist.
        drop(previous);
    }
}
