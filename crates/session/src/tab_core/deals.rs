//! A tab's deal readings as its recorder and its panes take them: a feed
//! reading, the recorder's schedule, a rewrite of the series and the REC
//! control's actions, each decided here once.
//!
//! Contract: the window lends its recorder and its pane stack as one
//! [`TabDeals`] and carries out what comes back — the panes to recut, the
//! folder to reveal. The recut itself (view, marks, indicators, strategies)
//! and the file browser stay the window's.
//! Told the time, never reads it.

use std::path::PathBuf;

use quantick_drawings::gesture::PaneIndex;
use quantick_engine::DealSample;
use quantick_replay::recorder::{
    DealChip, DealEffect, DealRecorder, DealRecordingAction, DealRecordingError, chip_for,
};
use quantick_workspace::canvas::MAX_CANVAS_PANES;
use smallvec::SmallVec;

use crate::pane_stack::{PaneStackMut, StackPane};

/// The panes whose bars a deal reading changed, by address.
pub type DealRecut = SmallVec<[PaneIndex; MAX_CANVAS_PANES]>;

/// What a REC action leaves the window to carry out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DealOutcome {
    /// Recut these panes: they cut by deals and their readings changed.
    Recut(DealRecut),
    /// Open the recording folder in the system's file browser.
    Reveal(PathBuf),
    /// The recorder settled it alone.
    Nothing,
}

/// A tab's recorder beside its pane stack, borrowed apart.
pub struct TabDeals<'a, P> {
    recorder: &'a mut DealRecorder,
    stack: PaneStackMut<'a, P>,
}

impl<'a, P: StackPane> TabDeals<'a, P> {
    #[must_use]
    pub fn new(recorder: &'a mut DealRecorder, stack: PaneStackMut<'a, P>) -> Self {
        Self { recorder, stack }
    }

    fn stack(&mut self) -> PaneStackMut<'_, P> {
        PaneStackMut {
            flow: &mut *self.stack.flow,
            context: &mut *self.stack.context,
        }
    }

    /// One reading from the feed at host time `now_ms`: written down if
    /// recording, retained by every pane either way, so a later switch to
    /// `trades` cuts from it. A rotation into a day whose file exists
    /// resumes it, as a start does: what the file holds reaches the panes.
    pub fn observe(&mut self, sample: DealSample, now_ms: i64) -> DealRecut {
        let resumed = self.recorder.observe(sample, now_ms);
        self.stack().observe_deals(sample);
        self.retain(&resumed)
    }

    /// Per drain: the recorder's schedule. A start it makes resumes today's
    /// file, so the day's earlier prints cut as trades bars again.
    pub fn tick(&mut self, available: bool, now_ms: i64) -> DealRecut {
        let resumed = self.recorder.tick(available, now_ms);
        self.retain(&resumed)
    }

    /// See [`PaneStackMut::retain_deals`]: every pane keeps `samples`; the
    /// panes cutting by deals are returned for a recut.
    pub fn retain(&mut self, samples: &[DealSample]) -> DealRecut {
        self.stack().retain_deals(samples)
    }

    /// What the REC control asked for at host time `now_ms`.
    pub fn execute(&mut self, action: DealRecordingAction, now_ms: i64) -> DealOutcome {
        let effect = self.recorder.execute(action, now_ms);
        self.outcome(effect)
    }

    /// [`Self::execute`] with the recorder's refusals as values, for a
    /// caller that reports them rather than drawing them.
    ///
    /// # Errors
    /// See [`DealRecorder::try_execute`].
    pub fn try_execute(
        &mut self,
        action: DealRecordingAction,
        now_ms: i64,
    ) -> Result<DealOutcome, DealRecordingError> {
        let effect = self.recorder.try_execute(action, now_ms)?;
        Ok(self.outcome(effect))
    }

    fn outcome(&mut self, effect: DealEffect) -> DealOutcome {
        match effect {
            DealEffect::Retain(samples) => DealOutcome::Recut(self.retain(&samples)),
            DealEffect::Reveal(dir) => DealOutcome::Reveal(dir),
            DealEffect::Nothing => DealOutcome::Nothing,
        }
    }
}

/// The chart-corner chip for the flow pane, when it has something to say,
/// judged on the tape's clock (`latest_trade_ms`, the newest print held).
#[must_use]
pub fn chip(
    recorder: &DealRecorder,
    flow: &impl StackPane,
    replaying: bool,
    latest_trade_ms: Option<i64>,
) -> Option<DealChip> {
    let view = recorder.chip_view(replaying, latest_trade_ms);
    let core = flow.core();
    chip_for(
        &view,
        core.series.state.spec().definition(),
        core.series.state.deal_samples().last().is_some(),
        core.series.state.uncounted_trades(),
    )
}

#[cfg(test)]
#[path = "deals_tests.rs"]
mod tests;
