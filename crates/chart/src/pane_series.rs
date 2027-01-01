//! Composed venue-prefix and trade-series coordinates, shared by pane readers.
use crate::state::{ChartState, SpecSelector};
use crate::viewport::Viewport;
use quantick_chart_interaction::drawing_model::ChartPoint;
use quantick_indicators::FootprintBar;
use quantick_indicators::script_flow::{BarPrints, Prints, PrintsMissing};
use std::ops::Range;
use std::sync::Arc;

/// How many of the newest bars a tick, volume or renko chart averages, open
/// to next open, to project a time for an anchor dropped past its newest bar.
/// Enough to ride out one burst of prints, few enough to follow today's pace.
pub const PROJECTION_WINDOW_BARS: usize = 20;

impl ChartState {
    /// Make the closed footprint bars beside the frame, for the indicators'
    /// replay once this recut lands: millions of them hold a frame over a
    /// second. `false` when cancelled.
    pub(crate) fn make_replay(&mut self, mut cancelled: impl FnMut() -> bool) -> bool {
        let count = self.bars().len();
        // Room for the bars closed while the recut catches up, so adding
        // them does not move the whole list in the frame.
        let mut made = Vec::with_capacity(count + count / 64 + 1024);
        let spec = SpecSelector::new(*self.spec());
        let series = PaneSeriesRead {
            history_prefix: &[],
            state: self,
            spec: &spec,
        };
        for index in 0..count {
            if index.is_multiple_of(4096) && cancelled() {
                return false;
            }
            made.push(series.footprint_bar(index));
        }
        self.replay = Some((self.series_revision(), made));
        true
    }

    /// The bars a recut made for the replay, once, unless the series was cut
    /// or folded again since; empty otherwise.
    pub fn take_replay(&mut self) -> Vec<FootprintBar> {
        match self.replay.take() {
            Some((revision, made)) if revision == self.series_revision() => made,
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PaneSeriesRead<'a> {
    pub history_prefix: &'a [quantick_engine::Bar],
    pub state: &'a ChartState,
    /// The rule the trader selected. The bars here are cut by
    /// [`ChartState::spec`], which lags it while a switch is being cut.
    pub spec: &'a SpecSelector,
}

impl<'a> PaneSeriesRead<'a> {
    /// The slot of a bar that covers only *part* of the interval it occupies,
    /// when there is one: the tape's first bar opens on its first print, inside
    /// the interval, and the venue candle covering it was dropped at the seam
    /// (`trim_to_seam`). No volume is invented; the profile says the bar is
    /// partly covered and lets the trader judge it.
    ///
    /// `None` for a pane that does not cut by time, and for a first bar that
    /// opens exactly on its boundary.
    pub fn partial_bucket_slot(&self) -> Option<usize> {
        let interval = self.state.spec().time_interval_ms()?;
        // The first print, not the bar's open: a venue lead in front of it
        // completes the candle, never the prints a ladder folds.
        let first = self.state.first_print_open_ms()?;
        let opens_inside =
            quantick_engine::time_bucket::time_bucket_start(first, interval) != first;
        opens_inside.then(|| self.seam_slot())
    }
    /// The slot whose bar *covers* market time `ms`, or `None` when this
    /// pane's tape does not reach that instant at all.
    ///
    /// [`Self::slot_at_time`] clamps at both ends and `slot_of_time` refuses
    /// only the old end, since a drawing may point into the future; this one
    /// refuses both, because outside the window the pane holds
    /// ([`Self::covered_window`]) the tape cannot prove a fill happened, and a
    /// mark on the wrong bar is worse than no mark. The list is meant to stay
    /// at three.
    ///
    /// One instant per call: a caller testing many instants (the trade paint)
    /// takes `covered_window` itself and compares against its two ends.
    pub fn covering_slot_at_time(&self, ms: i64) -> Option<usize> {
        let (oldest, newest) = self.covered_window()?;
        if ms < oldest || ms > newest {
            return None;
        }
        self.slot_at_time(ms)
    }
    /// The stretch of market time this pane's bars cover, both ends
    /// inclusive: the oldest bar's open (the venue prefix's first candle when
    /// there is one) to the newest bar's last print. `None` with no bars.
    pub fn covered_window(&self) -> Option<(i64, i64)> {
        let newest = self
            .state
            .partial()
            .or_else(|| self.state.bars().last())
            .or_else(|| self.history_prefix.last())
            .map(|bar| bar.close_time)?;
        Some((self.slot_open_time(0)?, newest))
    }
    /// The market time under the right edge of the candles' pane, or `None`
    /// while the view follows live (the right edge is the newest bar by
    /// definition, so there is nothing to remember) or when there are no bars.
    pub fn right_edge_time(&self, viewport: &crate::viewport::Viewport) -> Option<i64> {
        if viewport.follows_live() {
            return None;
        }
        let slots = self.slots();
        let (slot, _) =
            quantick_chart_interaction::pane_history::HistoryState::edge_anchor(viewport, slots);
        self.slot_open_time(slot)
    }
    /// Every closed bar shown, prefix first, so indicator rebuilds span venue history.
    pub fn closed_bars(&self) -> Vec<quantick_engine::Bar> {
        let mut bars = Vec::with_capacity(self.closed_slots());
        bars.extend_from_slice(self.history_prefix);
        bars.extend_from_slice(self.state.bars());
        bars
    }
    /// [`Self::closed_bars`] with footprint summaries and prints, for the
    /// indicators. Venue candles carry neither, so their `poc` reads `na`.
    pub fn closed_footprint_bars(&self) -> Vec<FootprintBar> {
        self.closed_footprint_bars_after(Vec::new())
    }
    /// [`Self::closed_footprint_bars`], keeping `made`, the engine's first
    /// ones as [`ChartState::take_replay`] hands them over.
    pub fn closed_footprint_bars_after(&self, mut made: Vec<FootprintBar>) -> Vec<FootprintBar> {
        let rest = made.len()..self.state.bars().len();
        let candles = self.history_prefix.iter().map(|candle| {
            let mut bar = FootprintBar::from(candle.clone());
            bar.flow.prints = Prints::Missing(PrintsMissing::Candle);
            bar
        });
        let mut bars = if self.history_prefix.is_empty() && !made.is_empty() {
            made
        } else {
            let mut bars = Vec::with_capacity(self.closed_slots());
            bars.extend(candles);
            bars.append(&mut made);
            bars
        };
        bars.extend(rest.map(|index| self.footprint_bar(index)));
        bars
    }
    /// The engine's closed bar `index` with its footprint summary, its
    /// prints and whether a feed gap touches it. While footprints are off
    /// there is no ladder and `poc` reads `na`.
    ///
    /// # Panics
    ///
    /// If `index` is not one of the engine's closed bars.
    pub fn footprint_bar(&self, index: usize) -> FootprintBar {
        let ladder = self.state.bar_footprints().get(index);
        let bars = self.state.bars();
        let mut bar = FootprintBar::new(bars[index].clone(), ladder);
        if let Some(prints) = self.state.print_ranges().closed(index) {
            let after = index.checked_sub(1).and_then(|prev| self.closer_ms(prev));
            let through = self.closer_ms(index).unwrap_or(bar.bar.close_time);
            let through = through.max(bar.bar.close_time);
            self.attach_prints(&mut bar, prints, after, through);
        }
        bar
    }
    pub fn partial_footprint_bar(&self) -> Option<FootprintBar> {
        let ladder = self.state.partial_footprint();
        let partial = self.state.partial()?;
        let mut bar = FootprintBar::new(partial.clone(), ladder);
        let prints = self.state.print_ranges().forming(self.state.trades().len());
        let after = (self.state.bars().len().checked_sub(1)).and_then(|last| self.closer_ms(last));
        self.attach_prints(&mut bar, prints, after, partial.close_time);
        Some(bar)
    }
    /// When the print that closed bar `index` was stamped.
    fn closer_ms(&self, index: usize) -> Option<i64> {
        let at = self.state.print_ranges().closer(index)?;
        self.state.trades().get(at).map(|trade| trade.timestamp_ms)
    }
    /// Give `bar` the tape's prints at `positions` and whether a feed gap
    /// touches the time it answers for: after the previous bar's closing
    /// print (`after_ms`, else from its open) through `through_ms`.
    fn attach_prints(
        &self,
        bar: &mut FootprintBar,
        positions: (Range<usize>, &[usize]),
        after_ms: Option<i64>,
        through_ms: i64,
    ) {
        let ranges = self.state.print_ranges();
        if ranges.wanted() {
            let (span, skipped) = positions;
            let tape = self.state.trades();
            let span = span.start.min(tape.len())..span.end.min(tape.len());
            let (first, total) = (span.start, span.len().saturating_sub(skipped.len()));
            // A bar merged with a venue candle holds more than its prints.
            bar.flow.prints = if u64::try_from(total) == Ok(bar.bar.trade_count) {
                let trades = (tape.range(span).enumerate())
                    .filter(|(at, _)| skipped.binary_search(&(first + at)).is_err())
                    .map(|(_, trade)| trade);
                Prints::Given(Arc::new(BarPrints::of(trades, total)))
            } else {
                Prints::Missing(PrintsMissing::Candle)
            };
        }
        let after = after_ms.unwrap_or(bar.bar.open_time);
        bar.flow.gap = ranges.gap_in(after, through_ms);
    }
    pub fn history_view_anchor(
        &self,
        viewport: &crate::viewport::Viewport,
    ) -> (Option<i64>, f32, usize) {
        let slots = self.slots();
        let (_, offset) =
            quantick_chart_interaction::pane_history::HistoryState::edge_anchor(viewport, slots);
        (self.right_edge_time(viewport), offset, slots)
    }
    /// How many bar slots the chart draws: the venue prefix, the closed bars
    /// the engine cut from trades, and the forming one after them.
    pub fn slots(&self) -> usize {
        self.closed_slots() + usize::from(self.state.partial().is_some())
    }

    /// Slots holding a *closed* bar — everything before the forming one.
    pub fn closed_slots(&self) -> usize {
        self.history_prefix.len() + self.state.bars().len()
    }

    /// The slot the trade-derived series starts at: the seam between venue
    /// candles and bars this app built from prints.
    pub fn seam_slot(&self) -> usize {
        self.history_prefix.len()
    }

    /// The closed bar in `slot`, from whichever series owns it.
    pub fn closed_bar(&self, slot: usize) -> Option<&'a quantick_engine::Bar> {
        self.history_prefix
            .get(slot)
            .or_else(|| self.state.bars().get(slot - self.history_prefix.len()))
    }

    /// When the bar in `slot` opened, across both series and the forming bar.
    ///
    /// Past the prefix this is the engine's own answer, shifted by the prefix.
    pub fn slot_open_time(&self, slot: usize) -> Option<i64> {
        match self.history_prefix.get(slot) {
            Some(bar) => Some(bar.open_time),
            None => self.state.slot_open_time(slot - self.seam_slot()),
        }
    }

    /// The slot showing market time `ms`, across both series. The seam rule
    /// keeps `open_time` non-decreasing across the join, so engine bars answer
    /// via the engine shifted by the prefix, and earlier times by a prefix search.
    pub fn slot_at_time(&self, ms: i64) -> Option<usize> {
        let seam = self.seam_slot();
        if seam == 0 {
            return self.state.slot_at_time(ms);
        }
        if self
            .state
            .bars()
            .first()
            .or_else(|| self.state.partial())
            .is_some_and(|bar| bar.open_time <= ms)
        {
            return self.state.slot_at_time(ms).map(|slot| slot + seam);
        }
        let after = self
            .history_prefix
            .partition_point(|bar| bar.open_time <= ms);
        Some(after.saturating_sub(1))
    }

    /// Where a market instant sits on this pane's series, as a fractional
    /// slot at bar centres: the strict answer, behind re-anchoring and every
    /// edit arriving from another pane. `None` means the series does not reach
    /// the instant at all.
    ///
    /// Deliberately not `ChartPane::reproject`, which clamps to the nearest
    /// edge for painting; this one is asked before the store is written, where
    /// a clamp would silently move the trader's mark onto unrelated data. Also
    /// not `covering_slot_at_time`: a drawing may point past the newest bar, a
    /// fill may not.
    pub fn slot_of_time(&self, time: i64) -> Option<f32> {
        // Past the newest bar first: on a time chart that space has an exact
        // clock, and asking `slot_at_time` there would clamp a future anchor
        // onto the right edge instead of letting it run on.
        if let Some(future) = self.future_slot_at_time(time) {
            return Some(future + 0.5);
        }
        // Before the first bar this pane holds, `slot_at_time` would clamp to
        // slot 0, a bar the anchor has nothing to do with. `None` is what the
        // off-series fade and the refused drag both read.
        if self.slot_open_time(0).is_some_and(|first| time < first) {
            return None;
        }
        let slots = self.slots();
        let slot = self.slot_at_time(time)?.min(slots.checked_sub(1)?);
        #[allow(clippy::cast_precision_loss)]
        Some(slot as f32 + 0.5)
    }

    /// [`Self::slot_of_time`] for an anchor's time, `projected` as its
    /// [`ChartPoint::time_projected`] says: a projected time past the newest bar
    /// of a chart that does not cut by time goes where its pace puts it
    /// ([`Self::projected_slot_at_time`]); an exact one never does.
    pub fn slot_of_anchor(&self, time: i64, projected: bool) -> Option<f32> {
        let ahead = projected.then(|| self.projected_slot_at_time(time));
        let ahead = ahead.flatten().map(|slot| slot + 0.5);
        ahead.or_else(|| self.slot_of_time(time))
    }

    /// Where an instant later than this pane's newest bar falls, as a
    /// fractional slot past the end. `None` unless the pane's bars run on a
    /// fixed interval — see [`Self::anchor_time`] for why a tick chart has no
    /// exact answer here, and [`Self::projected_slot_at_time`] for its estimate.
    pub fn future_slot_at_time(&self, time: i64) -> Option<f32> {
        let interval = self.state.spec().time_interval_ms()?;
        let last = self.slots().checked_sub(1)?;
        let last_open = self.slot_open_time(last)?;
        if let Some(law) = calendar_law(interval) {
            // Whole buckets ahead by the calendar, then how far into its own
            // bucket the instant sits — a month is as long as it is.
            let buckets = law.index(time) - law.index(last_open);
            if buckets < 1 {
                return None;
            }
            let start = law.start(time);
            let length = law.end(start) - start;
            #[allow(clippy::cast_precision_loss)]
            return Some(
                last as f32 + buckets as f32 + (time - start) as f32 / length.max(1) as f32,
            );
        }
        let ahead = time.checked_sub(last_open)?;
        if ahead < interval {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        Some(last as f32 + ahead as f32 / interval as f32)
    }

    /// The market time behind a fractional bar slot, for anchors that may have
    /// to be re-expressed on another pane.
    /// Exact or nothing: past the newest bar of a tick, volume or renko chart
    /// there is no clock and this answers `None` ([`Self::stamp`] projects one).
    pub fn anchor_time(&self, bar: f32) -> Option<i64> {
        let slot = Viewport::slot_of(bar)?;
        let slots = self.slots();
        if slot < slots {
            return self.slot_open_time(slot);
        }
        // Past the newest bar, where traders often draw: one fixed interval per
        // slot, or the bucket law for calendar intervals (February, then 1 March).
        let interval = self.state.spec().time_interval_ms()?;
        let last = slots.checked_sub(1)?;
        let ahead = i64::try_from(slot - last).ok()?;
        let last_open = self.slot_open_time(last)?;
        if let Some(law) = calendar_law(interval) {
            return Some(law.step(last_open, ahead));
        }
        last_open.checked_add(ahead.checked_mul(interval)?)
    }

    /// Name the market time behind `point`'s slot as the trader places or moves
    /// it: [`Self::anchor_time`] where exact; past the newest bar of a chart that
    /// does not cut by time, a time projected at [`Self::projected_bar_ms`] per
    /// slot from [`Self::projection_origin`], marked
    /// [`ChartPoint::time_projected`] so the drawing can say so.
    pub fn stamp(&self, point: &mut ChartPoint) {
        point.time_ms = self.anchor_time(point.bar);
        point.time_projected = false;
        if point.time_ms.is_some() || self.cuts_by_time() {
            return;
        }
        let projected = Viewport::slot_of(point.bar).and_then(|slot| {
            let (last, origin, step) = self.projection_origin()?;
            let ahead = i64::try_from(slot.checked_sub(last)?).ok()?;
            origin.checked_add(ahead.checked_mul(step)?)
        });
        point.time_projected = projected.is_some();
        point.time_ms = projected;
    }

    /// The newest slot, the instant a projection counts from and its step:
    /// the newest bar's open, or one step before its latest print once that
    /// bar has run longer than a step, so the first slot past it is never
    /// timed before a print the chart already shows.
    fn projection_origin(&self) -> Option<(usize, i64, i64)> {
        let last = self.slots().checked_sub(1)?;
        let step = self.projected_bar_ms()?;
        let open = self.slot_open_time(last)?;
        let latest = self.candle_at_slot(last).map_or(open, |bar| bar.close_time);
        Some((last, open.max(latest.saturating_sub(step)), step))
    }

    /// The inverse of [`Self::stamp`]'s projection: where an instant later
    /// than the newest bar of a chart that does not cut by time falls, at
    /// [`Self::projected_bar_ms`] per slot. `None` on a time chart, inside
    /// the newest bar, and while the pane has too few bars to project. Only
    /// a time flagged projected takes it ([`Self::slot_of_anchor`]).
    pub fn projected_slot_at_time(&self, time: i64) -> Option<f32> {
        if self.cuts_by_time() {
            return None;
        }
        let (last, origin, step) = self.projection_origin()?;
        let ahead = time.checked_sub(origin)?;
        #[allow(clippy::cast_precision_loss)]
        (ahead >= step).then(|| last as f32 + ahead as f32 / step as f32)
    }

    /// Whether the bars run on a fixed interval, so the time past the newest
    /// one is the clock's and never a projection.
    pub fn cuts_by_time(&self) -> bool {
        self.state.spec().time_interval_ms().is_some()
    }

    /// Up to when a projected anchor time is an instant a re-cut looks up:
    /// every one where the bars [`Self::cuts_by_time`], and elsewhere those
    /// the newest bar opened at or after. A later one is still a guess at a
    /// pace, kept by its distance past the end. `i64::MIN` with no bars.
    pub fn projected_dated_until(&self) -> i64 {
        if self.cuts_by_time() {
            return i64::MAX;
        }
        let last = self.slots().checked_sub(1);
        let open = last.and_then(|last| self.slot_open_time(last));
        open.unwrap_or(i64::MIN)
    }

    /// The mean time one bar of the trade-built series took over the newest
    /// [`PROJECTION_WINDOW_BARS`], open to next open, in milliseconds: the
    /// step a projected time past the newest bar takes. `None` with fewer
    /// than two bars, or with no time between them.
    pub fn projected_bar_ms(&self) -> Option<i64> {
        let last = self.slots().checked_sub(1)?;
        let first = last
            .saturating_sub(PROJECTION_WINDOW_BARS)
            .max(self.seam_slot());
        let bars = i64::try_from(last.checked_sub(first)?).ok()?;
        let span = self.slot_open_time(last)? - self.slot_open_time(first)?;
        (bars > 0 && span > 0).then(|| (span / bars).max(1))
    }

    /// The candle behind a slot, the forming bar included — the one lookup
    /// every candle-reading snap shares.
    pub fn candle_at_slot(&self, slot: usize) -> Option<&'a quantick_engine::Bar> {
        self.closed_bar(slot)
            .or_else(|| (slot == self.closed_slots()).then(|| self.state.partial())?)
    }

    /// The last `want` closed bars of the live series — never venue-prefix
    /// candles, whose bodies measure another ruler — for warming a strategy
    /// trigger at arm or re-arm time.
    pub fn warmup_bars(&self, want: usize) -> Vec<quantick_engine::Bar> {
        let slots = self.slots();
        let first_live = self.seam_slot();
        (slots.saturating_sub(want).max(first_live)..slots)
            .filter_map(|slot| self.closed_bar(slot).cloned())
            .collect()
    }
}

/// The bucket law of a calendar interval — Monday weeks or months — whose
/// empty future slots step by the calendar rather than by a fixed length.
fn calendar_law(interval_ms: i64) -> Option<quantick_engine::time_bucket::TimeBucketLaw> {
    quantick_engine::time_bucket::TimeBucketLaw::of(interval_ms).filter(|law| law.is_calendar())
}

/// The bar under the pointer, and the instant it opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerBar {
    /// The slot, in the pane's composed slot space (venue prefix included).
    pub slot: usize,
    /// When that bar opened, in Unix milliseconds.
    pub open_time_unix_ms: i64,
    /// The pane's time interval, when it cuts by time: a calendar one tags
    /// the date rather than the clock.
    pub interval_ms: Option<i64>,
}

impl PaneSeriesRead<'_> {
    pub fn pointer_bar(
        &self,
        viewport: &Viewport,
        x: f32,
        history_right: f32,
        total: usize,
    ) -> Option<PointerBar> {
        if total == 0 || x > history_right {
            return None;
        }
        let slot = viewport.slot_at_x(x, history_right, total)?;
        Some(PointerBar {
            slot,
            open_time_unix_ms: self.slot_open_time(slot)?,
            interval_ms: self.state.spec().time_interval_ms(),
        })
    }
}

#[cfg(test)]
#[path = "pane_series_tests.rs"]
mod tests;
