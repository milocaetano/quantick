//! The bars a lock reads, cut from the chart's own prints as they stood when
//! the order went.
//!
//! Contract: the engine's [`TimeBarBuilder`] cuts them, so they are the bars
//! the chart draws of the same prints. They are cut when asked for, never kept
//! print by print: history that arrives late, a rewind and a gap learned later
//! are all in the prints and need no upkeep. The oldest bar cut is dropped, as
//! the prints may begin in its middle. A bar a feed gap touches says so, and so
//! does one older than the gaps still remembered. No thread and no clock here.

use std::sync::Arc;

use quantick_chart::print_ranges::PrintRanges;
use quantick_engine::time_bucket::TimeBucketLaw;
use quantick_engine::trade_tape::{CHUNK_TRADES, TradeTape};
use quantick_engine::{Bar, BarBuilder, TimeBarBuilder};
use quantick_indicators::javascript::{BarsRead, Fact, LockBar, Missing};
use quantick_indicators::script_flow::touches_gap;

/// The chart's prints and feed gaps at one moment, shared by every question
/// taken then.
#[derive(Debug, Clone, Default)]
pub struct Prints {
    tape: Arc<TradeTape>,
    /// `(from_ms, to_ms)`, oldest first.
    gaps: Arc<[(i64, i64)]>,
    /// Where the gaps are whole from, once older ones were dropped.
    whole_from_ms: Option<i64>,
}

impl Prints {
    /// What a chart holds now. The tape's full chunks are shared, not copied.
    #[must_use]
    pub fn of(tape: &TradeTape, ranges: &PrintRanges) -> Self {
        Self {
            tape: Arc::new(tape.clone()),
            gaps: ranges.gaps().into(),
            whole_from_ms: ranges.whole_from_ms(),
        }
    }

    /// [`Self::of`] again, copying only the prints that are new. Its older
    /// chunks stay the chart's own.
    pub fn follow(&mut self, tape: &TradeTape, ranges: &PrintRanges) {
        let had = self.tape.len();
        let grew = had > 0
            && had / CHUNK_TRADES == tape.len() / CHUNK_TRADES
            && self.tape.first() == tape.first()
            && self.tape.last() == tape.get(had - 1);
        let same_gaps =
            *self.gaps == *ranges.gaps() && self.whole_from_ms == ranges.whole_from_ms();
        if !(grew && same_gaps) {
            *self = Self::of(tape, ranges);
        } else if had < tape.len() {
            Arc::make_mut(&mut self.tape).extend(tape.since(had));
        }
    }

    /// The newest bars of `read`, oldest first, the forming one last: at least
    /// as many as it asks for.
    ///
    /// # Errors
    ///
    /// The prints do not reach that far back, or hold no whole bar at all.
    pub fn bars(&self, read: &BarsRead) -> Fact<Vec<LockBar>> {
        let bars = self.newest(read.interval_ms, read.bars)?;
        read.short_of(bars.len()).map_or(Ok(bars), Err)
    }

    /// [`Self::bars`] of `interval_ms`, at least `most` of them where the prints
    /// reach that far back.
    ///
    /// # Errors
    ///
    /// The prints hold no whole bar at all.
    pub fn newest(&self, interval_ms: i64, most: usize) -> Fact<Vec<LockBar>> {
        let law =
            TimeBucketLaw::of(interval_ms).ok_or_else(|| Missing::new("it is not a timeframe"))?;
        let mut wanted = most;
        let bars = loop {
            let start = self.start(law, wanted);
            let mut builder = TimeBarBuilder::new(interval_ms);
            let mut bars: Vec<Bar> = (self.tape.since(start))
                .filter_map(|trade| builder.push(trade))
                .collect();
            bars.extend(builder.partial().cloned());
            // Fewer than counted: a bucket held only late prints, which fold
            // into the bar after it.
            if bars.len() > most || start == 0 {
                break bars;
            }
            wanted = wanted.saturating_mul(2);
        };
        if bars.len() < 2 {
            return Err(Missing::new("the chart holds no whole bar of it yet"));
        }
        let forming = bars.len() - 1;
        Ok((bars.into_iter().enumerate().skip(1))
            .map(|(at, bar)| LockBar {
                gap: self.gap_in(law, &bar),
                forming: at == forming,
                bar,
            })
            .collect())
    }

    /// The print to start from: one bucket before the `bars` wanted, which is
    /// the one dropped.
    fn start(&self, law: TimeBucketLaw, bars: usize) -> usize {
        let mut oldest = i64::MAX;
        let mut buckets = 0;
        for (at, trade) in self.tape.iter().enumerate().rev() {
            let bucket = law.index(trade.timestamp_ms);
            // A late print stands among newer ones and opens no bar.
            if bucket < oldest {
                if buckets > bars {
                    return at + 1;
                }
                (oldest, buckets) = (bucket, buckets + 1);
            }
        }
        0
    }

    fn gap_in(&self, law: TimeBucketLaw, bar: &Bar) -> bool {
        let start = law.start(bar.open_time);
        touches_gap(start, law.end(start), &self.gaps)
            || self.whole_from_ms.is_some_and(|whole| start < whole)
    }
}

#[cfg(test)]
#[path = "bars_tests.rs"]
mod tests;
