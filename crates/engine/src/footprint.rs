//! Per-bar bid×ask footprint ladders and the pure signals over them.
//! Levels are zero-anchored integer buckets (`floor(price / group)`): equal groupings align row for
//! row. Past the level cap the grouping doubles exactly and the ladder reports itself aggregated.
//! Accumulation saturates (untrusted feed). Signals are pure reads; every cutoff is the caller's.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, RoundingStrategy};

use crate::{Side, Trade};

/// Decimal places an approximated ladder's per-row share is truncated to.
/// Deeper than any venue's quantity step, shallow enough that a truncated
/// share times a full ladder of rows never overdraws the bar's own total.
const APPROX_SHARE_DECIMALS: u32 = 12;

/// Default ladder size cap: beyond this many levels in one bar the grouping doubles.
/// It bounds memory against a corrupt feed spraying prices across the whole `Decimal` range.
pub const DEFAULT_LEVEL_CAP: usize = 2000;

/// The buy/sell split of one price level of one bar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FootprintLevel {
    /// Quantity traded by taker-buys in this level.
    pub buy: Decimal,
    /// Quantity traded by taker-sells in this level.
    pub sell: Decimal,
    /// Number of trades that printed in this level.
    pub trade_count: u64,
}

impl FootprintLevel {
    /// Total traded quantity at this level. Saturates on overflow.
    #[must_use]
    pub fn volume(&self) -> Decimal {
        self.buy.saturating_add(self.sell)
    }

    /// Order-flow delta at this level: `buy - sell`. Saturates on overflow.
    #[must_use]
    pub fn delta(&self) -> Decimal {
        self.buy.saturating_sub(self.sell)
    }
}

/// Which end of a bar's ladder [`extreme_ratio`](BarFootprint::extreme_ratio)
/// inspects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extreme {
    /// The lowest traded level of the bar.
    Low,
    /// The highest traded level of the bar.
    High,
}

/// One diagonal imbalance: at `bucket`, one side overwhelmed the other side's
/// diagonal neighbour. See [`BarFootprint::imbalances`] for the exact rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imbalance {
    /// The bucket whose aggressors dominated.
    pub bucket: i64,
    /// The dominating side.
    pub side: Side,
}

/// A run of at least N consecutive same-side [`Imbalance`]s — the "stacked
/// imbalance" zone flow traders treat as a level with memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackedZone {
    /// Lowest bucket of the run (inclusive).
    pub low_bucket: i64,
    /// Highest bucket of the run (inclusive).
    pub high_bucket: i64,
    /// The side every imbalance in the run shares.
    pub side: Side,
}

/// The uniform spread an [approximated](BarFootprint::approximated) ladder holds, as a range
/// `lo..=hi`. Remainders land on the close's row; a range keeps a
/// [`ProfileFold`](crate::ProfileFold) cheap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApproxSpread {
    /// Lowest bucket of the spread, under `2^doublings * base_group`.
    pub lo: i64,
    /// Highest bucket of the spread, inclusive.
    pub hi: i64,
    /// Power-of-two doublings the candle's width forced on the base group.
    pub doublings: u32,
    /// The close's bucket, clamped into `lo..=hi` — where the remainders go.
    pub close: i64,
    /// Taker-buy quantity on every row of the spread.
    pub buy_share: Decimal,
    /// Taker-sell quantity on every row of the spread.
    pub sell_share: Decimal,
    /// Trade count on every row of the spread.
    pub count_share: u64,
    /// Taker-buy quantity the shares rounded away, owed to [`close`](Self::close).
    pub buy_extra: Decimal,
    /// Taker-sell quantity the shares rounded away, owed to [`close`](Self::close).
    pub sell_extra: Decimal,
    /// Trade count the shares rounded away, owed to [`close`](Self::close).
    pub count_extra: u64,
}

impl ApproxSpread {
    /// The spread `bar` implies at `base_group`, or `None` if it traded nothing. Panics as the
    /// builder.
    #[must_use]
    pub fn of(bar: &crate::Bar, base_group: Decimal, level_cap: usize) -> Option<Self> {
        assert!(
            base_group > Decimal::ZERO,
            "footprint base group must be positive"
        );
        assert!(level_cap > 0, "footprint level cap must be positive");
        let volume = bar.buy_volume.saturating_add(bar.sell_volume);
        if volume <= Decimal::ZERO {
            return None;
        }
        // Widen the grouping until the bar's price span fits the cap — the
        // same bound the trade fold enforces, decided up front because the
        // span is known before any bucket exists.
        let mut doublings = 0u32;
        let mut group = base_group;
        let (lo, hi) = loop {
            let lo = bucket_of(bar.low.min(bar.high), group);
            let hi = bucket_of(bar.high.max(bar.low), group);
            let span = hi.saturating_sub(lo).saturating_add(1);
            if span >= 0 && (span as u128) <= level_cap as u128 {
                break (lo, hi);
            }
            doublings += 1;
            group = group.saturating_mul(Decimal::TWO);
        };
        let close = bucket_of(bar.close, group).clamp(lo, hi);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rows = (hi - lo + 1) as u64;
        let rows_dec = Decimal::from(rows);
        // Shares round down and remainders go to the close's row, so totals conserve exactly.
        let share = |total: Decimal| {
            total
                .checked_div(rows_dec)
                .unwrap_or(Decimal::ZERO)
                .round_dp_with_strategy(APPROX_SHARE_DECIMALS, RoundingStrategy::ToZero)
        };
        let buy_share = share(bar.buy_volume);
        let sell_share = share(bar.sell_volume);
        let count_share = bar.trade_count / rows;
        Some(Self {
            lo,
            hi,
            doublings,
            close,
            buy_share,
            sell_share,
            count_share,
            buy_extra: bar
                .buy_volume
                .saturating_sub(buy_share.saturating_mul(rows_dec)),
            sell_extra: bar
                .sell_volume
                .saturating_sub(sell_share.saturating_mul(rows_dec)),
            count_extra: bar.trade_count - count_share * rows,
        })
    }
}

/// The finished (or in-progress) footprint ladder of one bar.
/// Whether it is closed is known from where you obtained it, like [`Bar`](crate::Bar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarFootprint {
    levels: BTreeMap<i64, FootprintLevel>,
    base_group: Decimal,
    /// Power-of-two doublings applied on top of `base_group`.
    doublings: u32,
}

impl BarFootprint {
    fn new(base_group: Decimal) -> Self {
        Self {
            levels: BTreeMap::new(),
            base_group,
            doublings: 0,
        }
    }

    /// An **approximated** ladder from a bar's summary alone (venue candles, no tape): volume spreads
    /// uniformly over the low-high buckets, remainders on the close's. Totals exact, placement not: label
    /// it. `None` if nothing traded. Panics on a non-positive `base_group` or a zero `level_cap`.
    #[must_use]
    pub fn approximated(bar: &crate::Bar, base_group: Decimal, level_cap: usize) -> Option<Self> {
        let spread = ApproxSpread::of(bar, base_group, level_cap)?;
        let mut ladder = Self::new(base_group);
        ladder.doublings = spread.doublings;
        for bucket in spread.lo..=spread.hi {
            ladder.levels.insert(
                bucket,
                FootprintLevel {
                    buy: spread.buy_share,
                    sell: spread.sell_share,
                    trade_count: spread.count_share,
                },
            );
        }
        // The remainders every share rounded away, all of them on the close's
        // row: totals conserve exactly, whichever way the spread was applied.
        let close_level = ladder.levels.get_mut(&spread.close)?;
        close_level.buy = close_level.buy.saturating_add(spread.buy_extra);
        close_level.sell = close_level.sell.saturating_add(spread.sell_extra);
        close_level.trade_count += spread.count_extra;
        Some(ladder)
    }

    /// The ladder, lowest bucket first. Keys are `floor(price / group())`.
    #[must_use]
    pub fn levels(&self) -> &BTreeMap<i64, FootprintLevel> {
        &self.levels
    }

    /// The price width of one bucket: the builder's base grouping times every
    /// doubling the level cap forced.
    #[must_use]
    pub fn group(&self) -> Decimal {
        let mut group = self.base_group;
        for _ in 0..self.doublings {
            group = group.saturating_mul(Decimal::TWO);
        }
        group
    }

    /// The lower price bound of `bucket` under the current grouping.
    #[must_use]
    pub fn bucket_price(&self, bucket: i64) -> Decimal {
        self.group().saturating_mul(Decimal::from(bucket))
    }

    /// True when the level cap forced a coarser grouping than the builder's
    /// base. Consumers must surface this — a coarsened ladder reads the same
    /// as a native one and the difference is never patched silently.
    #[must_use]
    pub fn is_aggregated(&self) -> bool {
        self.doublings > 0
    }

    /// The builder's base grouping, before any cap-forced doubling. Crate-only:
    /// [`VolumeProfile::merge`](crate::VolumeProfile::merge) needs it to refuse
    /// ladders whose buckets never aligned in the first place.
    pub(crate) fn base_group(&self) -> Decimal {
        self.base_group
    }

    /// Power-of-two doublings applied on top of the base group. Crate-only:
    /// the profile merge folds finer ladders down by exactly this difference.
    pub(crate) fn doublings(&self) -> u32 {
        self.doublings
    }

    /// Point of control: the bucket with the highest total volume; ties break toward the lowest
    /// bucket.
    #[must_use]
    pub fn poc(&self) -> Option<i64> {
        let mut best: Option<(i64, Decimal)> = None;
        for (&bucket, level) in &self.levels {
            let volume = level.volume();
            match best {
                Some((_, best_volume)) if volume <= best_volume => {}
                _ => best = Some((bucket, volume)),
            }
        }
        best.map(|(bucket, _)| bucket)
    }

    /// Diagonal imbalances: a taker-buy at `p` competes with taker-sells at `p - 1` (sells with
    /// `p + 1`). A side wins when its qty is `>= ratio *` the diagonal and exceeds it by `min_qty`;
    /// missing counts 0. Ascending by bucket, buy before sell.
    #[must_use]
    pub fn imbalances(&self, ratio: Decimal, min_qty: Decimal) -> Vec<Imbalance> {
        let side_qty = |bucket: i64, side: Side| -> Decimal {
            self.levels
                .get(&bucket)
                .map(|level| match side {
                    Side::Buy => level.buy,
                    Side::Sell => level.sell,
                })
                .unwrap_or(Decimal::ZERO)
        };
        let dominates = |qty: Decimal, other: Decimal| -> bool {
            qty >= ratio.saturating_mul(other) && qty.saturating_sub(other) >= min_qty
        };

        let mut found = Vec::new();
        for (&bucket, level) in &self.levels {
            if dominates(level.buy, side_qty(bucket - 1, Side::Sell)) {
                found.push(Imbalance {
                    bucket,
                    side: Side::Buy,
                });
            }
            if dominates(level.sell, side_qty(bucket + 1, Side::Buy)) {
                found.push(Imbalance {
                    bucket,
                    side: Side::Sell,
                });
            }
        }
        found
    }

    /// Maximal runs of at least `min_run` consecutive same-side imbalances; a gap breaks the stack.
    /// Ascending by `low_bucket`, buy before sell.
    #[must_use]
    pub fn stacked_zones(
        &self,
        ratio: Decimal,
        min_qty: Decimal,
        min_run: usize,
    ) -> Vec<StackedZone> {
        let imbalances = self.imbalances(ratio, min_qty);
        let mut zones = Vec::new();
        for side in [Side::Buy, Side::Sell] {
            let buckets: Vec<i64> = imbalances
                .iter()
                .filter(|i| i.side == side)
                .map(|i| i.bucket)
                .collect();
            let mut run_start = 0usize;
            for i in 0..buckets.len() {
                let run_breaks = i + 1 == buckets.len() || buckets[i + 1] != buckets[i] + 1;
                if run_breaks {
                    if i + 1 - run_start >= min_run.max(1) {
                        zones.push(StackedZone {
                            low_bucket: buckets[run_start],
                            high_bucket: buckets[i],
                            side,
                        });
                    }
                    run_start = i + 1;
                }
            }
        }
        zones.sort_by_key(|zone| (zone.low_bucket, zone.side == Side::Sell));
        zones
    }

    /// The aggression ratio at one extreme of the bar: dominant side over the other at that level.
    /// `None` for an empty ladder or a zero smaller side: no finite ratio, and a stand-in would
    /// lie.
    #[must_use]
    pub fn extreme_ratio(&self, extreme: Extreme) -> Option<Decimal> {
        let (_, level) = match extreme {
            Extreme::Low => self.levels.iter().next()?,
            Extreme::High => self.levels.iter().next_back()?,
        };
        let (dominant, other) = if level.buy >= level.sell {
            (level.buy, level.sell)
        } else {
            (level.sell, level.buy)
        };
        if other.is_zero() {
            return None;
        }
        // `checked_div` for the same reason the fold saturates: quantities
        // come from an untrusted feed, and a ratio too large for `Decimal`
        // must read as "no finite ratio", never as a panic.
        dominant.checked_div(other)
    }

    fn fold(&mut self, trade: &Trade, level_cap: usize) {
        let bucket = bucket_of(trade.price, self.group());
        let level = self.levels.entry(bucket).or_default();
        match trade.side {
            Side::Buy => level.buy = level.buy.saturating_add(trade.quantity),
            Side::Sell => level.sell = level.sell.saturating_add(trade.quantity),
        }
        level.trade_count += 1;

        while self.levels.len() > level_cap {
            self.coarsen();
        }
    }

    /// Double the grouping: merge bucket pairs by integer halving. Exact —
    /// `floor(floor(p / g) / 2) == floor(p / 2g)` — so the coarser ladder is
    /// the one a builder with the doubled base group would have produced.
    fn coarsen(&mut self) {
        self.levels = halved(std::mem::take(&mut self.levels));
        self.doublings += 1;
    }
}

/// Double a ladder's grouping: merge bucket pairs by integer halving.
/// `floor(floor(p/g)/2) == floor(p/2g)`, so the result equals a coarser builder's. Shared with
/// [`ProfileFold`](crate::ProfileFold); saturates (untrusted feed).
pub(crate) fn halved(levels: BTreeMap<i64, FootprintLevel>) -> BTreeMap<i64, FootprintLevel> {
    let mut merged: BTreeMap<i64, FootprintLevel> = BTreeMap::new();
    for (bucket, level) in levels {
        let target = merged.entry(bucket.div_euclid(2)).or_default();
        target.buy = target.buy.saturating_add(level.buy);
        target.sell = target.sell.saturating_add(level.sell);
        target.trade_count = target.trade_count.saturating_add(level.trade_count);
    }
    merged
}

/// Accumulates one [`BarFootprint`] at a time from the trade stream the bar builders consume.
/// It knows no bar boundaries: the caller calls `close()` when its own bar closes.
#[derive(Debug, Clone)]
pub struct FootprintBuilder {
    base_group: Decimal,
    level_cap: usize,
    partial: Option<BarFootprint>,
}

impl FootprintBuilder {
    /// A builder bucketing prices into rows `base_group` wide (the tick), doubling past `level_cap`
    /// rows. Panics if `base_group` is not positive or `level_cap` is zero.
    #[must_use]
    pub fn new(base_group: Decimal, level_cap: usize) -> Self {
        assert!(
            base_group > Decimal::ZERO,
            "footprint base group must be positive"
        );
        assert!(level_cap > 0, "footprint level cap must be positive");
        Self {
            base_group,
            level_cap,
            partial: None,
        }
    }

    /// Fold `trade` into the current bar's ladder.
    pub fn push(&mut self, trade: &Trade) {
        let partial = self
            .partial
            .get_or_insert_with(|| BarFootprint::new(self.base_group));
        partial.fold(trade, self.level_cap);
    }

    /// Close the current bar and hand out its ladder. Call it when the paired bar builder closes a
    /// bar (closing trade included). `None` when no trade arrived since the last close.
    pub fn close(&mut self) -> Option<BarFootprint> {
        self.partial.take()
    }

    /// Close the current bar even when no trade arrived since the last close:
    /// the ladder of a bar that summarises no print — a Renko brick a print
    /// cleared on its way past — is empty, never invented.
    pub fn close_or_empty(&mut self) -> BarFootprint {
        self.partial
            .take()
            .unwrap_or_else(|| BarFootprint::new(self.base_group))
    }

    /// The in-progress ladder, if any trade arrived since the last close.
    #[must_use]
    pub fn partial(&self) -> Option<&BarFootprint> {
        self.partial.as_ref()
    }
}

/// `floor(price / group)`, saturated to `i64` so a corrupt feed price cannot
/// panic the fold. Zero-anchored: bars sharing a grouping share bucket
/// boundaries, whatever their own price ranges.
fn bucket_of(price: Decimal, group: Decimal) -> i64 {
    // `checked_div`: a price near `Decimal::MAX` over a sub-unit group
    // overflows the division, and a corrupt print must land in a saturated
    // bucket, not panic the fold (same rule as the accumulation).
    let Some(quotient) = price.checked_div(group).map(|q| q.floor()) else {
        return if price.is_sign_negative() {
            i64::MIN
        } else {
            i64::MAX
        };
    };
    quotient
        .try_into()
        .unwrap_or(if quotient.is_sign_negative() {
            i64::MIN
        } else {
            i64::MAX
        })
}

#[cfg(test)]
#[path = "footprint_tests.rs"]
mod footprint_tests;
