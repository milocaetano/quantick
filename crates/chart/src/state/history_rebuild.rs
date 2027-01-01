//! A deterministic snapshot of a history recut. The caller owns scheduling.

use std::sync::Arc;

use super::{BarConfiguration, ChartState};
use crate::footprint_series::{FootprintSeries, fold_print, seed_deal_counter};
use quantick_engine::Trade;
const CANCELLATION_CHECK_TRADES: usize = 4096;

/// The old tape shares immutable chunks. Scheduling this work copies at most
/// its append tail; recutting and joining the older pages happen in `run`.
pub struct HistoryRebuild {
    state: ChartState,
    pages: Vec<Arc<Vec<Trade>>>,
}

impl ChartState {
    /// Prepare a recut from newest-first older pages without changing this chart.
    #[must_use]
    pub fn history_rebuild(&self, pages: Vec<Arc<Vec<Trade>>>) -> HistoryRebuild {
        let mut state = Self::new(self.spec);
        state.trades = self.trades.clone();
        state.backfill_trade_count = self.backfill_trade_count;
        state.backfill_done = self.backfill_done;
        state.deal_samples.clone_from(&self.deal_samples);
        state.price_grid = self.price_grid.clone();
        state.tape_reference_price = self.tape_reference_price;
        state.footprint_enabled = self.footprint_enabled;
        state.footprints = FootprintSeries::for_chart(self.footprints.base_group(), &self.spec);
        state.timeline_revision = self.timeline_revision;
        state.series_revision = self.series_revision;
        state.venue_lead = self.venue_lead.carried();
        let ranges = self.print_ranges();
        let noted = state.print_ranges_mut();
        noted.note_gaps(ranges.gaps(), ranges.whole_from_ms());
        noted.want(ranges.wanted());
        HistoryRebuild { state, pages }
    }

    /// Make an installed recut newer than every projection of the displayed chart.
    pub fn advance_history_revision(&mut self, displayed: &Self) {
        self.timeline_revision = displayed.timeline_revision.saturating_add(1);
        self.series_revision = displayed.series_revision.saturating_add(1);
        // Gaps marked while the recut ran.
        let ranges = displayed.print_ranges();
        let noted = self.print_ranges_mut();
        let moved =
            noted.note_gaps(ranges.gaps(), ranges.whole_from_ms()) | noted.want(ranges.wanted());
        // Bars made beside the frame still stand, unless a gap or the
        // demand for prints changed them.
        let made = self.replay.take().filter(|_| !moved);
        self.replay = made.map(|(_, bars)| (self.series_revision, bars));
    }
}

impl HistoryRebuild {
    /// The same prints cut by `spec`, as [`ChartState::set_spec`] cuts them.
    #[must_use]
    pub fn cut_by(mut self, spec: BarConfiguration) -> Self {
        let state = &mut self.state;
        state.spec = spec;
        let noted = std::mem::take(&mut state.footprints.print_ranges);
        state.footprints = FootprintSeries::for_chart(state.footprints.base_group(), &spec);
        state.footprints.print_ranges = noted;
        // A lead was cut for the old spec's bucket.
        state.venue_lead = super::venue_lead::VenueLead::default();
        self
    }

    /// Run beside the caller's frame. A cancelled result is never publishable.
    pub fn run(mut self, mut cancelled: impl FnMut() -> bool) -> Option<ChartState> {
        if cancelled() {
            return None;
        }
        let mut tape = quantick_engine::trade_tape::TradeTape::new();
        for page in self.pages.iter().rev() {
            for chunk in page.chunks(CANCELLATION_CHECK_TRADES) {
                if cancelled() {
                    return None;
                }
                tape.extend_from_slice(chunk);
                for trade in chunk {
                    self.state.observe_price(trade.price);
                }
            }
            self.state.backfill_trade_count += page.len();
        }
        for chunk in self.state.trades.slices(..) {
            if cancelled() {
                return None;
            }
            tape.extend_from_slice(chunk);
        }
        self.state.trades = tape;
        let made =
            rebuild_until(&mut self.state, &mut cancelled) && self.state.make_replay(cancelled);
        made.then_some(self.state)
    }
}

pub(super) fn rebuild_until(state: &mut ChartState, mut cancelled: impl FnMut() -> bool) -> bool {
    state.readings_held = false;
    let mut builder = state.spec.build();
    // Readings first, prints after: the builder joins each print to the newest
    // reading strictly before it, so only having every reading in hand matters.
    seed_deal_counter(&mut *builder, &state.deal_samples);
    let mut bars = Vec::new();
    let mut boundary = None;
    state.footprints.reset(state.footprints.base_group());
    state.footprints.reset_membership(&state.spec);
    let (ladders, trades) = (&mut state.footprints, &state.trades);
    let enabled = state.footprint_enabled;
    for i in 0..trades.len() {
        if i.is_multiple_of(CANCELLATION_CHECK_TRADES) && cancelled() {
            return false;
        }
        if state.backfill_done && i == state.backfill_trade_count {
            boundary = Some(bars.len());
        }
        let first = bars.len();
        let late = fold_print(&mut *builder, ladders, enabled, true, trades, i, &mut bars);
        // Live ingest's rule: a live print's late bars are history.
        if late > 0 && (!state.backfill_done || i >= state.backfill_trade_count) {
            boundary = Some(first + late);
        }
    }
    // Backfill covered every retained trade (no live yet): boundary is the bar list's end.
    if state.backfill_done && boundary.is_none() {
        boundary = Some(bars.len());
    }
    state.builder = builder;
    state.bars = bars;
    state.venue_lead.rebuilt();
    state.refresh_partial();
    state.backfill_boundary = boundary;
    state.bump_series_revision();
    true
}

#[cfg(test)]
#[path = "history_rebuild_tests.rs"]
mod history_rebuild_tests;
