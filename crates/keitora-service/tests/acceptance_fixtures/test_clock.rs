// SPDX-License-Identifier: MIT OR Apache-2.0

//! A clock an acceptance test moves by hand, for a `ServiceEngine` run in
//! the test's own process. It is the only place a test file that includes
//! it names `FakeClock`, which the crate's `clippy.toml` bans outside tests:
//! the service itself only ever uses `SystemClock`.
//!
//! An integration test of this package includes it with
//!
//! ```text
//! #[path = "acceptance_fixtures/test_clock.rs"]
//! mod test_clock;
//! ```
//!
//! right after `#![cfg(test)]`. It is under `tests/acceptance_fixtures/`,
//! so it is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it, in a `test(` commit of its own. Earlier files keep
//! their own copy of the same few lines (T-2.5, T-2.6, T-2.7); later ones
//! include this instead.

#![expect(
    clippy::disallowed_types,
    reason = "a test needs a clock it moves by hand; production code never uses FakeClock"
)]

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use keitora_core::clock::{Clock, FakeClock, MonotonicInstant};

/// A clock the test moves by hand. Clones share the same time.
#[derive(Debug, Clone)]
pub(crate) struct TestClock(FakeClock);

impl TestClock {
    /// A clock whose wall reading is `wall` and whose monotonic reading is
    /// at its origin.
    pub(crate) fn new(wall: SystemTime) -> Self {
        Self(FakeClock::new(wall))
    }

    /// Lets `by` pass, on both readings.
    pub(crate) fn advance(&self, by: Duration) {
        self.0.advance(by).expect("the test clock advances");
    }

    /// A handle on this clock's time, for the engine.
    pub(crate) fn shared(&self) -> Arc<dyn Clock + Send + Sync> {
        Arc::new(self.0.clone())
    }
}

impl Clock for TestClock {
    fn monotonic(&self) -> MonotonicInstant {
        self.0.monotonic()
    }

    fn wall(&self) -> SystemTime {
        self.0.wall()
    }
}
