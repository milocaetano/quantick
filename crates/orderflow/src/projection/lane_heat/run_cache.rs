//! The exact lane's depth runs, held between passes in time coordinates.
//!
//! The book before its newest change is final: a run that closes keeps its
//! quantity up to its end, and a new one starts at or after the newest
//! change. So the runs that end before it are held once settled, and a pass
//! sweeps only the stretch from there to the live edge, stitching the run
//! that crosses it to the one held open.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::grouping::{EffectiveGrouping, GroupingWindow, VisualLiquidityRun, sweep_grouped_runs};
use crate::history::{CoverageSegment, LiquidityHistory};
use quantick_orderbook::BookSide;

/// A visual range: generation, ask side, lower edge.
type Range = (u64, bool, Decimal);
/// A run's place in the sweep's order: start, end, then its range.
type Order = (i64, i64, u64, bool, Decimal);
/// A settled run's place in the cell cap's order: biggest quantity first,
/// then generation, bucket and start (where its band begins), then end and
/// side, the order the sweep lists two runs that tie on all of those.
pub(super) type Rank = (Reverse<Decimal>, u64, Decimal, i64, i64, bool);

/// The lane's runs ([`sweep_grouped_runs`] over the window), kept between
/// passes so a pass sweeps only what changed since the last one.
#[derive(Debug, Default)]
pub(crate) struct LaneRuns {
    /// Capture and visual widths the runs were swept at.
    widths: Option<(Decimal, Decimal)>,
    /// The prices held: the window's when swept whole, and as much again
    /// above and below, so a window moving inside them continues.
    band: (Decimal, Decimal),
    /// The history's runs closed, evicted and created, its archive and its
    /// open levels when last read.
    seen: [u64; 5],
    /// Every range's quantity before this instant is final.
    frontier_ms: i64,
    /// Runs ending at or before this were dropped; an earlier window refolds.
    pruned_through_ms: i64,
    /// Runs ending before the frontier, in the band.
    settled: BTreeMap<Order, Decimal>,
    /// Each range's run reaching the frontier: its start and quantity.
    open: BTreeMap<Range, (i64, Decimal)>,
    /// The swept runs not settled: those reaching the frontier or after it.
    live: Vec<(Order, Decimal)>,
    /// The settled runs in the cap's order.
    ranked: std::collections::BTreeSet<Rank>,
    /// How many settled runs each bucket holds.
    per_bucket: BTreeMap<Decimal, usize>,
    /// How many passes swept the whole window.
    #[cfg(test)]
    refolds: usize,
}

impl LaneRuns {
    /// The runs [`sweep_grouped_runs`] draws over `window` from the history's
    /// runs intersecting it, sweeping only the stretch since the last pass.
    #[cfg(test)]
    pub(super) fn project(
        &mut self,
        history: &LiquidityHistory,
        grouping: EffectiveGrouping,
        window: GroupingWindow,
    ) -> Vec<VisualLiquidityRun> {
        match self.advance(history, grouping, window) {
            Ok(()) => self.runs(window, grouping.bucket_width, false),
            Err(runs) => runs,
        }
    }

    /// Bring the held runs to `window`. `Err` carries the window's runs
    /// when they are not held: an empty window, or one under the retention
    /// floor, which clips runs the history no longer hands out (the lane
    /// never asks for one).
    pub(super) fn advance(
        &mut self,
        history: &LiquidityHistory,
        grouping: EffectiveGrouping,
        window: GroupingWindow,
    ) -> Result<(), Vec<VisualLiquidityRun>> {
        let render_end = window.end_ms.min(window.open_run_end_ms);
        if window.end_ms <= window.start_ms
            || window.price_high <= window.price_low
            || grouping.bucket_width <= Decimal::ZERO
            || render_end < window.start_ms
        {
            return Err(Vec::new());
        }
        if history
            .retention_start_ms()
            .is_some_and(|retained| retained > window.start_ms)
        {
            return Err(sweep(history, grouping, window));
        }
        let widths = (history.config().price_grouping, grouping.bucket_width);
        let seen = counts(history);
        if !self.continues(history, widths, seen, window, render_end) {
            #[cfg(test)]
            let refolds = self.refolds + 1;
            let height = window.price_high - window.price_low;
            *self = Self {
                widths: Some(widths),
                band: (window.price_low - height, window.price_high + height),
                frontier_ms: window.start_ms,
                pruned_through_ms: window.start_ms,
                #[cfg(test)]
                refolds,
                ..Self::default()
            };
        }
        self.seen = seen;
        self.prune(window.start_ms);
        let stitched = self.stitch(history, grouping, window);
        let frontier_ms = history
            .latest_book_ms()
            .map_or(self.frontier_ms, |latest| latest.min(render_end))
            .max(self.frontier_ms);
        self.settle(stitched, frontier_ms);
        Ok(())
    }

    /// The settled runs in the cap's order. Each ends after the window's
    /// start and before its end; one that starts before the window's start
    /// is clipped there, so it is among [`Self::runs`]' fresh ones.
    pub(super) fn ranked(&self) -> impl Iterator<Item = &Rank> {
        self.ranked.iter()
    }

    /// The buckets of the settled runs starting before `start_ms`.
    pub(super) fn buckets_starting_before(&self, start_ms: i64) -> impl Iterator<Item = Decimal> {
        self.settled
            .range(..(start_ms, i64::MIN, 0, false, Decimal::MIN))
            .map(|(order, _)| order.4)
    }

    /// How many settled runs each bucket in `(low, high)` holds.
    pub(super) fn held_between(
        &self,
        low: Decimal,
        high: Decimal,
    ) -> impl Iterator<Item = (&Decimal, &usize)> {
        use std::ops::Bound::Excluded;
        self.per_bucket.range((Excluded(low), Excluded(high)))
    }

    /// Whether the history since the last pass only closed, opened and
    /// evicted (none of what the window shows) runs.
    fn continues(
        &self,
        history: &LiquidityHistory,
        widths: (Decimal, Decimal),
        seen: [u64; 5],
        window: GroupingWindow,
        render_end: i64,
    ) -> bool {
        let start_ms = window.start_ms;
        let delta = |index: usize| i128::from(seen[index]) - i128::from(self.seen[index]);
        // A reset or a regroup clears the archive or the open levels without
        // closing or evicting them.
        let archive = delta(3) == delta(0) - delta(1);
        let open = delta(4) == delta(2) - delta(0);
        self.widths == Some(widths)
            && self.band.0 <= window.price_low
            && window.price_high <= self.band.1
            && archive
            && open
            && history
                .runs_evicted_through_ms()
                .is_none_or(|evicted| evicted <= start_ms)
            && (self.pruned_through_ms..self.frontier_ms).contains(&start_ms)
            && render_end >= self.frontier_ms
    }

    /// Drop the runs a window starting at `start_ms` no longer shows.
    fn prune(&mut self, start_ms: i64) {
        let gone: Vec<(Order, Decimal)> = self
            .settled
            .range(..(start_ms, i64::MIN, 0, false, Decimal::MIN))
            .filter(|(order, _)| order.1 <= start_ms)
            .map(|(order, quantity)| (*order, *quantity))
            .collect();
        for (order, quantity) in gone {
            self.settled.remove(&order);
            self.ranked.remove(&rank_of(&order, quantity));
            if let Some(count) = self.per_bucket.get_mut(&order.4) {
                *count -= 1;
                if *count == 0 {
                    self.per_bucket.remove(&order.4);
                }
            }
        }
        self.pruned_through_ms = start_ms;
    }

    /// The runs from the frontier on, each run held open there continued
    /// from its start, sorted.
    fn stitch(
        &self,
        history: &LiquidityHistory,
        grouping: EffectiveGrouping,
        window: GroupingWindow,
    ) -> Vec<(Order, Decimal)> {
        // The window's own read takes the open runs only when the book
        // changed after its start; from the frontier, which can be the
        // newest change, they are taken as that read takes them.
        let open_shown = history
            .latest_book_ms()
            .is_some_and(|latest| latest > window.start_ms);
        let runs = history
            .runs_intersecting(self.frontier_ms, window.end_ms)
            .filter(|run| run.end_ms.is_some())
            .chain(history.open_runs().filter(|_| open_shown));
        let tail = sweep_grouped_runs(
            runs,
            std::iter::empty::<&CoverageSegment>(),
            grouping,
            GroupingWindow {
                start_ms: self.frontier_ms,
                price_low: self.band.0,
                price_high: self.band.1,
                ..window
            },
        );
        let mut open = self.open.clone();
        let mut stitched: Vec<(Order, Decimal)> = tail
            .runs
            .into_iter()
            .map(|run| {
                let range = (run.generation, run.side == BookSide::Ask, run.price_bucket);
                let start_ms = match open.get(&range) {
                    Some(&(start_ms, quantity))
                        if run.start_ms == self.frontier_ms && quantity == run.quantity =>
                    {
                        open.remove(&range);
                        start_ms
                    }
                    _ => run.start_ms,
                };
                (
                    (start_ms, run.end_ms, range.0, range.1, range.2),
                    run.quantity,
                )
            })
            .collect();
        // A run held open that the sweep does not continue ends at the frontier.
        stitched.extend(open.into_iter().map(|(range, (start_ms, quantity))| {
            (
                (start_ms, self.frontier_ms, range.0, range.1, range.2),
                quantity,
            )
        }));
        stitched.sort_unstable_by_key(|(order, _)| *order);
        stitched
    }

    /// The held runs clipped to `window`, in the sweep's order. With
    /// `fresh_only`, only the runs not [`Self::ranked`] in place: the live
    /// ones and the settled ones the window's start clips.
    pub(super) fn runs(
        &self,
        window: GroupingWindow,
        width: Decimal,
        fresh_only: bool,
    ) -> Vec<VisualLiquidityRun> {
        let render_end = window.end_ms.min(window.open_run_end_ms);
        // A range shows when it reaches into the prices: `bucket + width > low`.
        let lowest = window.price_low - width;
        let clipped = |order: &Order, quantity: Decimal| {
            let start_ms = order.0.max(window.start_ms);
            let end_ms = order.1.min(render_end);
            (end_ms > start_ms && order.4 > lowest && order.4 < window.price_high).then_some(
                VisualLiquidityRun {
                    generation: order.2,
                    side: if order.3 {
                        BookSide::Ask
                    } else {
                        BookSide::Bid
                    },
                    price_bucket: order.4,
                    quantity,
                    start_ms,
                    end_ms,
                },
            )
        };
        // Settled and live runs are each held sorted; clipping moves only
        // the few that start before the window.
        let mut moved = Vec::new();
        let mut keep = |runs: &mut Vec<VisualLiquidityRun>, order: &Order, quantity| {
            if let Some(run) = clipped(order, quantity) {
                if run.start_ms == order.0 {
                    runs.push(run);
                } else {
                    moved.push(run);
                }
            }
        };
        let held = if fresh_only {
            self.settled
                .range(..(window.start_ms, i64::MIN, 0, false, Decimal::MIN))
        } else {
            self.settled.range(..)
        };
        let mut settled = Vec::with_capacity(if fresh_only { 0 } else { self.settled.len() });
        for (order, &quantity) in held {
            keep(&mut settled, order, quantity);
        }
        let mut open = Vec::with_capacity(self.live.len());
        for (order, quantity) in &self.live {
            keep(&mut open, order, *quantity);
        }
        moved.sort_unstable_by_key(order_of);
        merged(merged(settled, open), moved)
    }

    /// Hold the stitched runs ending before `frontier_ms` and the one of
    /// each range reaching it.
    fn settle(&mut self, stitched: Vec<(Order, Decimal)>, frontier_ms: i64) {
        self.open.clear();
        self.live.clear();
        for (order, quantity) in stitched {
            if order.1 < frontier_ms {
                self.settled.insert(order, quantity);
                self.ranked.insert(rank_of(&order, quantity));
                *self.per_bucket.entry(order.4).or_default() += 1;
                continue;
            }
            if order.0 < frontier_ms {
                self.open
                    .insert((order.2, order.3, order.4), (order.0, quantity));
            }
            self.live.push((order, quantity));
        }
        self.frontier_ms = frontier_ms;
    }
}

/// `order`'s place in the cap's order.
fn rank_of(order: &Order, quantity: Decimal) -> Rank {
    (
        Reverse(quantity),
        order.2,
        order.4,
        order.0,
        order.1,
        order.3,
    )
}

/// The history's runs closed, evicted and created, its archive's length and
/// its open levels.
fn counts(history: &LiquidityHistory) -> [u64; 5] {
    let counters = history.counters();
    [
        counters.runs_closed,
        counters.runs_evicted,
        counters.runs_created,
        history.archived_run_count() as u64,
        history.active_level_count() as u64,
    ]
}

/// The window's runs read from the history at once.
fn sweep(
    history: &LiquidityHistory,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
) -> Vec<VisualLiquidityRun> {
    sweep_grouped_runs(
        history.runs_intersecting(window.start_ms, window.end_ms),
        std::iter::empty::<&CoverageSegment>(),
        grouping,
        window,
    )
    .runs
}

/// Two runs sorted in the sweep's order, merged.
fn merged(
    left: Vec<VisualLiquidityRun>,
    right: Vec<VisualLiquidityRun>,
) -> Vec<VisualLiquidityRun> {
    if right.is_empty() {
        return left;
    }
    let mut runs = Vec::with_capacity(left.len() + right.len());
    let mut right = right.into_iter().peekable();
    for run in left {
        while let Some(earlier) = right.next_if(|other| order_of(other) < order_of(&run)) {
            runs.push(earlier);
        }
        runs.push(run);
    }
    runs.extend(right);
    runs
}

fn order_of(run: &VisualLiquidityRun) -> Order {
    (
        run.start_ms,
        run.end_ms,
        run.generation,
        run.side == BookSide::Ask,
        run.price_bucket,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DisplayGrouping, HeatmapConfig};
    use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

    fn level(price: i64, quantity: i64) -> BookLevel {
        BookLevel::new(Decimal::new(price, 2), Decimal::from(quantity)).unwrap()
    }

    /// Four levels a side, one capture bucket each; quantities that repeat,
    /// so some changes leave a visual range's total where it was.
    fn book(step: i64) -> (Vec<BookLevel>, Vec<BookLevel>) {
        let quantity = |seed: i64| (seed * 7 + step * 3) % 5;
        (
            (0..4)
                .map(|row| level(9_995 - row * 10, quantity(row)))
                .collect(),
            (0..4)
                .map(|row| level(10_005 + row * 10, quantity(row + 9)))
                .collect(),
        )
    }

    /// Follow one stream with one cache: churn, a gap, a new snapshot, a
    /// regroup that clears the history, a window stepping back, a live edge
    /// behind the book, two price windows read alternately. Every pass draws
    /// what one sweep over the history draws. Returns the refolds.
    fn follow(multiple: u32, max_history_runs: Option<usize>) -> (usize, usize) {
        let mut history = LiquidityHistory::new(HeatmapConfig {
            price_grouping: Decimal::new(1, 1),
            retention_ms: 1_500,
            max_history_runs: max_history_runs.unwrap_or(500_000),
            ..HeatmapConfig::default()
        });
        let (bids, asks) = book(0);
        history
            .install_snapshot(
                1_000,
                1,
                BookSnapshot::new(0, bids, asks, BookCoverage::Full),
            )
            .unwrap();
        let grouping = EffectiveGrouping::resolve(
            DisplayGrouping::Multiple(multiple),
            Decimal::new(1, 1),
            Decimal::ZERO,
        );
        let mut cache = LaneRuns::default();
        let (mut passes, mut drawn) = (0, 0);
        let mut id = 0;
        for step in 1_i64..400 {
            let time = 1_000 + step * 13;
            let (bids, asks) = book(step);
            id += 1;
            let snapshot = || BookSnapshot::new(id, bids.clone(), asks.clone(), BookCoverage::Full);
            match step {
                120 => {
                    history.mark_gap(time, "transport_closed").unwrap();
                }
                121 => {
                    history.install_snapshot(time, 2, snapshot()).unwrap();
                }
                262 => {
                    history.reset_price_grouping(Decimal::new(1, 1)).unwrap();
                    history.install_snapshot(time, 3, snapshot()).unwrap();
                }
                _ => {
                    history
                        .apply_delta(time, &BookDelta::new(id, id, bids, asks))
                        .unwrap();
                }
            }
            // Some changes share their instant with the pass before them.
            let rounds = if step % 7 == 3 && step != 120 { 2 } else { 1 };
            for round in 0..rounds {
                if round == 1 {
                    id += 1;
                    let (bids, asks) = book(step + 2);
                    history
                        .apply_delta(time, &BookDelta::new(id, id, bids, asks))
                        .unwrap();
                }
                let back = if step % 50 == 49 { 400 } else { 0 };
                let start_ms = (time - 700 - back).max(history.retention_start_ms().unwrap());
                let open_run_end_ms = time + [0, 20, -30][usize::try_from(step % 3).unwrap()];
                for (low, high) in [(9_900, 10_100), (9_980, 10_020)] {
                    let window = GroupingWindow {
                        start_ms,
                        end_ms: time + 40,
                        open_run_end_ms,
                        price_low: Decimal::new(low, 2),
                        price_high: Decimal::new(high, 2),
                    };
                    let swept = sweep_grouped_runs(
                        history.runs_intersecting(start_ms, window.end_ms),
                        history.coverage_segments(),
                        grouping,
                        window,
                    )
                    .runs;
                    drawn += usize::from(!swept.is_empty());
                    assert_eq!(
                        cache.project(&history, grouping, window),
                        swept,
                        "step {step} round {round} {window:?}"
                    );
                    passes += 1;
                }
            }
        }
        assert!(drawn * 2 > passes, "{drawn} of {passes} passes draw runs");
        (cache.refolds, passes)
    }

    #[test]
    fn the_held_runs_continue_to_what_one_sweep_draws() {
        for multiple in [1, 2, 3] {
            let (refolds, passes) = follow(multiple, None);
            // The gap, the snapshot, the regroup and each step back refold.
            assert!(refolds * 4 < passes, "{refolds} refolds in {passes} passes");
        }
    }

    /// A run cap evicts runs the window still shows: the cache refolds.
    #[test]
    fn the_held_runs_refold_when_the_run_cap_evicts_a_shown_run() {
        for multiple in [1, 2] {
            follow(multiple, Some(40));
        }
    }
}
