// SPDX-License-Identifier: MIT OR Apache-2.0

//! Recording blocks off the enforcement path: the monitor's thread puts
//! each block on a bounded queue without waiting, and a thread of its own
//! records it in the store and publishes it, which may wait on the engine's
//! lock and SQLite (ADR-0017, ADR-0018).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

use crate::engine::ServiceEngine;
use crate::store::{BlockEvent, TargetKind};

/// How many blocks can wait to be recorded. Beyond it, new ones are
/// dropped and counted, so that the monitor never waits; a store held for
/// SQLite's whole busy timeout (5 s) fills it only if more than 200 blocks a
/// second are made meanwhile.
pub(super) const QUEUE_LEN: usize = 1024;

/// One ended process, waiting to be recorded.
#[derive(Debug)]
pub(super) struct BlockRecord {
    /// When it was ended, by the service's clock.
    pub(super) at: SystemTime,
    /// The name of the app target that blocked it.
    pub(super) target: String,
}

/// The monitor's end of the queue.
#[derive(Debug)]
pub(super) struct RecordSender {
    /// The queue.
    queue: SyncSender<BlockRecord>,
    /// Blocks dropped since the recorder last reported them.
    dropped: Arc<AtomicU64>,
}

impl RecordSender {
    /// Queues `record` without waiting; if the queue is full, or the
    /// recorder is gone, the record is dropped and counted.
    pub(super) fn send(&self, record: BlockRecord) {
        if self.queue.try_send(record).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The thread that records blocks.
#[derive(Debug)]
pub(super) struct Recorder {
    /// The thread.
    thread: JoinHandle<()>,
    /// Set when the monitor stops: what is still queued is dropped, so that
    /// stopping waits for one write at most.
    stopping: Arc<AtomicBool>,
}

/// Starts the recorder thread for `engine`, and returns the monitor's end of
/// its queue and the thread.
///
/// # Errors
///
/// The error of spawning the thread.
pub(super) fn start(engine: Arc<ServiceEngine>) -> std::io::Result<(RecordSender, Recorder)> {
    let (queue, records) = mpsc::sync_channel(QUEUE_LEN);
    let dropped = Arc::new(AtomicU64::new(0));
    let stopping = Arc::new(AtomicBool::new(false));
    let thread = {
        let dropped = Arc::clone(&dropped);
        let stopping = Arc::clone(&stopping);
        thread::Builder::new()
            .name("block recorder".to_owned())
            .spawn(move || record_until_closed(&engine, &records, &dropped, &stopping))?
    };
    Ok((
        RecordSender { queue, dropped },
        Recorder { thread, stopping },
    ))
}

impl Recorder {
    /// Stops the thread once every sender is gone, dropping what is still
    /// queued, and waits for it. The monitor's thread must have ended
    /// first, as it holds the sender.
    pub(super) fn shutdown(self) {
        self.stopping.store(true, Ordering::SeqCst);
        if self.thread.join().is_err() {
            tracing::error!("the block recorder's thread panicked");
        }
    }
}

/// Records each block of `records` until the queue is closed. A panic while
/// recording one is logged, and the next one is recorded as usual.
fn record_until_closed(
    engine: &ServiceEngine,
    records: &Receiver<BlockRecord>,
    dropped: &AtomicU64,
    stopping: &AtomicBool,
) {
    let mut not_recorded: u64 = 0;
    while let Ok(record) = records.recv() {
        if stopping.load(Ordering::SeqCst) {
            not_recorded = not_recorded.saturating_add(1);
            continue;
        }
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            tracing::warn!(
                count = lost,
                "blocks were made faster than they could be recorded; some weren't recorded"
            );
        }
        let event = BlockEvent {
            at: record.at,
            kind: TargetKind::App,
            target: record.target,
        };
        if catch_unwind(AssertUnwindSafe(|| engine.record_block(&event))).is_err() {
            tracing::error!("recording a block panicked; the next one is recorded as usual");
        }
    }
    let lost = not_recorded.saturating_add(dropped.swap(0, Ordering::Relaxed));
    if lost > 0 {
        tracing::debug!(
            count = lost,
            "blocks left unrecorded as the monitor stopped"
        );
    }
}
