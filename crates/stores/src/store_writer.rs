//! The thread the frame's debounced saves are written on, so a slow disk never
//! holds the window. Writes run in the order they were handed over; the store
//! that owns the document waits for the answer
//! ([`quantick_workspace::pending_write`]). The host owns the thread and clock.

use crate::StoreError;
use quantick_backpressure::worker::WorkerThreads;
use quantick_workspace::pending_write::WriteAnswer;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, channel, sync_channel};
use std::time::Instant;

type Job = Box<dyn FnOnce() + Send>;

/// One write per file, and two files.
const QUEUED_WRITES: usize = 2;

/// The way to the writer thread, which ends when this is dropped.
#[derive(Debug)]
pub struct StoreWriter {
    jobs: SyncSender<Job>,
    now: fn() -> Instant,
}

impl StoreWriter {
    /// Start the writer on `T`; `None` when the host refuses the thread, and
    /// the stores then write in the frame.
    #[must_use]
    pub fn start<T: WorkerThreads>() -> Option<Self> {
        let (jobs, inbox) = sync_channel::<Job>(QUEUED_WRITES);
        let body = move || inbox.iter().for_each(|job| job());
        T::try_start("quantick-store-writer", Box::new(body)).ok()?;
        Some(Self { jobs, now: T::now })
    }

    /// Hand `document` over to be saved at `path`. A write the thread cannot
    /// take is made here instead, so it is never dropped.
    pub(crate) fn write<D: Send + 'static>(
        &self,
        path: &Path,
        document: D,
        save: fn(&Path, &D) -> Result<(), StoreError>,
    ) -> Receiver<WriteAnswer<D>> {
        let (answer, landed) = channel();
        let (path, now) = (path.to_owned(), self.now);
        let job: Job = Box::new(move || {
            let started = now();
            let written = save(&path, &document).is_ok();
            if written {
                let ms = now().duration_since(started).as_secs_f64() * 1000.0;
                let bytes = std::fs::metadata(&path).map_or(0, |file| file.len());
                tracing::info!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "STORE_WRITTEN",
                    path = %path.display(),
                    bytes,
                    ms,
                    "store written beside the frame"
                );
            }
            // The asker is gone only when the whole store is.
            let _ = answer.send(written.then_some(document));
        });
        if let Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) =
            self.jobs.try_send(job)
        {
            job();
        }
        landed
    }
}

#[cfg(test)]
#[path = "store_writer_tests.rs"]
mod store_writer_tests;
