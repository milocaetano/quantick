//! The native tape held at a past instant, rebuilt with the projection that
//! moves it.
use std::sync::Arc;

use rust_decimal::Decimal;

use super::{BookEngine, ProjectionRequest, typical_bar_ms};
use crate::projection::{
    PastBars, PastTape, PriceWindow, SettledProjection, VolumeDots, project_past_tape,
};

/// What the view last asked of the engine beside its frame.
#[derive(Debug, Default)]
pub(super) struct ViewAsk {
    /// The newest request's price window; `None` until the first request or
    /// after a symbol reset, when the ladder falls back to each side's best.
    pub(super) price_window: Option<(Decimal, Decimal)>,
    /// Where the native tape's right edge is held; `None` follows live.
    pub(super) tape_end_ms: Option<i64>,
    /// The native tape at `tape_end_ms`, folded again only when its blocks
    /// or what they were folded from change ([`PastTape::reused_at`]).
    pub(super) past_tape: Option<Arc<PastTape>>,
    /// The averaged lane of the view's requests, folded once per closed run.
    pub(super) lane_fold: crate::projection::LaneFold,
    /// The last request was a pan answered with the last frame
    /// ([`super::PAN_INTERVAL`]): the worker must come back for it even if
    /// nothing else arrives.
    pub(super) pan_held: bool,
    /// Engine tests keep a sealed native tape's marks unless they ask
    /// otherwise, so their complete-path oracle can read them.
    #[cfg(test)]
    pub(super) leaves_tape_marks: bool,
}

impl ViewAsk {
    /// Whether a sealed native tape's marks are left to its cells: the
    /// painter draws its dots from them, and no other reader needs a mark.
    pub(super) fn leaves_tape_marks(&self) -> bool {
        #[cfg(test)]
        return self.leaves_tape_marks;
        #[cfg(not(test))]
        true
    }
}

impl BookEngine {
    /// Hold the native tape's right edge at `end_ms`, or follow live again
    /// with `None`. Nothing here reads a clock, and the live frame never depends on it.
    pub fn set_tape_end(&mut self, end_ms: Option<i64>) {
        self.view.tape_end_ms = end_ms;
        if end_ms.is_none() {
            self.view.past_tape = None;
        }
    }

    /// The past tape for this request, beside — never inside — its frame.
    /// `refolds_the_same` when `held` was folded from this request, settings
    /// and history, so only the held end can differ.
    pub(super) fn project_past(
        &self,
        request: &ProjectionRequest,
        settled: &SettledProjection,
        dots: Option<&VolumeDots>,
        prices: PriceWindow,
        held: Option<Arc<PastTape>>,
        refolds_the_same: bool,
    ) -> Option<Arc<PastTape>> {
        let end_ms = self
            .view
            .tape_end_ms
            .filter(|_| request.lane && self.config.native_tape())?;
        // The book beside a held tape is read with volume dots or without.
        let dots = dots.filter(|dots| dots.native_tape);
        let reference_ms = typical_bar_ms(request);
        let window_ms = self.config.lane_window_ms(reference_ms).max(1);
        let latest_end = end_ms.min(self.history.latest_ms()?);
        let retained = self.history.tape_retained_from_ms();
        // The held book fills the tape's insets as the live one does: read
        // as far beyond each side of the window as the view's pixels ask.
        let lead_ms = request
            .dot_zoom
            .as_ref()
            .map_or(0, |zoom| zoom.tape_lead_ms(window_ms));
        let lead = (lead_ms, request.tape_lead_capped());
        if let Some(reused) = held.and_then(|held| {
            held.reused_at(
                latest_end,
                window_ms,
                dots,
                retained,
                (&self.history, prices, settled.effective_grouping, lead),
                refolds_the_same,
            )
        }) {
            return Some(Arc::new(reused));
        }
        project_past_tape(
            &self.history,
            PastBars {
                first_bar_index: request.first_bar_index,
                closed: &request.closed,
                partial: request.partial.as_ref(),
            },
            end_ms,
            window_ms,
            reference_ms,
            prices,
            settled,
            dots,
            lead,
        )
        .map(Arc::new)
    }
}
