//! The chart's per-bar footprint ladders, kept index-aligned with its bars.
//!
//! [`ChartState`](crate::state::ChartState) owns one [`FootprintSeries`] and
//! feeds it the same trades, in order, as its [`BarBuilder`]: `closed()[i]` is
//! exactly bar `i`'s trades, `partial()` the forming bar's. Whether a bar's closing
//! trade is inside it is read off its `trade_count` (`pending + 1`), not per builder.

use std::ops::Index;

use crate::print_ranges::PrintRanges;
use crate::tick_membership::TickMembership;
use quantick_engine::bar_registry::BarConfiguration;
use quantick_engine::{
    Bar, BarBuilder, BarFootprint, DEFAULT_LEVEL_CAP, DealSample, FootprintBuilder, Trade,
};
use rust_decimal::Decimal;

/// Row width used until the feed reports the instrument's real `price_step` —
/// the same fallback the order-flow capture grid uses, so the two ladders agree.
pub fn default_group() -> Decimal {
    Decimal::new(1, 2) // 0.01
}

/// Per-bar footprint ladders for one chart. See the [module docs](self).
pub struct FootprintSeries {
    builder: FootprintBuilder,
    base_group: Decimal,
    closed: Vec<BarFootprint>,
    /// Trades fed since the last close — the counter the closing-trade
    /// question is answered against.
    pending: u64,
    pub(crate) tick_membership: Option<TickMembership>,
    /// Which prints each bar holds, under every rule and whether or not
    /// ladders are on.
    pub(crate) print_ranges: PrintRanges,
}

pub(crate) fn seed_deal_counter(builder: &mut dyn BarBuilder, samples: &[DealSample]) {
    let Some(input) = builder.deal_counter_input() else {
        return;
    };
    for sample in samples {
        input.observe(*sample);
    }
}

/// Push print `index` of `tape` through `builder`, appending every bar it
/// closed to `bars`, and, with the footprint layer on, fold it into the
/// ladders — unless the builder left it *uncounted*. A deal bar counts
/// nothing before its first reading: such a print belongs to no bar, so it
/// belongs to no ladder either, or the ladders drift off the bars.
/// Returns how many of the bars appended were cut late, from prints the
/// builder held before this one ([`BarBuilder::push_into`]).
pub(crate) fn fold_print<B, T>(
    builder: &mut B,
    footprints: &mut FootprintSeries,
    footprint_enabled: bool,
    canonical: bool,
    tape: &T,
    index: usize,
    bars: &mut Vec<Bar>,
) -> usize
where
    B: BarBuilder + ?Sized,
    T: Index<usize, Output = Trade> + ?Sized,
{
    let trade = &tape[index];
    let uncounted_before = builder.diagnostics().uncounted_trades;
    let pending = builder.partial().map_or(0, |bar| bar.trade_count);
    let first = bars.len();
    let late = builder.push_into(trade, bars);
    let uncounted = builder.diagnostics().uncounted_trades != uncounted_before;
    let closed = &bars[first..];
    if canonical {
        let forming = builder.partial().is_some();
        (footprints.print_ranges).observe(index, uncounted, forming, closed);
    }
    if canonical && let Some(membership) = footprints.tick_membership.as_mut() {
        // Installed only for fixed tick bars, which close at most one bar
        // per print and never late.
        let included = closed
            .first()
            .is_some_and(|bar| bar.trade_count == pending.saturating_add(1));
        membership.observe(!uncounted, !closed.is_empty(), included, trade);
    }
    if footprint_enabled {
        if uncounted {
            // A rollover ended the bar and this print counts for nothing:
            // the ladder closes on what it held, the print folds nowhere.
            for bar in closed {
                footprints.close_without(bar);
            }
        } else {
            footprints.observe(tape, index, closed);
        }
    }
    late
}

impl FootprintSeries {
    /// An empty series bucketing prices into rows `base_group` wide.
    #[must_use]
    pub fn new(base_group: Decimal) -> Self {
        Self {
            builder: FootprintBuilder::new(base_group, DEFAULT_LEVEL_CAP),
            base_group,
            closed: Vec::new(),
            pending: 0,
            tick_membership: None,
            print_ranges: PrintRanges::default(),
        }
    }

    pub(crate) fn for_chart(base_group: Decimal, spec: &BarConfiguration) -> Self {
        let mut series = Self::new(base_group);
        series.reset_membership(spec);
        series
    }

    /// Replay retained prints through the canonical close decision without changing
    /// membership. Deal readings seed the scratch builder before the prints.
    pub(crate) fn refold(
        &mut self,
        spec: BarConfiguration,
        trades: &quantick_engine::trade_tape::TradeTape,
        samples: &[DealSample],
    ) {
        let mut builder = spec.build();
        seed_deal_counter(&mut *builder, samples);
        let mut cut = Vec::new();
        for index in 0..trades.len() {
            fold_print(&mut *builder, self, true, false, trades, index, &mut cut);
            cut.clear();
        }
    }

    /// A full bar rebuild resets source membership and print ranges; ladder
    /// refolds do not.
    /// Only fixed tick bars, which admit every print, keep exact membership.
    pub(crate) fn reset_membership(&mut self, spec: &BarConfiguration) {
        self.tick_membership = TickMembership::applies_to(spec).then(Default::default);
        self.print_ranges.reset();
    }

    /// The row width ladders are captured at, before any per-bar level-cap coarsening.
    #[must_use]
    pub fn base_group(&self) -> Decimal {
        self.base_group
    }

    /// Drop everything and start over at `base_group` — the rebuild
    /// counterpart of [`ChartState::rebuild`](crate::state::ChartState).
    pub fn reset(&mut self, base_group: Decimal) {
        self.builder = FootprintBuilder::new(base_group, DEFAULT_LEVEL_CAP);
        self.base_group = base_group;
        self.closed.clear();
        self.pending = 0;
    }

    /// Fold print `index` of `tape` — the trade the bar builder just
    /// consumed — `closed` being every bar that same push closed, oldest
    /// first. Must be called for every counted print, in order, each at its
    /// own place in `tape`.
    pub fn observe<T>(&mut self, tape: &T, index: usize, closed: &[Bar])
    where
        T: Index<usize, Output = Trade> + ?Sized,
    {
        if closed
            .first()
            .is_some_and(|bar| bar.trade_count < self.pending)
        {
            self.split_held(tape, index, closed);
            return;
        }
        let trade = &tape[index];
        let mut placed = false;
        for bar in closed {
            let closing_trade_included =
                !placed && bar.trade_count == self.pending.saturating_add(1);
            debug_assert!(
                closing_trade_included || bar.trade_count == self.pending,
                "footprint trade counter drifted from the bar builder's"
            );
            if closing_trade_included {
                self.builder.push(trade);
                placed = true;
            }
            // Index alignment with `bars` is the invariant everything
            // downstream indexes by: a bar that summarises no print still
            // gets its (empty) ladder.
            self.closed.push(self.builder.close_or_empty());
            self.pending = 0;
        }
        if !placed {
            // No bar closed, or the last one closed on its boundary: this
            // trade forms the next one.
            self.builder.push(trade);
            self.pending = self.pending.saturating_add(1);
        }
    }

    /// The bars one push cut out of prints already folded into the forming
    /// ladder, which summed them all: each bar takes its count of them,
    /// oldest first, read again from `tape`, and what is left — the closing
    /// trade included — forms the next ladder.
    fn split_held<T>(&mut self, tape: &T, index: usize, closed: &[Bar])
    where
        T: Index<usize, Output = Trade> + ?Sized,
    {
        debug_assert!(
            closed.iter().map(|bar| bar.trade_count).sum::<u64>() <= self.pending + 1,
            "footprint trade counter drifted from the bar builder's"
        );
        let held = usize::try_from(self.pending).unwrap_or(usize::MAX);
        let mut prints = (index.saturating_sub(held)..=index).map(|at| &tape[at]);
        let _summed = self.builder.close();
        for bar in closed {
            let count = usize::try_from(bar.trade_count).unwrap_or(usize::MAX);
            for print in prints.by_ref().take(count) {
                self.builder.push(print);
            }
            self.closed.push(self.builder.close_or_empty());
        }
        self.pending = 0;
        for print in prints {
            self.builder.push(print);
            self.pending = self.pending.saturating_add(1);
        }
    }

    /// Close the ladder for `bar` without folding `trade`: the print that
    /// ended it belongs to no bar — a deal builder left it uncounted — so
    /// the ladder closes on what it held and nothing opens the next one.
    pub fn close_without(&mut self, bar: &Bar) {
        debug_assert!(
            bar.trade_count == self.pending,
            "footprint trade counter drifted from the bar builder's"
        );
        if let Some(ladder) = self.builder.close() {
            self.closed.push(ladder);
        }
        self.pending = 0;
    }

    /// One ladder per closed bar, same indices as `ChartState::bars()`.
    #[must_use]
    pub fn closed(&self) -> &[BarFootprint] {
        &self.closed
    }

    /// The forming bar's ladder, if any trade arrived since the last close.
    #[must_use]
    pub fn partial(&self) -> Option<&BarFootprint> {
        self.builder.partial()
    }
}

#[cfg(test)]
#[path = "footprint_series_tests.rs"]
mod footprint_series_tests;
