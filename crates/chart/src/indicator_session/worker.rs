//! Indicator runtime: bounded admission, lifecycle and synchronous effects.
//! The session owns source binding, batch reduction and publication; the
//! host starts the thread ([`WorkerThreads`]).
use super::{
    BookJoin, FlowJoin, IndicatorCommand, IndicatorEvent, IndicatorSession, InputsRebound,
    SessionEffects, fold_parked,
};
use quantick_backpressure::envelope::{INDICATOR_COMMAND_QUEUE, INDICATOR_EVENT_QUEUE};
use quantick_backpressure::progress::{
    Coalescing, ObservedOutput, ObservedSender, ProgressSnapshot, SharedProgress, WorkerProgress,
};
use quantick_backpressure::worker::WorkerThreads;
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_orderflow::book_worker::BarBookAsk;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};

/// A script's display title from its stable identity; the host's catalog
/// owns the names.
pub type ScriptTitle = fn(&str) -> String;

/// Transport markers stay outside the domain command vocabulary.
#[allow(
    clippy::large_enum_variant,
    reason = "a domain command is the common case and moves once; boxing it allocates per bar"
)]
pub enum WorkerCommand {
    Domain(IndicatorCommand),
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
    javascript: Option<&'static dyn ScriptRuntime>,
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
    fn javascript(&self) -> Option<&'static dyn ScriptRuntime> {
        self.javascript
    }
}
#[cfg(any(test, feature = "test-support"))]
mod test_support;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::LaneProbe;

/// UI-side handle: send commands, drain events each frame.
pub struct IndicatorWorker {
    commands: ObservedSender<WorkerCommand>,
    events: Receiver<IndicatorEvent>,
    /// Closed bars waiting for their book facts ([`FlowJoin`]).
    join: RefCell<FlowJoin>,
    /// Forming-bar updates sent, so a test can hold the UI to one per drain.
    #[cfg(any(test, feature = "test-support"))]
    partial_updates: std::cell::Cell<usize>,
    #[cfg(any(test, feature = "test-support"))]
    lane_traffic: std::cell::Cell<usize>,
}

impl IndicatorWorker {
    /// Start the indicator thread on `T` as a live window runs it: fresh
    /// progress on `T`'s clock, the envelope's `INDICATOR_EVENT_QUEUE`, and
    /// `javascript`, the engine the shell lends `.js` indicators.
    #[must_use]
    pub fn start_live<T: WorkerThreads + 'static>(
        script_title: ScriptTitle,
        javascript: &'static dyn ScriptRuntime,
    ) -> Self {
        let (worker, run) = Self::prepared(
            WorkerProgress::on::<T>(),
            INDICATOR_EVENT_QUEUE,
            script_title,
            Some(javascript),
        );
        T::start("quantick-indicators", Box::new(run));
        worker
    }

    /// Start the indicator thread on `T`, with an event channel of
    /// `event_capacity`: production uses the envelope's
    /// `INDICATOR_EVENT_QUEUE`; a test shrinks it to reach the full path.
    pub fn start<T: WorkerThreads>(
        progress: WorkerProgress,
        event_capacity: usize,
        script_title: ScriptTitle,
        javascript: Option<&'static dyn ScriptRuntime>,
    ) -> Self {
        let (worker, run) = Self::prepared(progress, event_capacity, script_title, javascript);
        T::start("quantick-indicators", Box::new(run));
        worker
    }

    /// The handle and the worker loop, unstarted: whoever owns threads runs
    /// the loop.
    pub fn prepared(
        progress: WorkerProgress,
        event_capacity: usize,
        script_title: ScriptTitle,
        javascript: Option<&'static dyn ScriptRuntime>,
    ) -> (Self, impl FnOnce() + Send + 'static) {
        let (cmd_tx, cmd_rx) = sync_channel::<WorkerCommand>(INDICATOR_COMMAND_QUEUE);
        let (evt_tx, evt_rx) = sync_channel::<IndicatorEvent>(event_capacity);
        let observed = progress.consumer();
        let worker = Self {
            commands: progress.bind_merging(cmd_tx, fold_commands),
            events: evt_rx,
            join: RefCell::default(),
            #[cfg(any(test, feature = "test-support"))]
            partial_updates: std::cell::Cell::new(0),
            #[cfg(any(test, feature = "test-support"))]
            lane_traffic: std::cell::Cell::new(0),
        };
        let run = move || run_observed(&cmd_rx, &evt_tx, observed, script_title, javascript);
        (worker, run)
    }

    /// Queue one command, or park it when the bounded queue is full; either
    /// way it reaches the worker and the caller never waits. A send failure
    /// means the worker died — worth a log line.
    pub fn send(&self, command: impl Into<WorkerCommand>) {
        let command = match command.into() {
            WorkerCommand::Domain(command) => match self.join.borrow_mut().admit(command) {
                Some(command) => WorkerCommand::Domain(command),
                None => return,
            },
            command => command,
        };
        self.send_now(command);
    }

    /// Join the pane's closed bars under `mode` from now on ([`FlowJoin`]).
    pub fn set_book_join(&self, mode: BookJoin) {
        self.join.borrow_mut().set_mode(mode);
    }

    /// The book asks made since the last call, for the tab's book worker.
    pub fn take_book_asks(&self) -> Vec<BarBookAsk> {
        self.join.borrow_mut().take_asks()
    }

    /// Whether a command waits on held bars that must be answered now.
    pub fn take_book_settle(&self) -> bool {
        self.join.borrow_mut().take_settle()
    }

    /// How the pane's closed bars join their book facts now.
    #[must_use]
    pub fn book_join(&self) -> BookJoin {
        self.join.borrow().mode()
    }

    /// How many commands wait for book facts.
    #[must_use]
    pub fn held_for_books(&self) -> usize {
        self.join.borrow().held()
    }

    fn send_now(&self, command: WorkerCommand) {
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
        let released = || self.join.borrow_mut().release();
        while let Some(command) = released() {
            self.send_now(WorkerCommand::Domain(command));
        }
        self.commands.pump();
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }
}

fn run_observed(
    rx: &Receiver<WorkerCommand>,
    sender: &SyncSender<IndicatorEvent>,
    progress: Arc<SharedProgress>,
    script_title: ScriptTitle,
    javascript: Option<&'static dyn ScriptRuntime>,
) {
    let _lifecycle = progress.lifecycle(std::thread::panicking);
    let mut effects = RuntimeEffects {
        output: ObservedOutput {
            sender,
            progress: &progress,
        },
        script_title,
        javascript,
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
