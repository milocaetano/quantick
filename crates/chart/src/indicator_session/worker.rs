//! Indicator runtime: bounded admission, lifecycle and synchronous effects.
//! The session owns source binding, batch reduction and publication; the
//! host starts the thread ([`WorkerThreads`]).
use super::{
    IndicatorCommand, IndicatorEvent, IndicatorSession, InputsRebound, SessionEffects, fold_parked,
};
#[cfg(test)]
use super::{IndicatorSource, LaneSample, SlotId};
use quantick_backpressure::envelope::INDICATOR_COMMAND_QUEUE;
#[cfg(any(test, feature = "test-support"))]
use quantick_backpressure::envelope::INDICATOR_EVENT_QUEUE;
use quantick_backpressure::progress::{
    Coalescing, ObservedOutput, ObservedSender, ProgressSnapshot, SharedProgress, WorkerProgress,
};
use quantick_backpressure::worker::WorkerThreads;
#[cfg(test)]
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
#[cfg(test)]
use quantick_engine::{Bar, Trade, forming_run::FormingRun};
#[cfg(test)]
use quantick_indicators::{IndicatorHost, InputValue};
use std::sync::Arc;
#[cfg(test)]
use std::sync::mpsc::channel;
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};

/// A script's display title from its stable identity; the host's catalog
/// owns the names.
pub type ScriptTitle = fn(&str) -> String;

/// Transport markers stay outside the domain command vocabulary.
pub enum WorkerCommand {
    Domain(IndicatorCommand),
    #[allow(dead_code)]
    Flush(Sender<()>),
    #[cfg(any(test, feature = "test-support"))]
    InspectLane(Sender<LaneProbe>),
}
impl From<IndicatorCommand> for WorkerCommand {
    fn from(command: IndicatorCommand) -> Self {
        Self::Domain(command)
    }
}
fn fold_commands(older: &mut WorkerCommand, newer: WorkerCommand) -> Option<WorkerCommand> {
    match (older, newer) {
        (WorkerCommand::Domain(older), WorkerCommand::Domain(newer)) => {
            fold_parked(older, newer).map(WorkerCommand::Domain)
        }
        (_, newer) => Some(newer),
    }
}
struct RuntimeEffects<'a> {
    output: ObservedOutput<'a, IndicatorEvent>,
    script_title: ScriptTitle,
}
impl SessionEffects for RuntimeEffects<'_> {
    fn event(&mut self, mut event: IndicatorEvent) {
        if let IndicatorEvent::Rebuilt { descriptor, .. } = &mut event {
            descriptor.title = (self.script_title)(&descriptor.title);
            if let Some(title) = &mut descriptor.short_title {
                *title = (self.script_title)(title);
            }
        }
        let _ = self.output.send(event);
    }
    fn inputs_rebound(&mut self, d: InputsRebound<'_>) {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8,
            event_code = "INDICATOR_INPUTS_REBOUND", script = %d.script,
            saved = d.saved, declared = d.declared, kept = d.kept,
            count_changed = d.count_changed, action = "bound_by_position",
            "saved settings were rebound to a changed input list");
    }
}
/// What the worker thread reports about its forming run and its own work.
#[cfg(any(test, feature = "test-support"))]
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

/// UI-side handle: send commands, drain events each frame.
pub struct IndicatorWorker {
    commands: ObservedSender<WorkerCommand>,
    events: Receiver<IndicatorEvent>,
    /// Forming-bar updates sent, so a test can hold the UI to one per drain.
    #[cfg(any(test, feature = "test-support"))]
    partial_updates: std::cell::Cell<usize>,
    #[cfg(any(test, feature = "test-support"))]
    lane_traffic: std::cell::Cell<usize>,
}

impl IndicatorWorker {
    /// Start the indicator thread on `T`, with an event channel of
    /// `event_capacity`: production uses the envelope's
    /// `INDICATOR_EVENT_QUEUE`; a test shrinks it to reach the full path.
    pub fn start<T: WorkerThreads>(
        progress: WorkerProgress,
        event_capacity: usize,
        script_title: ScriptTitle,
    ) -> Self {
        let (worker, run) = Self::prepared(progress, event_capacity, script_title);
        T::start("quantick-indicators", Box::new(run));
        worker
    }

    /// The handle and the worker loop, unstarted: whoever owns threads runs
    /// the loop.
    pub fn prepared(
        progress: WorkerProgress,
        event_capacity: usize,
        script_title: ScriptTitle,
    ) -> (Self, impl FnOnce() + Send + 'static) {
        let (cmd_tx, cmd_rx) = sync_channel::<WorkerCommand>(INDICATOR_COMMAND_QUEUE);
        let (evt_tx, evt_rx) = sync_channel::<IndicatorEvent>(event_capacity);
        let observed = progress.consumer();
        let worker = Self {
            commands: progress.bind_merging(cmd_tx, fold_commands),
            events: evt_rx,
            #[cfg(any(test, feature = "test-support"))]
            partial_updates: std::cell::Cell::new(0),
            #[cfg(any(test, feature = "test-support"))]
            lane_traffic: std::cell::Cell::new(0),
        };
        let run = move || run_observed(&cmd_rx, &evt_tx, observed, script_title);
        (worker, run)
    }

    /// Queue one command, or park it when the bounded queue is full; either
    /// way it reaches the worker and the caller never waits. A send failure
    /// means the worker died — worth a log line.
    pub fn send(&self, command: impl Into<WorkerCommand>) {
        let command = command.into();
        #[cfg(any(test, feature = "test-support"))]
        if let WorkerCommand::Domain(IndicatorCommand::PartialUpdated { run, .. }) = &command {
            self.partial_updates.set(self.partial_updates.get() + 1);
            self.lane_traffic.set(self.lane_traffic.get() + run.len());
        }
        if self.commands.send(command).is_err() {
            tracing::error!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "INDICATOR_WORKER_DOWN",
                action = "indicators_frozen_until_restart",
                "indicator worker thread is gone; indicator commands are being dropped"
            );
        }
    }

    pub fn progress(&self) -> ProgressSnapshot {
        self.commands.snapshot()
    }

    /// Every event the worker published since the last drain.
    ///
    /// Also the per-frame retry point for commands parked behind a full
    /// queue: one length read when nothing is parked.
    pub fn drain_events(&self) -> Vec<IndicatorEvent> {
        self.commands.pump();
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }
}

#[cfg(any(test, feature = "test-support"))]
impl IndicatorWorker {
    /// The ordinary endpoint and its loop, unstarted, so a fixture can
    /// finish its initial send/sample before starting admission. Titles
    /// pass through verbatim.
    pub fn prepared_for_test(progress: WorkerProgress) -> (Self, impl FnOnce() + Send + 'static) {
        Self::prepared(progress, INDICATOR_EVENT_QUEUE, str::to_owned)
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

fn run_observed(
    rx: &Receiver<WorkerCommand>,
    sender: &SyncSender<IndicatorEvent>,
    progress: Arc<SharedProgress>,
    script_title: ScriptTitle,
) {
    let _lifecycle = progress.lifecycle(std::thread::panicking);
    let mut effects = RuntimeEffects {
        output: ObservedOutput {
            sender,
            progress: &progress,
        },
        script_title,
    };
    let mut session = IndicatorSession::new();
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        while let Ok(next) = rx.try_recv() {
            batch.push(next);
        }
        progress.begin(batch.len());
        let mut coalescing = Coalescing::new(&progress);
        let mut applying = session.begin_batch(batch.iter().enumerate().filter_map(
            |(index, command)| match command {
                WorkerCommand::Domain(command) => Some((index, command)),
                _ => None,
            },
        ));
        coalescing.inputs = applying.inputs_superseded();
        let mut flushes = Vec::new();
        for (index, command) in batch.into_iter().enumerate() {
            match command {
                WorkerCommand::Domain(command) => {
                    applying.apply(index, command, &mut coalescing.partials, &mut effects)
                }
                WorkerCommand::Flush(ack) => flushes.push(ack),
                #[cfg(any(test, feature = "test-support"))]
                WorkerCommand::InspectLane(ack) => {
                    let d = applying.lane_diagnostics();
                    let _ = ack.send(LaneProbe {
                        len: d.len,
                        capacity: d.capacity,
                        folds: d.folds,
                        heap: crate::work_meter::tally(),
                    });
                    crate::work_meter::reset_largest();
                }
            }
        }
        let publishing = applying.finish_applying();
        coalescing.publishing();
        publishing.publish(&mut effects);
        progress.finish(false);
        for ack in flushes {
            let _ = ack.send(());
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod set_inputs_tests;

#[cfg(test)]
mod reload_tests;

#[cfg(test)]
mod incremental_lane_tests;

#[cfg(test)]
mod event_backpressure_tests;

#[cfg(test)]
mod fold_tests;

#[cfg(test)]
mod progress_tests;

#[cfg(test)]
mod session_boundary_tests;
