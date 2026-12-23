//! A tab's deal readings as its recorder and its panes take them: a feed
//! reading, the recorder's schedule, a rewrite of the series and the REC
//! control's actions, each decided here once.
//!
//! Contract: the window lends its recorder and its pane stack as one
//! [`TabDeals`] and carries out what comes back — the panes to recut, the
//! `trades` rule the focused pane's selector took or the reason it refused
//! it, the folder to reveal. The recut itself (view, marks, indicators,
//! strategies), the refusal's toast and the file browser stay the window's.
//! Told the time, never reads it.

use std::path::PathBuf;

use quantick_chart::state::BarConfiguration;
use quantick_drawings::gesture::PaneIndex;
use quantick_engine::DealSample;
use quantick_engine::bar_selection::SelectionError;
use quantick_replay::recorder::{
    DealChip, DealEffect, DealRecorder, DealRecordingAction, DealRecordingError, chip_for,
};
use quantick_sources::config::FeedCapabilities;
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
    /// The pane at `index` selected `spec`, its `trades` rule: recut it on
    /// that rule, as any spec switch is.
    ShowAsTrades {
        index: PaneIndex,
        spec: BarConfiguration,
    },
    /// The focused pane's selector refused the `trades` rule — no readings
    /// to cut by, or no counter on this feed — and nothing changed. The
    /// error's text is the reason the trader reads.
    Refused(SelectionError),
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

    /// What the REC control asked for at host time `now_ms`, with the pane
    /// at `focused` the one the popover described, selecting against what
    /// the feed offers (`capabilities`).
    pub fn execute(
        &mut self,
        action: DealRecordingAction,
        now_ms: i64,
        focused: PaneIndex,
        capabilities: FeedCapabilities,
    ) -> DealOutcome {
        let effect = self.recorder.execute(action, now_ms);
        self.outcome(effect, focused, capabilities)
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
        focused: PaneIndex,
        capabilities: FeedCapabilities,
    ) -> Result<DealOutcome, DealRecordingError> {
        let effect = self.recorder.try_execute(action, now_ms)?;
        Ok(self.outcome(effect, focused, capabilities))
    }

    fn outcome(
        &mut self,
        effect: DealEffect,
        focused: PaneIndex,
        capabilities: FeedCapabilities,
    ) -> DealOutcome {
        match effect {
            DealEffect::Retain(samples) => DealOutcome::Recut(self.retain(&samples)),
            DealEffect::ShowAsTrades => self.show_as_trades(focused, capabilities),
            DealEffect::Reveal(dir) => DealOutcome::Reveal(dir),
            DealEffect::Nothing => DealOutcome::Nothing,
        }
    }

    /// The focused pane's retained `trades` rule, through the selector every
    /// spec switch takes ([`PaneStackMut::select_bar_spec`]).
    fn show_as_trades(&mut self, index: PaneIndex, capabilities: FeedCapabilities) -> DealOutcome {
        let spec = self.stack.read().trades_spec(index);
        match self.stack().select_bar_spec(index, spec, capabilities) {
            Ok(Some(spec)) => DealOutcome::ShowAsTrades { index, spec },
            Ok(None) => DealOutcome::Nothing,
            Err(refusal) => DealOutcome::Refused(refusal),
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
