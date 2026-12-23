//! The tape a change of look replaces: it stays on screen, on the
//! clock and axis painted now, until the worker answered for the new one, and
//! then fades out as that one fades in. Every such change goes through
//! [`OrderflowPane::restart_tape`]; none clears the tape or moves its end.
use std::sync::Arc;

use quantick_backpressure::worker::WorkerThreads;
use quantick_chart::flow_scene::pane::OutgoingTape;
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::BookCommand;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::flow_tape::{FlowSession, FlowThread};
use quantick_orderflow::projection::{HELD_CROSSFADE_FRAMES, PastTape};

use super::OrderflowPane;

/// The replaced tape and how far it has gone.
pub(crate) struct Outgoing {
    tape: OutgoingTape,
    /// The settings FLOW drew the candles' executions by, when it did.
    flow: Option<Box<HeatmapConfig>>,
    /// The paints it still shows on, counted once its replacement is there.
    left: u32,
    /// The last paint had the replacement whole.
    replaced: bool,
}

impl Outgoing {
    /// It, and the share of the change left to show: one while it waits.
    pub(super) fn shown(&self) -> (&OutgoingTape, f32) {
        let weight = self.left as f32 / (HELD_CROSSFADE_FRAMES + 1) as f32;
        (&self.tape, weight)
    }
}

impl<T: WorkerThreads> OrderflowPane<T> {
    /// Start the same-frame tape over under another look: its dots
    /// are the worker's to answer again, its unpublished prints stay. What
    /// was drawn under `before` stays until then.
    pub(super) fn restart_tape(&mut self, before: &HeatmapConfig) {
        self.keep_outgoing(before);
        let epoch = self.pane_tape.restyle();
        self.forget_tape(epoch);
    }

    /// Keep the tape on screen as the one going out. One that still mostly
    /// shows stays instead: what replaces it was barely seen.
    fn keep_outgoing(&mut self, before: &HeatmapConfig) {
        if let Some(outgoing) = &mut self.outgoing
            && outgoing.left > HELD_CROSSFADE_FRAMES / 2
        {
            outgoing.left = HELD_CROSSFADE_FRAMES + 1;
            outgoing.replaced = false;
            return;
        }
        let (Some(frame), Some(style)) = (
            self.published.frame.clone(),
            self.tape_style.get_mut().take(),
        ) else {
            return;
        };
        let held = !self.tape_end.is_live();
        let past = self.published.past_tape.clone().filter(|_| held);
        let carried = self
            .tape_motion
            .get_mut()
            .last_carried((i64::MIN, i64::MAX));
        let flow = (self.flow_execution.replaces_history(before)).then(|| Box::new(before.clone()));
        self.outgoing = Some(Outgoing {
            tape: OutgoingTape {
                frame,
                style,
                native: before.native_tape(),
                until_ms: self.pane_tape.pending().latest_ms(),
                past,
                carried,
            },
            flow,
            left: HELD_CROSSFADE_FRAMES + 1,
            replaced: false,
        });
    }

    /// Drop the tape's own memories and tell the worker the new `epoch`.
    pub(super) fn forget_tape(&mut self, epoch: u64) {
        self.tape_dots.get_mut().clear();
        self.tape_rebuilds.get_mut().discard();
        self.tape_motion.get_mut().clear();
        self.published.frame = None;
        self.published.past_tape = None;
        self.worker.send(BookCommand::TapeEpoch(epoch));
    }

    /// One paint opened: the outgoing tape fades a step once a whole paint of
    /// its replacement was made, its dots grouped and its past read.
    pub(super) fn advance_outgoing(&mut self, lane: bool) {
        let Some(outgoing) = &mut self.outgoing else {
            return;
        };
        let read = !lane
            || self.tape_end.is_live()
            || (self.published.past_tape.as_ref()).is_some_and(|past| !past.is_partial());
        let whole =
            read && self.published.frame.is_some() && !self.tape_rebuilds.get_mut().is_running();
        if std::mem::replace(&mut outgoing.replaced, whole) && whole {
            outgoing.left -= 1;
            if outgoing.left == 0 {
                self.outgoing = None;
            }
        }
    }

    /// The settings FLOW draws by: those of the outgoing look while it goes to
    /// one that leaves the candles' executions to the pane, else the pane's.
    #[must_use]
    pub fn flow_config(&self) -> &HeatmapConfig {
        let outgoing = self.outgoing.as_ref();
        (outgoing.and_then(|outgoing| outgoing.flow.as_deref()))
            .filter(|_| self.config.show_aggressions && !self.config.tape_only())
            .filter(|_| !FlowSession::<FlowThread<T>>::active(&self.config))
            .unwrap_or(&self.config)
    }

    /// Whether FLOW draws the candles' executions in the pane's place. Coming
    /// in after another look, it does once it has some to draw.
    #[must_use]
    pub fn flow_execution_replaces_history(&self) -> bool {
        self.flow_execution.replaces_history(self.flow_config())
            && (self.outgoing.is_none() || self.flow_execution.frame().is_some())
    }

    /// The tape's last frame, the outgoing one's while the worker owes it.
    pub(super) fn last_frame(&self) -> Option<&Arc<VisibleOrderflow>> {
        let outgoing = self.outgoing.as_ref().map(|outgoing| &outgoing.tape.frame);
        self.published.frame.as_ref().or(outgoing)
    }

    /// The held tape's last read, the outgoing one's while the worker owes it.
    pub(super) fn last_past(&self) -> Option<&Arc<PastTape>> {
        let outgoing = self.outgoing.as_ref();
        let outgoing = outgoing.and_then(|outgoing| outgoing.tape.past.as_ref());
        self.published.past_tape.as_ref().or(outgoing)
    }
}
