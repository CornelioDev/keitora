// SPDX-License-Identifier: MIT OR Apache-2.0

//! Recording blocks off the enforcement path: the monitor's thread puts
//! each block on a bounded queue without waiting, and a thread of its own
//! records what is queued in the store and publishes it, which may wait on
//! the engine's lock and SQLite (ADR-0017, ADR-0018). It records up to
//! [`BATCH_LEN`] blocks at a time, in one transaction under one hold of the
//! engine's lock, so that a program relaunched in a loop costs one flushed
//! commit per batch, not per block, and leaves the lock to clients between
//! batches.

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

/// The most blocks recorded in one transaction.
pub(super) const BATCH_LEN: usize = 64;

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
        if !self.stop() {
            tracing::error!("the block recorder's thread panicked");
        }
    }

    /// Like [`Recorder::shutdown`], without logging: returns whether the
    /// thread ended without a panic.
    pub(super) fn stop(self) -> bool {
        self.stopping.store(true, Ordering::SeqCst);
        self.thread.join().is_ok()
    }
}

/// Records the blocks of `records`, in batches of what is queued, until
/// the queue is closed. A panic while recording a batch is logged, and the
/// next one is recorded as usual.
fn record_until_closed(
    engine: &ServiceEngine,
    records: &Receiver<BlockRecord>,
    dropped: &AtomicU64,
    stopping: &AtomicBool,
) {
    let mut not_recorded: u64 = 0;
    let mut batch = Vec::with_capacity(BATCH_LEN);
    while let Ok(first) = records.recv() {
        batch.clear();
        batch.push(first);
        while batch.len() < BATCH_LEN
            && let Ok(next) = records.try_recv()
        {
            batch.push(next);
        }
        if stopping.load(Ordering::SeqCst) {
            let count = u64::try_from(batch.len()).unwrap_or(u64::MAX);
            not_recorded = not_recorded.saturating_add(count);
            continue;
        }
        let lost = dropped.swap(0, Ordering::Relaxed);
        if lost > 0 {
            tracing::warn!(
                count = lost,
                "blocks were made faster than they could be recorded; some weren't recorded"
            );
        }
        let events: Vec<BlockEvent> = batch
            .drain(..)
            .map(|record| BlockEvent {
                at: record.at,
                kind: TargetKind::App,
                target: record.target,
            })
            .collect();
        if catch_unwind(AssertUnwindSafe(|| engine.record_blocks(&events))).is_err() {
            tracing::error!("recording blocks panicked; the next ones are recorded as usual");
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant, UNIX_EPOCH};

    use keitora_ipc::{PageRequest, Request, Response};

    use super::super::testing;
    use super::*;
    use crate::pipe::RequestHandler as _;
    use crate::store::DB_FILE_NAME;

    fn record(n: usize) -> BlockRecord {
        BlockRecord {
            at: UNIX_EPOCH,
            target: format!("zq-{n}"),
        }
    }

    fn stored(engine: &ServiceEngine) -> usize {
        match engine.handle(Request::GetBlockEvents {
            page: PageRequest::new(0, 100).expect("a valid page"),
        }) {
            Response::BlockEvents { items, .. } => items.len(),
            other => panic!("unexpected response: {other:?}"),
        }
    }

    #[test]
    fn a_full_queue_drops_and_counts_and_stopping_waits_for_one_write_at_most() {
        let dir = testing::sandbox("recorder-full-queue");
        let engine = testing::engine(&dir, &[]);
        // Another connection holds the write lock: each write waits for
        // SQLite's busy timeout (5 s), then fails.
        let lock = rusqlite::Connection::open(dir.join("data").join(DB_FILE_NAME))
            .expect("opens the file directly");
        lock.execute_batch("BEGIN IMMEDIATE")
            .expect("takes the lock");

        let (sender, recorder) = start(Arc::clone(&engine)).expect("starts");
        // The recorder reports the dropped count and resets it to 0 right
        // before each write. So, with one drop counted as if from earlier,
        // the count going back to 0 shows that the recorder has taken the
        // first block off the queue and is writing it; it takes no more
        // until that write gives up, 5 s later. Reading the count without
        // waiting for this would race with that reset.
        sender.dropped.store(1, Ordering::Relaxed);
        sender.send(record(0));
        let waiting = Instant::now();
        while sender.dropped.load(Ordering::Relaxed) != 0 {
            assert!(
                waiting.elapsed() < Duration::from_secs(5),
                "the recorder never took the first block"
            );
            std::thread::sleep(Duration::from_millis(1));
        }

        let extra = 100;
        let sending = Instant::now();
        for n in 1..=QUEUE_LEN + extra {
            sender.send(record(n));
        }
        assert!(
            sending.elapsed() < Duration::from_secs(1),
            "sending never waits for the store: {:?}",
            sending.elapsed()
        );
        // The queue took QUEUE_LEN blocks while the recorder's write
        // waited; every one beyond them was dropped and counted.
        assert_eq!(
            sender.dropped.load(Ordering::Relaxed),
            u64::try_from(extra).expect("small")
        );

        // The monitor's thread ends first, with the sender.
        drop(sender);
        let stopping = Instant::now();
        recorder.shutdown();
        // 16 batches were still queued: writing them would take 5 s each.
        // Only the write in progress is waited for.
        assert!(
            stopping.elapsed() < Duration::from_secs(9),
            "stopping waited for more than one write: {:?}",
            stopping.elapsed()
        );
        lock.execute_batch("ROLLBACK").expect("releases the lock");
        assert_eq!(
            stored(&engine),
            0,
            "what was queued was dropped, not stored"
        );
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queued_blocks_are_stored_in_batches_once_the_store_is_free() {
        let dir = testing::sandbox("recorder-batches");
        let engine = testing::engine(&dir, &[]);
        let (sender, recorder) = start(Arc::clone(&engine)).expect("starts");
        for n in 0..70 {
            sender.send(record(n));
        }
        let waiting = Instant::now();
        while stored(&engine) < 70 && waiting.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(stored(&engine), 70);
        assert_eq!(sender.dropped.load(Ordering::Relaxed), 0);
        drop(sender);
        recorder.shutdown();
        drop(engine);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
