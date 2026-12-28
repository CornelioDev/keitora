// SPDX-License-Identifier: MIT OR Apache-2.0

//! The uninstall guard (T-5.5, ADR-0036): a registry value that tells the MSI
//! that a strict session is active, so that it refuses to uninstall, repair,
//! change or upgrade Keitora until the session ends. The MSI looks for it
//! twice: before anything else, and again right before it stops the service,
//! with `keitora-service --check-uninstall` ([`crate::setup`], ADR-0037).
//!
//! While a strict (`UntilTimerEnds`) session is active, breaks included,
//! `<root>\`[`GUARD_KEY`] has the `REG_DWORD` [`GUARD_VALUE`], set to 1;
//! otherwise it doesn't exist. The root is the browser policies' own
//! ([`PolicyRoot`]): `HKEY_LOCAL_MACHINE` for the installed service, which
//! only administrators and `SYSTEM` can write.
//!
//! The service sets it before it answers the start, and before it serves a
//! restored session, and removes it once the session ends ([`crate::runtime`]).
//! It stays while the service is stopped, as the stored session does, and
//! while the service can't read its stored session, which may be a strict one.
//!
//! No client chooses any of this: only the engine's session decides.

use std::sync::{Mutex, PoisonError};

use keitora_sys::registry::Access;

use crate::engine::ServiceEngine;
use crate::error_chain;
use crate::policies::{KEITORA_KEY, PolicyError, PolicyRoot, dword};
use crate::runtime::TICK_INTERVAL;

/// The key, under the root, that has the value. `installer/keitora.wxs` names
/// it too.
pub const GUARD_KEY: &str = KEITORA_KEY;

/// The value's name. `installer/keitora.wxs` names it too.
pub const GUARD_VALUE: &str = "StrictSessionActive";

/// The uninstall guard on one root (see the [module documentation](self)).
#[derive(Debug)]
pub struct UninstallGuard {
    /// Where it writes.
    root: PolicyRoot,
}

impl UninstallGuard {
    /// The guard under `root`. Creating it writes nothing.
    #[must_use]
    pub fn new(root: PolicyRoot) -> Self {
        Self { root }
    }

    /// Sets the value if `strict_session_active`, and removes it otherwise.
    /// Doing it again changes nothing. Nothing else in the key is touched.
    ///
    /// # Errors
    ///
    /// [`PolicyError::Registry`] if the value couldn't be set or removed.
    pub fn publish(&self, strict_session_active: bool) -> Result<(), PolicyError> {
        let failed = |action, source| PolicyError::Registry {
            action,
            key: format!(r"{GUARD_KEY}\{GUARD_VALUE}"),
            source,
        };
        if strict_session_active {
            self.root
                .create(GUARD_KEY)?
                .set(GUARD_VALUE, &dword(1))
                .map_err(|source| failed("set", source))
        } else if let Some(key) = self.root.open(GUARD_KEY, Access::ReadWrite)? {
            key.delete_value(GUARD_VALUE)
                .map(|_existed| ())
                .map_err(|source| failed("delete", source))
        } else {
            Ok(())
        }
    }

    /// Whether the value is there, whatever it holds, as the MSI sees it.
    ///
    /// # Errors
    ///
    /// [`PolicyError::Registry`] if it can't tell. Take that for a value that
    /// is there.
    pub fn is_published(&self) -> Result<bool, PolicyError> {
        let Some(key) = self.root.open(GUARD_KEY, Access::Read)? else {
            return Ok(false);
        };
        key.query(GUARD_VALUE)
            .map(|value| value.is_some())
            .map_err(|source| PolicyError::Registry {
                action: "read",
                key: format!(r"{GUARD_KEY}\{GUARD_VALUE}"),
                source,
            })
    }
}

/// Keeps the [`UninstallGuard`] in step with the engine's session, from the
/// main loop and from the threads that answer clients.
#[derive(Debug)]
pub(crate) struct GuardKeeper {
    /// The guard.
    guard: UninstallGuard,
    /// How the last write went. Its lock is held while the session is read
    /// and the value written, so that a thread that read an older session
    /// never writes last. The engine's lock is never taken under it, nor
    /// held when it is taken.
    last: Mutex<Option<Attempt>>,
}

/// An attempt to publish the guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attempt {
    /// Whether it was to set the value, rather than remove it.
    strict: bool,
    /// Whether it worked.
    done: bool,
}

impl GuardKeeper {
    /// The keeper of the guard under `root`. It writes nothing until told
    /// about a session, so what an earlier run left stays until then.
    pub(crate) fn new(root: PolicyRoot) -> Self {
        Self {
            guard: UninstallGuard::new(root),
            last: Mutex::new(None),
        }
    }

    /// Publishes whether `engine`'s session is an active strict one, unless
    /// that is already published. It reads the session as last published for
    /// enforcement, without the engine's lock.
    pub(crate) fn follow(&self, engine: &ServiceEngine) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        let strict = engine.enforcement().strict_session_at(engine.clock());
        *last = Some(self.attempt(*last, strict));
    }

    /// Publishes `strict` unless the attempt before, `last`, already did.
    /// Only the first failure of a row is logged as a warning.
    fn attempt(&self, last: Option<Attempt>, strict: bool) -> Attempt {
        let before = last.filter(|attempt| attempt.strict == strict);
        if let Some(attempt) = before
            && attempt.done
        {
            return attempt;
        }
        let what = if strict {
            "tell the uninstaller to refuse during the strict session"
        } else {
            "tell the uninstaller that no strict session is active"
        };
        let done = match self.guard.publish(strict) {
            Ok(()) => {
                if before.is_some() {
                    tracing::info!("could {what} now");
                } else {
                    tracing::debug!("could {what}");
                }
                true
            }
            Err(error) if before.is_none() => {
                tracing::warn!(
                    "couldn't {what}, trying again every {} s: {}",
                    TICK_INTERVAL.as_secs(),
                    error_chain(&error)
                );
                false
            }
            Err(error) => {
                tracing::debug!("still couldn't {what}: {}", error_chain(&error));
                false
            }
        };
        Attempt { strict, done }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_is_tried_again_and_a_done_one_is_not() {
        // A NUL makes every registry call fail before it is made, so this
        // test writes nothing.
        let root = PolicyRoot::current_user("Software\0Keitora-test").expect("no empty part");
        let keeper = GuardKeeper::new(root);
        for strict in [true, false] {
            let failed = Attempt {
                strict,
                done: false,
            };
            assert_eq!(keeper.attempt(None, strict), failed);
            assert_eq!(keeper.attempt(Some(failed), strict), failed);
            let done = Attempt { strict, done: true };
            assert_eq!(keeper.attempt(Some(done), strict), done, "nothing to do");
            assert_eq!(
                keeper.attempt(Some(done), !strict),
                Attempt {
                    strict: !strict,
                    done: false
                },
                "a change is written at once"
            );
        }
    }
}
