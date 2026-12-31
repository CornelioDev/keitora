// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an acceptance test sees of a `ServiceEngine` run in the test's own
//! process besides its answers: the events it publishes and what it logs.
//!
//! An integration test of this package includes it with
//!
//! ```text
//! #[path = "acceptance_fixtures/engine_watch.rs"]
//! mod engine_watch;
//! ```
//!
//! right after `#![cfg(test)]`. It is under `tests/acceptance_fixtures/`,
//! so it is an acceptance test (`**/tests/acceptance*`): only the QA
//! engineer changes it, in a `test(` commit of its own. It was part of
//! `acceptance_t6_18.rs` until T-6.17 needed it too.

use std::io;
use std::sync::{Mutex, Once, PoisonError};

use keitora_ipc::Event;
use keitora_service::engine::EventSink;

/// Everything this test binary logged, at every level, by any thread. The
/// tests look only for names of their own, so they can share it.
static LOGS: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Writes to [`LOGS`].
struct LogWriter;

impl io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        LOGS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Sends every record of this binary to [`logs`]; a test calls it before it
/// creates its first engine.
pub(crate) fn keep_logs() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(|| LogWriter)
            .init();
    });
}

/// What this binary logged since [`keep_logs`].
pub(crate) fn logs() -> String {
    let logs = LOGS.lock().unwrap_or_else(PoisonError::into_inner);
    String::from_utf8_lossy(&logs).into_owned()
}

/// Keeps the events the engine publishes.
#[derive(Debug, Default)]
pub(crate) struct Published(Mutex<Vec<Event>>);

impl Published {
    /// How many events were published and not taken.
    pub(crate) fn count(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// The events published since the last call, in order.
    pub(crate) fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl EventSink for Published {
    fn publish(&self, event: Event) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}
