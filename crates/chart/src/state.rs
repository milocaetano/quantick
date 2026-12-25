//! Chart state: trades in (backfill + live), bars out — for any bar type.
//!
//! It retains every trade and feeds them through the selected [`BarBuilder`];
//! switching the bar type rebuilds the bars from the retained trades through
//! the same deterministic engine path. It also records where backfilled data
//! ends and live data begins so the two can be labelled honestly.

use crate::bar_progress::BarProgressReading;
pub use quantick_engine::ImbalanceUnit;
use quantick_engine::trade_tape::TradeTape;
use quantick_engine::{
    Bar, BarBuilder, BarBuilderDiagnostics, BarFootprint, DealSample, PriceGrid, Trade,
};
/// The bar vocabulary lives in the engine, one definition for the chart, the
/// backtest and the bot; re-exported here with the imbalance unit beside it.
pub use quantick_engine::{BarKind, BarSpec, MAX_TIME_INTERVAL_MS, MIN_TIME_INTERVAL_MS};
use rust_decimal::Decimal;

use crate::footprint_series::{self, FootprintSeries, fold_print, seed_deal_counter};
mod history_rebuild;
pub use history_rebuild::HistoryRebuild;
mod venue_lead;

/// A drawing's anchor price as a positive [`Decimal`], or `None` when the
/// `f64` has no `Decimal` (NaN, infinite, out of range): a region with no
/// honest bound holds fire rather than being tested at a made-up price.
///
/// Serves a drawing's anchor *prices* (via `pane::strategy_region`), so its
/// floor is its own constant, not the engine's bar-parameter floor
/// ([`DECIMAL_PARAM_FLOOR`](quantick_engine::DECIMAL_PARAM_FLOOR)). For prices
/// the floor is a wart rather than a guard: a region drawn on a negative-valued
/// band (a CVD) has both bounds collapsed onto it.
#[must_use]
pub fn dec_from_f64(x: f64) -> Option<Decimal> {
    use rust_decimal::prelude::FromPrimitive as _;
    /// The smallest positive `Decimal` this conversion produces. It happens to
    /// equal the engine's floor but answers to different callers.
    const POSITIVE_FLOOR: Decimal = Decimal::from_parts(1, 0, 0, false, 8);
    Decimal::from_f64(x).map(|value| value.max(POSITIVE_FLOOR))
}

pub use quantick_engine::bar_registry::BarConfiguration;
/// The engine owns retained selection and rebuild debounce policy.
pub use quantick_engine::bar_selection::BarSelection as SpecSelector;

/// Milliseconds per drag point, shared by both controls so the same gesture
/// moves the same amount wherever it is made. Kept at the fine end of the
/// domain: the bars menu's presets and click-to-type cover the coarse end.
pub use quantick_engine::bar_registry::TIME_INTERVAL_DRAG_SPEED;

/// The bars derived from the retained trade stream, plus the backfill/live
/// boundary, for the currently selected [`BarSpec`].
pub struct ChartState {
    spec: BarConfiguration,
    /// O(1) identity of the current temporal bar partition.
    timeline_revision: u64,
    /// O(1) identity of the closed bars *and their ladders* — see
    /// [`Self::series_revision`].
    series_revision: u64,
    builder: Box<dyn BarBuilder>,
    trades: TradeTape,
    backfill_trade_count: usize,
    backfill_done: bool,
    bars: Vec<Bar>,
    partial: Option<Bar>,
    backfill_boundary: Option<usize>,
    /// Per-bar footprint ladders, index-aligned with `bars`; fed the same
    /// trades the bar builder folds (see [`FootprintSeries`]).
    footprints: FootprintSeries,
    /// The price grid the tape prints on, folded from every trade this chart
    /// has seen. Unconditional: it is a fact about the market, and a consumer
    /// sizing rows needs it before anything is drawn.
    price_grid: PriceGrid,
    /// The first price this chart ever saw, and never a later one: the
    /// magnitude half of the row-sizing rule. Frozen because the sizing it
    /// feeds refolds every retained ladder when it changes. First *seen*, not
    /// first in time: older history paged in through
    /// [`prepend_history`](Self::prepend_history) leaves it standing.
    tape_reference_price: Option<Decimal>,
    /// Whether the ladders are accumulated at all. Off (the default) costs
    /// nothing per trade; enabling refolds the retained trades, losing nothing.
    footprint_enabled: bool,
    /// Every reading of the venue's deal counter this chart has seen,
    /// ascending by time, retained so a rebuild replays them with the trades.
    deal_samples: Vec<DealSample>,
    /// Readings that landed in the series behind the newest without reaching
    /// the live builder: until the next rebuild, anything replaying the series
    /// (the footprint refold) leaves them out too, and cuts where the bars are.
    readings_held: bool,
    /// The venue's history of the first bar's bucket before its first print,
    /// merged into that bar (see [`venue_lead`]).
    venue_lead: venue_lead::VenueLead,
}

impl ChartState {
    #[must_use]
    pub fn new(spec: impl Into<BarConfiguration>) -> Self {
        let spec = spec.into();
        let builder = spec.build();
        Self {
            spec,
            timeline_revision: 0,
            series_revision: 0,
            builder,
            trades: TradeTape::new(),
            backfill_trade_count: 0,
            backfill_done: false,
            bars: Vec::new(),
            partial: None,
            backfill_boundary: None,
            footprints: FootprintSeries::for_chart(footprint_series::default_group(), &spec),
            price_grid: PriceGrid::new(),
            tape_reference_price: None,
            footprint_enabled: false,
            deal_samples: Vec::new(),
            readings_held: false,
            venue_lead: venue_lead::VenueLead::default(),
        }
    }

    /// Hand the chart one reading of the venue's deal counter. Retained and
    /// fed to the builder in one motion, so a later rebuild replays the same
    /// join. Live samples append in time order; an older one (a recorded day
    /// loaded behind the live tape) lands at its place in the series and
    /// reaches the bars at the next rebuild. A reading already held is not
    /// held twice.
    pub fn observe_deals(&mut self, sample: DealSample) {
        match self.deal_samples.last() {
            Some(last) if sample.time_ms < last.time_ms => {
                // Older than the newest held (a bridge restarted with another
                // clock offset). The engine drops a sample going back in time,
                // and the live edge is not re-cut for it: a backwards clock can
                // deliver one per poll for an hour, and a rebuild per reading
                // would freeze the chart. It lands after every reading of its
                // millisecond (the series is ordered by time alone, a run of one
                // millisecond keeps arrival order) unless the run already holds
                // it, and the next rebuild replays it in order. A lower reading
                // at the newest millisecond is fed as any other: the builder
                // reads a small dip as a late poll.
                let at = self
                    .deal_samples
                    .partition_point(|held| held.time_ms <= sample.time_ms);
                let same_ms = self.deal_samples[..at]
                    .iter()
                    .rev()
                    .take_while(|held| held.time_ms == sample.time_ms);
                if !same_ms.into_iter().any(|held| *held == sample) {
                    self.deal_samples.insert(at, sample);
                    self.readings_held = true;
                }
            }
            Some(last) if *last == sample => {}
            _ => {
                self.deal_samples.push(sample);
                if let Some(input) = self.builder.deal_counter_input() {
                    input.observe(sample);
                }
            }
        }
    }

    /// Hand the chart a whole series of readings at once (a recorded day, a
    /// resumed file): one sort and one dedup over the union, never an insert
    /// per reading. The builder is not fed here: a pane cutting by deals is
    /// rebuilt by the caller straight after, and every other rule replays the
    /// retained series on its next switch.
    pub fn observe_deals_batch(&mut self, samples: &[DealSample]) {
        if samples.is_empty() {
            return;
        }
        self.deal_samples.extend_from_slice(samples);
        // By time, and stable: readings sharing a millisecond must replay in
        // the arrival order the live builder saw (a lower one after a higher
        // one is a late poll it ignored); sorted by reading as well, a rebuild
        // would cut where the live edge did not.
        self.deal_samples.sort_by_key(|sample| sample.time_ms);
        // A reading the union holds twice is held once, wherever inside its
        // millisecond's run the repeat landed; the order of the run stays.
        let mut kept: Vec<DealSample> = Vec::with_capacity(self.deal_samples.len());
        for sample in self.deal_samples.drain(..) {
            let repeat = kept
                .iter()
                .rev()
                .take_while(|held| held.time_ms == sample.time_ms)
                .any(|held| *held == sample);
            if !repeat {
                kept.push(sample);
            }
        }
        self.deal_samples = kept;
    }

    /// Start the series over under `spec`, keeping the counter readings: they
    /// are the venue's history, and a reload or replay seek replays prints
    /// that join to the same readings, which nothing on disk may hold.
    pub fn reset_series(&mut self, spec: impl Into<BarConfiguration>) {
        let readings = std::mem::take(&mut self.deal_samples);
        let revision = self.series_revision.saturating_add(1);
        *self = Self::new(spec);
        self.series_revision = revision;
        // Into the fresh builder too, ahead of the prints that will come:
        // the retained series is what a rebuild replays, and the live path
        // feeds the builder as each reading arrives.
        seed_deal_counter(&mut *self.builder, &readings);
        self.deal_samples = readings;
    }

    /// Cut the bars again from the retained prints and readings — after a
    /// recorded day's readings were loaded under prints already folded.
    pub fn rebuild_bars(&mut self) {
        self.rebuild();
    }

    /// The counter readings this chart holds, ascending by time.
    #[must_use]
    pub fn deal_samples(&self) -> &[DealSample] {
        &self.deal_samples
    }

    /// Prints the current rule could place in no bar — a deal bar's prints
    /// before its first counter reading. Zero for every other rule.
    #[must_use]
    pub fn uncounted_trades(&self) -> u64 {
        self.builder.diagnostics().uncounted_trades
    }

    /// Prints the current rule left uncounted, holds while it reads its
    /// price step, or found off the step it froze.
    #[must_use]
    pub fn rule_diagnostics(&self) -> BarBuilderDiagnostics {
        self.builder.diagnostics()
    }

    /// The price step the current rule read off this chart's prints, once it
    /// has one: inferred, never declared by a venue.
    #[must_use]
    pub fn inferred_price_step(&self) -> Option<Decimal> {
        self.builder.inferred_price_step()
    }

    /// Ingest backfilled history (a slice, or another chart's tape) as one
    /// batch — once, before any live trades — then mark the boundary.
    pub fn ingest_backfill<'a>(&mut self, trades: impl IntoIterator<Item = &'a Trade> + Clone) {
        let start = self.trades.len();
        self.trades.extend(trades.clone());
        for trade in trades {
            self.observe_price(trade.price);
        }
        self.backfill_trade_count = self.trades.len();
        self.backfill_done = true;
        for index in start..self.trades.len() {
            fold_print(
                &mut *self.builder,
                &mut self.footprints,
                self.footprint_enabled,
                true,
                &self.trades,
                index,
                &mut self.bars,
            );
        }
        self.backfill_boundary = Some(self.bars.len());
        self.refresh_partial();
        self.bump_series_revision();
    }

    /// Prepend older backfilled history to the front of the retained stream.
    ///
    /// `trades` must be strictly older than everything already retained (the
    /// feed pages backward from the earliest known `agg_id`). Count-based bars
    /// are grouped from the first trade, so this rebuilds the whole series
    /// rather than pretending the existing bars are untouched (data-honesty
    /// rule), and recomputes the backfill/live boundary. Returns how many net
    /// bars were added so the caller can keep the visible window steady.
    pub fn prepend_history(&mut self, trades: &[Trade]) -> usize {
        if trades.is_empty() {
            return 0;
        }
        let bars_before = self.bars.len();
        // Older prints are evidence about the grid like any other: without
        // them a paused replay or a closed market would never correct a grid
        // too wide for the history paged in.
        for trade in trades {
            self.observe_price(trade.price);
        }
        self.trades.prepend(trades);
        self.backfill_trade_count += trades.len();
        self.rebuild();
        self.bars.len().saturating_sub(bars_before)
    }

    /// Ingest one live trade, incrementally (no full rebuild).
    pub fn ingest_live(&mut self, trade: &Trade) {
        self.trades.push(trade.clone());
        self.observe_price(trade.price);
        let first = self.bars.len();
        let late = fold_print(
            &mut *self.builder,
            &mut self.footprints,
            self.footprint_enabled,
            true,
            &self.trades,
            self.trades.len() - 1,
            &mut self.bars,
        );
        if late > 0 {
            // Bars cut late from prints the builder held (Renko's, while it
            // read its step) closed unseen: history, behind the boundary.
            self.backfill_boundary = Some(first + late);
        }
        self.refresh_partial();
        // Live ingest only appends, so the series identity stands
        // ([`Self::series_revision`]).
        self.bump_timeline_revision();
    }

    /// Switch the bar type/parameter, rebuilding all bars from the retained
    /// trades. A no-op if `spec` is unchanged.
    pub fn set_spec(&mut self, spec: impl Into<BarConfiguration>) {
        let spec = spec.into();
        if spec == self.spec {
            return;
        }
        self.spec = spec;
        // A lead was cut for the old spec's bucket.
        self.venue_lead = venue_lead::VenueLead::default();
        self.rebuild();
    }

    /// Fold one print into everything the chart learns from prices alone: the
    /// grid the tape prints on, and the magnitude it prints at. One function so
    /// no ingest path can pick up the grid and forget the magnitude.
    fn observe_price(&mut self, price: Decimal) {
        self.price_grid.observe(price);
        self.tape_reference_price.get_or_insert(price);
    }

    /// Replay every retained trade through a fresh builder for the current spec,
    /// recomputing the bars and the backfill/live boundary.
    fn rebuild(&mut self) {
        history_rebuild::rebuild_until(self, || false);
    }

    fn refresh_partial(&mut self) {
        self.partial = self.builder.partial().cloned();
        self.venue_lead
            .seat(self.spec, &mut self.bars, &mut self.partial);
    }

    fn bump_timeline_revision(&mut self) {
        self.timeline_revision = self.timeline_revision.saturating_add(1);
    }

    /// The closed bars changed: one closed, history was prepended, or the
    /// series was rebuilt. Always bumps the timeline too — a change to the
    /// closed bars is a change to the timeline; never the other way round.
    fn bump_series_revision(&mut self) {
        self.series_revision = self.series_revision.saturating_add(1);
        self.bump_timeline_revision();
    }

    /// Monotonic identity for order-flow projections keyed by these bar bounds.
    #[must_use]
    pub fn timeline_revision(&self) -> u64 {
        self.timeline_revision
    }

    /// Monotonic identity of the closed bars **and their ladders**: the inputs
    /// a range fold reads.
    ///
    /// It moves when those inputs are *rebuilt or shifted* (a spec change, a
    /// page of history, a footprint refold, the initial backfill), and **not**
    /// when a print lands or a bar closes, since live ingest only appends.
    /// [`timeline_revision`](Self::timeline_revision) steps on every print; a
    /// kept fold must key on this one.
    #[must_use]
    pub fn series_revision(&self) -> u64 {
        self.series_revision
    }

    #[must_use]
    pub fn spec(&self) -> &BarConfiguration {
        &self.spec
    }

    #[must_use]
    pub fn bars(&self) -> &[Bar] {
        &self.bars
    }

    #[must_use]
    pub fn partial(&self) -> Option<&Bar> {
        self.partial.as_ref()
    }

    /// The backfill/live divider index: the bars before it are history —
    /// backfilled, or cut late from prints a builder held — the rest live.
    #[must_use]
    pub fn backfill_boundary(&self) -> Option<usize> {
        self.backfill_boundary
    }

    #[must_use]
    pub fn tick_membership(&self) -> Option<&crate::tick_membership::TickMembership> {
        self.footprints.tick_membership.as_ref()
    }

    /// One footprint ladder per closed bar, same indices as [`Self::bars`].
    #[must_use]
    pub fn bar_footprints(&self) -> &[BarFootprint] {
        self.footprints.closed()
    }

    /// The forming bar's footprint ladder, the counterpart of
    /// [`Self::partial`].
    #[must_use]
    pub fn partial_footprint(&self) -> Option<&BarFootprint> {
        self.footprints.partial()
    }

    /// The price magnitude this chart's tape trades at: the first price it
    /// showed (see [the field](Self::tape_reference_price)). [`None`] only
    /// before the first print. Sizing rows needs this beside
    /// [`tape_price_step`](Self::tape_price_step): a tick is still a useless
    /// row where the price dwarfs it (BTCUSDT quotes in cents near $80k).
    #[must_use]
    pub fn tape_reference_price(&self) -> Option<Decimal> {
        self.tape_reference_price
    }

    /// The price grid this chart's tape prints on, once enough prints have
    /// shown one. [`None`] means the tape has not said yet, never "the grid is
    /// fine": a caller sizing rows from this keeps whatever it had.
    #[must_use]
    pub fn tape_price_step(&self) -> Option<Decimal> {
        self.price_grid.step()
    }

    /// The row width footprints are captured at: the capture side of the
    /// round trip whose render side reads [`BarFootprint::group`] off each
    /// ladder, and what the range-profile cache keys on to notice a refold.
    #[must_use]
    pub fn footprint_group(&self) -> Decimal {
        self.footprints.base_group()
    }

    /// Switch footprint accumulation on or off: on refolds the retained trades
    /// so the ladders appear fully populated, off drops them (the trades can
    /// always rebuild them). A no-op when nothing changes.
    pub fn set_footprint_enabled(&mut self, enabled: bool) {
        if enabled == self.footprint_enabled {
            return;
        }
        self.footprint_enabled = enabled;
        if enabled {
            self.refold_footprints(self.footprints.base_group());
        } else {
            self.footprints.reset(self.footprints.base_group());
            self.bump_series_revision();
        }
    }

    /// Re-capture the footprints at row width `group` (normally the
    /// instrument's `price_step`), replaying the retained trades through a
    /// scratch builder of the current spec so the ladders keep the same bar
    /// boundaries; the bars and the timeline revision are untouched. A no-op
    /// when the group is unchanged or not positive; while accumulation is off
    /// only the width is stored, for the refold on enable.
    pub fn set_footprint_group(&mut self, group: Decimal) {
        if group <= Decimal::ZERO || group == self.footprints.base_group() {
            return;
        }
        if self.footprint_enabled {
            self.refold_footprints(group);
        } else {
            self.footprints.reset(group);
            self.bump_series_revision();
        }
    }

    fn refold_footprints(&mut self, group: Decimal) {
        self.bump_series_revision();
        self.footprints.reset(group);
        if self.readings_held {
            self.rebuild();
            return;
        }
        self.footprints
            .refold(self.spec, &self.trades, &self.deal_samples);
    }

    /// Which of [`Self::trades`] each bar holds, and the feed gaps in them.
    #[must_use]
    pub fn print_ranges(&self) -> &crate::print_ranges::PrintRanges {
        &self.footprints.print_ranges
    }

    /// Hold the feed gaps the tab remembers; whether they changed
    /// ([`PrintRanges::note_gaps`](crate::print_ranges::PrintRanges::note_gaps)).
    pub fn note_feed_gaps(&mut self, gaps: &[(i64, i64)], whole_from_ms: Option<i64>) -> bool {
        self.footprints.print_ranges.note_gaps(gaps, whole_from_ms)
    }

    /// Say whether a script reads prints; whether that changed.
    pub fn want_prints(&mut self, wanted: bool) -> bool {
        self.footprints.print_ranges.want(wanted)
    }

    /// Every trade this chart still holds, oldest first — what a rebuild
    /// replays, and what a second view of the same market is seeded from.
    #[must_use]
    pub fn trades(&self) -> &TradeTape {
        &self.trades
    }

    /// How many of [`Self::trades`] arrived as backfilled history rather than
    /// live. Seeding another chart needs this: a trade that was streamed live
    /// must not become "history" just because the second view opened late.
    #[must_use]
    pub fn backfill_trade_count(&self) -> usize {
        self.backfill_trade_count
    }

    /// When the bar in chart slot `index` opened: a closed bar, or the forming
    /// bar in the slot right after them. Market time survives a rebuild where
    /// indices do not, so this is how a caller remembers where the user was
    /// looking across one. `None` for a slot the series has not got.
    #[must_use]
    pub fn slot_open_time(&self, index: usize) -> Option<i64> {
        quantick_engine::bar_timeline::BarTimeline::new(&self.bars, self.partial.as_ref())
            .slot_open_time(index)
    }

    /// The slot showing market time `timestamp_ms`: the newest bar that opened
    /// at or before it, or slot 0 when the whole series is younger than it.
    /// A binary search over non-decreasing open times; the forming bar counts
    /// as the slot after the closed ones, matching [`Self::slot_open_time`].
    /// `None` when there is no series to point into.
    #[must_use]
    pub fn slot_at_time(&self, timestamp_ms: i64) -> Option<usize> {
        quantick_engine::bar_timeline::BarTimeline::new(&self.bars, self.partial.as_ref())
            .slot_at_time(timestamp_ms)
    }

    /// How far the forming bar is from closing, with the market clock at
    /// `clock_ms` ([`crate::bar_progress::read`]): straight from the builder
    /// that owns the closing rule, never re-derived here.
    #[must_use]
    pub fn bar_progress_at(&self, clock_ms: Option<i64>) -> Option<BarProgressReading> {
        crate::bar_progress::read(self.builder.as_ref(), &self.spec, clock_ms)
    }
}

#[cfg(test)]
mod bar_spec_parity_tests;

#[cfg(test)]
mod renko_tests;

#[cfg(test)]
mod tape_identity_tests;

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;
