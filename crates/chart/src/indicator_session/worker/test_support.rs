//! The indicator worker's test-side reach: its lane probe, its traffic
//! counters and its barrier, for this crate's tests and, under the
//! `test-support` feature, for the tests of a crate that drives it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::{IndicatorWorker, WorkerCommand, WorkerProgress};
use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_indicators::javascript::fake::FAKE_RUNTIME;
use std::sync::mpsc::Receiver;

/// What the worker thread reports about its forming run and its own work.
pub struct LaneProbe {
    /// Prints the forming run holds.
    pub len: usize,
    /// Prints its storage can hold without growing.
    pub capacity: usize,
    /// Prints the worker thread has folded into bars, appends and walks,
    /// over every run it has held.
    pub folds: u64,
    /// The worker thread's heap work since it started; its largest copy is
    /// the largest since the previous probe.
    pub heap: crate::work_meter::Tally,
}

impl IndicatorWorker {
    /// The ordinary endpoint and its loop, unstarted, so a fixture can
    /// finish its initial send/sample before starting admission. It skips
    /// the host's catalog titles: every title passes through verbatim. Scripts
    /// run on the fake engine.
    pub fn prepared_for_test(progress: WorkerProgress) -> (Self, impl FnOnce() + Send + 'static) {
        Self::prepared(
            progress,
            INDICATOR_EVENT_QUEUE,
            str::to_owned,
            Some(&FAKE_RUNTIME),
        )
    }

    /// How many forming-bar updates have been sent down this channel.
    ///
    /// The cost the UI controls: the worker coalesces them anyway, so sending
    /// one per print is work that buys nothing.
    pub fn partial_updates_for_test(&self) -> usize {
        self.partial_updates.get()
    }

    pub fn lane_traffic_for_test(&self) -> usize {
        self.lane_traffic.get()
    }

    pub fn retained_lane_for_test(&self) -> (usize, usize) {
        let probe = self.lane_probe_for_test();
        (probe.len, probe.capacity)
    }

    /// The worker thread's own report on its forming run and heap work.
    pub fn lane_probe_for_test(&self) -> LaneProbe {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(WorkerCommand::InspectLane(tx));
        self.await_reply(&rx)
            .expect("the worker reports retained lane storage")
    }

    /// Wait for a reply to a command just sent, pumping parked commands
    /// meanwhile. `None` when the worker is gone or hung (the barrier's
    /// `WORKER_REPLY_WAIT`); a caller that must tell the two apart flushes
    /// instead.
    pub fn await_reply<T>(&self, rx: &Receiver<T>) -> Option<T> {
        quantick_backpressure::worker::barrier::await_reply(&self.commands, rx).ok()
    }

    /// Block until every command sent before this call has been applied and
    /// its events published. A flush the worker never acknowledged is this
    /// call's failure, named here.
    pub fn flush(&self) {
        use quantick_backpressure::worker::barrier;
        let (ack_tx, ack_rx) = std::sync::mpsc::channel();
        self.send(WorkerCommand::Flush(ack_tx));
        if let Err(why) = barrier::await_reply(&self.commands, &ack_rx) {
            panic!("{}", barrier::unacknowledged("indicator worker", why));
        }
    }
}
