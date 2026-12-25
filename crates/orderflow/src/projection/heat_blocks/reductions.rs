//! The reductions the settled half hands the live one, swept once.
//!
//! Contract: [`HeatBlocks::hand_reductions`] returns the reductions one
//! sweep of `(after_ms, through_ms]` returns, in its order. The log keeps
//! what it swept under a [`LogKey`] compared by value and sweeps only the
//! book it has not read: after its newest instant, so a build costs what
//! arrived since the last one however long the tape is, and before its
//! oldest when a view asks from earlier, so a drag away and back reads
//! nothing twice, nor a bar whose own read holds its reductions
//! ([`read_before`]). A new key starts it from what the newest bar adding up
//! has read, and sweeps the rest. It holds the reductions of
//! the book still stored, on the price rows, since the earliest instant a
//! view asked from, and nothing at or before the eviction floor: a sweep
//! now no longer finds that. Beside them it keeps the few that are drawn
//! with no print to match, so a live half without prints reads only those.
//! Owner: the settled half's build
//! ([`crate::projection::project_settled_grouped`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::growing::GrowingBars;
use super::{BarKey, ColourKey, HeatAsk, HeatBlock, HeatBlocks, floor_ms};
use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
use crate::interaction::{LiquidityEvent, liquidity_events};
use crate::projection::ReductionFloor;
use crate::projection::model::{HandedReductions, PriceWindow};

/// Everything the log's reductions depend on besides their span.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LogKey {
    /// What a past reduction's size is judged on.
    colour: ColourKey,
    grouping: EffectiveGrouping,
    prices: PriceWindow,
}

/// Every reduction in `(low_ms, through_ms]`, in time order.
#[derive(Debug, Default)]
pub(super) struct ReductionLog {
    key: Option<LogKey>,
    low_ms: i64,
    through_ms: i64,
    held: Handed,
}

/// Reductions in time order.
#[derive(Debug, Clone, Default)]
pub(in crate::projection) struct Handed {
    pub(in crate::projection) all: HandedReductions,
    /// Those drawn even when no print matches them.
    pub(in crate::projection) unmatched: HandedReductions,
}

impl Handed {
    /// `events`, every one of them a bar's.
    pub(in crate::projection) fn holding(ask: &HeatAsk<'_>, events: Vec<LiquidityEvent>) -> Self {
        let mut handed = Self::default();
        handed.extend(ask, events);
        handed
    }

    fn of(ask: &HeatAsk<'_>, all: Vec<LiquidityEvent>) -> [Vec<LiquidityEvent>; 2] {
        let mut floor = ReductionFloor::new(ask.history);
        let shown = all.iter().filter(|event| floor.shows(event));
        let unmatched = shown.cloned().collect();
        [all, unmatched]
    }

    fn extend(&mut self, ask: &HeatAsk<'_>, events: Vec<LiquidityEvent>) {
        let [all, unmatched] = Self::of(ask, events);
        self.all.extend(all);
        self.unmatched.extend(unmatched);
    }

    fn prepend(&mut self, ask: &HeatAsk<'_>, events: Vec<LiquidityEvent>) {
        let [all, unmatched] = Self::of(ask, events);
        self.all.prepend(all);
        self.unmatched.prepend(unmatched);
    }

    fn drop_through(&mut self, after_ms: i64) {
        self.all.drop_through(after_ms);
        self.unmatched.drop_through(after_ms);
    }

    fn between(&self, after_ms: i64, through_ms: i64) -> Self {
        Self {
            all: self.all.between(after_ms, through_ms),
            unmatched: self.unmatched.between(after_ms, through_ms),
        }
    }
}

impl HeatBlocks {
    /// Log what the newest bar adding up has read after the log's end, or
    /// from `after_ms` on when the log holds another ask's.
    pub(super) fn log_read(&mut self, ask: &HeatAsk<'_>, after_ms: i64) {
        let key = Some(LogKey {
            colour: ColourKey::of(ask.history, ask.epoch),
            grouping: ask.grouping,
            prices: ask.prices,
        });
        let log = &mut self.reductions;
        // A view past the log's end would sweep all the book between.
        if log.key != key || after_ms > log.through_ms {
            *log = ReductionLog {
                key,
                low_ms: after_ms,
                through_ms: after_ms,
                held: Handed::default(),
            };
        }
        if let Some((read, through_ms)) = self.growing.reductions_after(ask, log.through_ms) {
            log.held.extend(ask, read);
            log.through_ms = through_ms;
        }
    }

    /// The reductions in `(after_ms, through_ms]`: see the module contract.
    pub(in crate::projection) fn hand_reductions(
        &mut self,
        ask: &HeatAsk<'_>,
        after_ms: i64,
        through_ms: i64,
    ) -> Handed {
        let floor = floor_ms(ask.history).unwrap_or(i64::MIN);
        let after_ms = after_ms.max(floor);
        if through_ms <= after_ms {
            return Handed::default();
        }
        self.log_read(ask, after_ms);
        let log = &mut self.reductions;
        if floor > log.low_ms {
            log.held.drop_through(floor);
            log.low_ms = floor;
            log.through_ms = log.through_ms.max(floor);
        }
        let mut read = 0;
        while after_ms < log.low_ms
            && let Some((front, low_ms)) =
                read_before(&self.blocks, &self.growing, ask, (after_ms, log.low_ms))
        {
            log.held.prepend(ask, front);
            log.low_ms = low_ms;
        }
        if after_ms < log.low_ms {
            let (front, runs) = swept(ask, after_ms, log.low_ms);
            log.held.prepend(ask, front);
            log.low_ms = after_ms;
            read += runs;
        }
        // The book's newest instant is not kept: a feed may stamp its next
        // change with it too, so it is swept again at every build.
        let closed_ms = (ask.history.latest_book_ms()).map_or(after_ms, |latest| {
            through_ms.min(latest.saturating_sub(1)).max(after_ms)
        });
        if closed_ms > log.through_ms {
            let (fresh, runs) = swept(ask, log.through_ms, closed_ms);
            log.held.extend(ask, fresh);
            log.through_ms = closed_ms;
            read += runs;
        }
        let mut handed = log.held.between(after_ms, through_ms);
        if through_ms > log.through_ms {
            let (open, runs) = swept(ask, log.through_ms, through_ms);
            handed.extend(ask, open);
            read += runs;
        }
        self.stats.runs_swept = self.stats.runs_swept.saturating_add(read);
        handed
    }
}

/// The reductions in `(after_ms, through_ms]` of the bar read over
/// `through_ms`, and the instant they reach back to; `None` when no bar holds
/// that instant.
fn read_before(
    blocks: &BTreeMap<BarKey, Arc<HeatBlock>>,
    growing: &GrowingBars,
    ask: &HeatAsk<'_>,
    (after_ms, through_ms): (i64, i64),
) -> Option<(Vec<LiquidityEvent>, i64)> {
    let closed = || {
        let (&(open_ms, end_ms), block) = blocks.range(..=(through_ms, i64::MAX)).next_back()?;
        (block.held_from_ms.is_none() && through_ms < end_ms).then_some((
            open_ms,
            end_ms,
            block.events.as_slice(),
        ))
    };
    let (from_ms, _, events) = growing.holding(ask, through_ms).or_else(closed)?;
    let after_ms = after_ms.max(from_ms.saturating_sub(1));
    let at = |ms: i64| events.partition_point(|event| event.timestamp_ms <= ms);
    let drawn = (events[at(after_ms)..at(through_ms)].iter()).filter(|event| ask.draws(event));
    Some((drawn.cloned().collect(), after_ms))
}

/// One sweep's reductions in `(after_ms, through_ms]`, and the runs it read.
pub(super) fn swept(
    ask: &HeatAsk<'_>,
    after_ms: i64,
    through_ms: i64,
) -> (Vec<LiquidityEvent>, u64) {
    let end_ms = through_ms.saturating_add(1);
    let mut read = 0_u64;
    let grouped = sweep_grouped_runs(
        (ask.history.runs_intersecting(after_ms, end_ms)).inspect(|_| read += 1),
        ask.coverage.iter(),
        ask.grouping,
        GroupingWindow {
            start_ms: after_ms,
            end_ms,
            open_run_end_ms: ask.open_run_end_ms,
            price_low: ask.prices.low,
            price_high: ask.prices.high,
        },
    );
    let mut events = liquidity_events(&grouped.transitions);
    events.retain(|event| event.timestamp_ms > after_ms && event.timestamp_ms <= through_ms);
    (events, read)
}
