//! The thread a pane's large tape reconciliations run on, started on its
//! host's threads ([`WorkerThreads`]): latest wins, a rebuild queued behind
//! another is newer.

use std::marker::PhantomData;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use quantick_backpressure::worker::WorkerThreads;

use crate::projection::{RunnerStopped, TapeDotMemory, TapeRebuild, TapeRebuildRunner};

type Channels = (Sender<(u64, TapeRebuild)>, Receiver<(u64, TapeDotMemory)>);

/// The pane's rebuild thread, started on `T` by the first reconciliation too
/// large for a frame.
pub struct RebuildThread<T> {
    channels: Option<Channels>,
    host: PhantomData<fn() -> T>,
}

impl<T> Default for RebuildThread<T> {
    fn default() -> Self {
        Self {
            channels: None,
            host: PhantomData,
        }
    }
}

impl<T> std::fmt::Debug for RebuildThread<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RebuildThread")
            .field("running", &self.channels.is_some())
            .finish()
    }
}

impl<T: WorkerThreads> TapeRebuildRunner for RebuildThread<T> {
    fn start(&mut self, generation: u64, rebuild: TapeRebuild) -> Result<(), Box<TapeRebuild>> {
        let (jobs, _) = self.channels.get_or_insert_with(start::<T>);
        jobs.send((generation, rebuild)).map_err(|refused| {
            self.channels = None;
            Box::new(refused.0.1)
        })
    }

    fn finished(&mut self) -> Result<Option<(u64, TapeDotMemory)>, RunnerStopped> {
        let Some((_, done)) = &self.channels else {
            return Ok(None);
        };
        match done.try_recv() {
            Ok(landed) => Ok(Some(landed)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                tracing::error!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "TAPE_REBUILD_WORKER_DOWN",
                    action = "respawn_on_next_reread",
                    "the tape rebuild thread stopped"
                );
                self.channels = None;
                Err(RunnerStopped)
            }
        }
    }
}

fn start<T: WorkerThreads>() -> Channels {
    let (jobs, inbox) = channel::<(u64, TapeRebuild)>();
    let (outbox, done) = channel();
    T::start(
        "quantick-tape-rebuild",
        Box::new(move || run(&inbox, &outbox, T::now)),
    );
    (jobs, done)
}

fn run(
    inbox: &Receiver<(u64, TapeRebuild)>,
    outbox: &Sender<(u64, TapeDotMemory)>,
    now: fn() -> std::time::Instant,
) {
    while let Ok(mut job) = inbox.recv() {
        while let Ok(newer) = inbox.try_recv() {
            job = newer;
        }
        let (generation, rebuild) = job;
        let abandoned = std::sync::Arc::clone(&rebuild.abandoned);
        let started = now();
        let memory = rebuild.run();
        let ms = now().duration_since(started).as_secs_f64() * 1_000.0;
        if abandoned.load(std::sync::atomic::Ordering::Relaxed) {
            // Dropped here, beside the frame, not on the painting thread.
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "TAPE_REBUILD_ABANDONED",
                generation,
                ms,
                action = "drop_superseded_rebuild",
                "a newer display change superseded the tape reconciliation"
            );
            continue;
        }
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TAPE_REBUILD_RAN",
            generation,
            ms,
            action = "hand_to_pane",
            "the tape reconciliation finished beside the frame"
        );
        if outbox.send((generation, memory)).is_err() {
            break;
        }
    }
}

#[cfg(test)]
#[path = "tape_rebuild_thread_tests.rs"]
mod tests;
