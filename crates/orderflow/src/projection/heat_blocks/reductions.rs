//! The reductions the settled half hands the live one, swept once.
//!
//! Contract: [`HeatBlocks::hand_reductions`] returns the reductions one
//! sweep of `(after_ms, through_ms]` returns, in its order. The log keeps
//! what it swept under a [`LogKey`] compared by value and sweeps only the
//! book it has not read: after its newest instant, so a build costs what
//! arrived since the last one however long the tape is, and before its
//! oldest when a view asks from earlier, so a drag away and back reads
//! nothing twice. A new key sweeps it again. It holds the reductions of
//! the book still stored, on the price rows, since the earliest instant a
//! view asked from, and nothing at or before the eviction floor: a sweep
//! now no longer finds that. Owner: the settled half's build
//! ([`crate::projection::project_settled_grouped`]).

use super::{HeatAsk, HeatBlocks, floor_ms};
use crate::cache_epoch::CacheEpoch;
use crate::grouping::{EffectiveGrouping, GroupingWindow, sweep_grouped_runs};
use crate::interaction::{LiquidityEvent, liquidity_events};
use crate::projection::handed_reductions::HandedReductions;
use crate::projection::model::PriceWindow;

/// Everything the log's reductions depend on besides their span.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LogKey {
    epoch: CacheEpoch,
    grouping: EffectiveGrouping,
    prices: PriceWindow,
}

/// Every reduction in `(low_ms, through_ms]`, in time order.
#[derive(Debug, Default)]
pub(super) struct ReductionLog {
    key: Option<LogKey>,
    low_ms: i64,
    through_ms: i64,
    held: HandedReductions,
}

impl HeatBlocks {
    /// The reductions in `(after_ms, through_ms]`: see the module contract.
    pub(in crate::projection) fn hand_reductions(
        &mut self,
        ask: &HeatAsk<'_>,
        after_ms: i64,
        through_ms: i64,
    ) -> HandedReductions {
        let floor = floor_ms(ask.history).unwrap_or(i64::MIN);
        let after_ms = after_ms.max(floor);
        if through_ms <= after_ms {
            return HandedReductions::default();
        }
        let key = Some(LogKey {
            epoch: ask.epoch,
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
                held: HandedReductions::default(),
            };
        }
        if floor > log.low_ms {
            log.held.drop_through(floor);
            log.low_ms = floor;
            log.through_ms = log.through_ms.max(floor);
        }
        let mut read = 0;
        if after_ms < log.low_ms {
            let (front, runs) = swept(ask, after_ms, log.low_ms);
            log.held.prepend(front);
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
            log.held.extend(fresh);
            log.through_ms = closed_ms;
            read += runs;
        }
        let mut handed = log.held.between(after_ms, through_ms);
        if through_ms > log.through_ms {
            let (open, runs) = swept(ask, log.through_ms, through_ms);
            handed.extend(open);
            read += runs;
        }
        self.stats.runs_swept = self.stats.runs_swept.saturating_add(read);
        handed
    }
}

/// One sweep's reductions in `(after_ms, through_ms]`, and the runs it read.
fn swept(ask: &HeatAsk<'_>, after_ms: i64, through_ms: i64) -> (Vec<LiquidityEvent>, u64) {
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
