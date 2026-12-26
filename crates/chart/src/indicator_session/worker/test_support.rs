//! The indicator worker's test-side reach: its heap probe, its update
//! counter, its barrier and an input command, for this crate's tests and, under the
//! `test-support` feature, for the tests of a crate that drives it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::{IndicatorCommand, IndicatorWorker, WorkerCommand, WorkerProgress};
use crate::indicator_session::SlotId;
use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_indicators::InputValue;
use quantick_indicators::javascript::fake::FAKE_RUNTIME;
use std::sync::mpsc::Receiver;

impl IndicatorCommand {
    /// `values` for `slot`, bound by position.
    pub fn set_inputs(slot: SlotId, values: Vec<InputValue>) -> Self {
        Self::SetInputs {
            slot,
            values,
            declared: vec![],
        }
    }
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

    /// The worker thread's own heap work since it started; its largest copy is
    /// the largest since the previous probe.
    pub fn heap_for_test(&self) -> crate::work_meter::Tally {
        let (tx, rx) = std::sync::mpsc::channel();
        self.send(WorkerCommand::InspectHeap(tx));
        self.await_reply(&rx)
            .expect("the worker reports its heap work")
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
