//! The thread a pane's history recuts run on, started on its host's threads
//! ([`WorkerThreads`]): recuts in order, and retired charts dropped beside
//! the frame rather than on the painting thread.

use super::{HistoryRunner, HistoryRunnerStopped};
use crate::state::{ChartState, HistoryRebuild};
use quantick_backpressure::worker::WorkerThreads;
use std::marker::PhantomData;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};

enum Job {
    Recut(HistoryRebuild, Arc<AtomicBool>),
    Retire(ChartState),
}

/// The pane's recut thread, started on `T` by the first recut.
pub struct RecutThread<T> {
    channels: Option<(Sender<Job>, Receiver<ChartState>)>,
    host: PhantomData<fn() -> T>,
}

impl<T> Default for RecutThread<T> {
    fn default() -> Self {
        Self {
            channels: None,
            host: PhantomData,
        }
    }
}

impl<T: WorkerThreads> HistoryRunner for RecutThread<T> {
    fn start(&mut self, rebuild: HistoryRebuild, cancelled: Arc<AtomicBool>) -> bool {
        if self.channels.is_none() {
            self.channels = start::<T>();
        }
        self.channels
            .as_ref()
            .is_some_and(|(jobs, _)| jobs.send(Job::Recut(rebuild, cancelled)).is_ok())
    }

    fn finished(&mut self) -> Result<Option<ChartState>, HistoryRunnerStopped> {
        let Some((_, results)) = &self.channels else {
            return Ok(None);
        };
        match results.try_recv() {
            Ok(result) => Ok(Some(result)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(HistoryRunnerStopped),
        }
    }

    fn retire(&mut self, state: ChartState) {
        if let Some((jobs, _)) = &self.channels {
            let _ = jobs.send(Job::Retire(state));
        }
    }
}

/// The channels to a fresh recut thread, or `None` when the host cannot
/// start one: the publication then reads the recut as refused.
fn start<T: WorkerThreads>() -> Option<(Sender<Job>, Receiver<ChartState>)> {
    let (jobs, inbox) = mpsc::channel();
    let (outbox, results) = mpsc::channel();
    T::try_start(
        "quantick-history-recut",
        Box::new(move || run(&inbox, &outbox, T::now)),
    )
    .ok()?;
    Some((jobs, results))
}

fn run(inbox: &Receiver<Job>, outbox: &Sender<ChartState>, now: fn() -> std::time::Instant) {
    while let Ok(job) = inbox.recv() {
        match job {
            Job::Recut(rebuild, cancelled) => {
                let started = now();
                if let Some(result) = rebuild.run(|| cancelled.load(Ordering::Relaxed)) {
                    tracing::info!(target: "quantick::app", event_code = "HISTORY_RECUT_READY",
                        ms = now().duration_since(started).as_secs_f64() * 1000.0,
                        trades = result.trades().len(), "history recut finished beside the frame");
                    if outbox.send(result).is_err() {
                        break;
                    }
                }
            }
            Job::Retire(state) => drop(state),
        }
    }
}

#[cfg(test)]
#[path = "tests/recut_thread.rs"]
mod tests;
