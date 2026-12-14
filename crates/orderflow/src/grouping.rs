//! Deterministic renderer-only grouping of captured liquidity runs.
//!
//! Capture always remains in `HeatmapConfig::price_grouping` base buckets.
//! This module performs a projection-time sweep into wider visual ranges, so
//! changing zoom or display grouping never resets honest retained history.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::config::{DisplayGrouping, MAX_DISPLAY_GROUP_MULTIPLE};
use super::history::{CoverageSegment, LiquidityRun, RestingSide};

/// Resolved visual grouping for one projection frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveGrouping {
    /// Exact capture/RLE bucket width.
    pub base_width: Decimal,
    /// Exact number of adjacent base buckets in one visual range.
    pub multiple: u32,
    /// Exact visual range width (`base_width * multiple`).
    pub bucket_width: Decimal,
}

impl EffectiveGrouping {
    /// Resolve display settings against the visible price span.
    ///
    /// The result is always an integer multiple of the positive base width.
    #[must_use]
    pub fn resolve(display: DisplayGrouping, base_width: Decimal, visible_span: Decimal) -> Self {
        let base_width = if base_width > Decimal::ZERO {
            base_width
        } else {
            Decimal::ONE
        };
        let requested = match display {
            DisplayGrouping::Native => 1,
            DisplayGrouping::Multiple(multiple) => multiple.clamp(1, MAX_DISPLAY_GROUP_MULTIPLE),
            DisplayGrouping::Adaptive { target_rows } => {
                adaptive_multiple(base_width, visible_span, target_rows)
            }
        };
        from_multiple(base_width, requested)
    }
}

fn from_multiple(base_width: Decimal, multiple: u32) -> EffectiveGrouping {
    let multiple = multiple.max(1);
    let Some(bucket_width) = base_width.checked_mul(Decimal::from(multiple)) else {
        return EffectiveGrouping {
            base_width,
            multiple: 1,
            bucket_width: base_width,
        };
    };
    EffectiveGrouping {
        base_width,
        multiple,
        bucket_width,
    }
}

fn adaptive_multiple(base_width: Decimal, visible_span: Decimal, target_rows: u32) -> u32 {
    if visible_span <= Decimal::ZERO {
        return 1;
    }
    let target_rows = target_rows.max(1);
    let requested = visible_span / base_width / Decimal::from(target_rows);
    let whole = requested.trunc();
    let ceiling = if requested > whole {
        whole + Decimal::ONE
    } else {
        whole
    };
    ceiling
        .to_u32()
        .unwrap_or(MAX_DISPLAY_GROUP_MULTIPLE)
        .clamp(1, MAX_DISPLAY_GROUP_MULTIPLE)
}

/// Exact bounds used by the grouping sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupingWindow {
    /// Inclusive visible/retained time floor.
    pub start_ms: i64,
    /// Exclusive visual timeline end.
    pub end_ms: i64,
    /// Latest timestamp for which book state is known.
    pub open_run_end_ms: i64,
    pub price_low: Decimal,
    pub price_high: Decimal,
}

/// One constant summed-quantity interval in a visual price range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualLiquidityRun {
    /// Synchronization generation. Visual runs never bridge generations.
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Sum of all captured base buckets in this visual range.
    pub quantity: Decimal,
    /// Inclusive observation timestamp.
    pub start_ms: i64,
    /// Exclusive change timestamp.
    pub end_ms: i64,
}

/// One factual change between two visual-range quantities.
///
/// Window clipping, retention clipping, snapshot starts, coverage ends, gap
/// boundaries and levels that left a sliding depth view
/// ([`LiquidityRun::left_view`]) are excluded. Consumers may therefore turn reductions into
/// neutral "displayed liquidity decreased" events without inventing causes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiquidityTransition {
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Exchange timestamp at which the new total became observable.
    pub timestamp_ms: i64,
    /// Summed displayed quantity immediately before the observation.
    pub before: Decimal,
    /// Summed displayed quantity immediately after the observation.
    pub after: Decimal,
}

/// Complete output of one grouping sweep.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupedLiquidity {
    /// Constant visual-range intervals.
    pub runs: Vec<VisualLiquidityRun>,
    /// Honest, interior before/after observations.
    pub transitions: Vec<LiquidityTransition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct GroupKey {
    generation: u64,
    side: u8,
    price_bucket: Decimal,
}

impl GroupKey {
    fn new(generation: u64, side: RestingSide, price_bucket: Decimal) -> Self {
        Self {
            generation,
            side: side_key(side),
            price_bucket,
        }
    }

    fn public_side(self) -> RestingSide {
        if self.side == 0 {
            quantick_orderbook::BookSide::Bid
        } else {
            quantick_orderbook::BookSide::Ask
        }
    }
}

#[derive(Debug, Default)]
struct Change {
    starts: Decimal,
    ends: Decimal,
    /// Quantity whose observation ended here: it stops being drawn, and
    /// nothing is said about where it went.
    left_view: Decimal,
    observed: bool,
}

/// Return the visual-range lower edge containing `price`.
#[must_use]
pub fn bucket_for_price(price: Decimal, grouping: EffectiveGrouping) -> Decimal {
    (price / grouping.bucket_width).floor() * grouping.bucket_width
}

/// Sweep base RLE runs into summed visual ranges.
///
/// All supplied base runs are considered before the visual-range intersection
/// is tested. This is important for partially visible ranges: off-screen base
/// buckets still contribute to the honest total of the visible range.
#[must_use]
pub fn sweep_grouped_runs<'a>(
    runs: impl IntoIterator<Item = &'a LiquidityRun>,
    coverage: impl IntoIterator<Item = &'a CoverageSegment>,
    grouping: EffectiveGrouping,
    window: GroupingWindow,
) -> GroupedLiquidity {
    if window.end_ms <= window.start_ms
        || window.price_high <= window.price_low
        || grouping.bucket_width <= Decimal::ZERO
    {
        return GroupedLiquidity::default();
    }

    let render_end = window.end_ms.min(window.open_run_end_ms);
    if render_end < window.start_ms {
        return GroupedLiquidity::default();
    }

    let coverage: BTreeMap<u64, (i64, Option<i64>)> = coverage
        .into_iter()
        .map(|segment| (segment.generation, (segment.start_ms, segment.end_ms)))
        .collect();
    let mut groups: BTreeMap<GroupKey, BTreeMap<i64, Change>> = BTreeMap::new();
    // A visual range starts within one width at or below its base bucket, so
    // a base bucket a full width outside the window cannot reach it; only the
    // rest pay for the division, once per distinct base bucket.
    let reach_low = window.price_low - grouping.bucket_width;
    let reach_high = window.price_high + grouping.bucket_width;
    let mut visual: BTreeMap<Decimal, Option<Decimal>> = BTreeMap::new();

    for run in runs {
        if run.start_ms > render_end || run.end_ms.is_some_and(|end_ms| end_ms <= window.start_ms) {
            continue;
        }
        if run.price_bucket <= reach_low || run.price_bucket >= reach_high {
            continue;
        }
        let Some(price_bucket) = *visual.entry(run.price_bucket).or_insert_with(|| {
            let price_bucket = bucket_for_price(run.price_bucket, grouping);
            let bucket_high = price_bucket + grouping.bucket_width;
            (bucket_high > window.price_low && price_bucket < window.price_high)
                .then_some(price_bucket)
        }) else {
            continue;
        };

        let key = GroupKey::new(run.generation, run.side, price_bucket);
        let changes = groups.entry(key).or_default();
        let start_ms = run.start_ms.max(window.start_ms);
        if start_ms <= render_end {
            let start = changes.entry(start_ms).or_default();
            start.starts += run.quantity;
            start.observed |= run.start_ms >= window.start_ms;
        }

        if let Some(end_ms) = run.end_ms
            && end_ms >= window.start_ms
            && end_ms <= render_end
        {
            let end = changes.entry(end_ms).or_default();
            if run.left_view {
                end.left_view += run.quantity;
            } else {
                end.ends += run.quantity;
                end.observed = true;
            }
        }
    }

    let mut output = GroupedLiquidity::default();
    for (key, changes) in groups {
        let side = key.public_side();
        let mut quantity = Decimal::ZERO;
        let mut interval_start = window.start_ms;

        for (timestamp_ms, change) in changes {
            let before = quantity;
            let after = before - change.ends - change.left_view + change.starts;
            debug_assert!(after >= Decimal::ZERO, "grouped liquidity became negative");
            if after == before {
                continue;
            }

            if before > Decimal::ZERO && timestamp_ms > interval_start {
                output.runs.push(VisualLiquidityRun {
                    generation: key.generation,
                    side,
                    price_bucket: key.price_bucket,
                    quantity: before,
                    start_ms: interval_start,
                    end_ms: timestamp_ms.min(render_end),
                });
            }

            if change.observed
                && timestamp_ms > window.start_ms
                && timestamp_ms < window.end_ms
                && transition_is_inside_coverage(&coverage, key.generation, timestamp_ms)
            {
                output.transitions.push(LiquidityTransition {
                    generation: key.generation,
                    side,
                    price_bucket: key.price_bucket,
                    timestamp_ms,
                    before: before - change.left_view,
                    after,
                });
            }
            quantity = after;
            interval_start = timestamp_ms;
        }

        if quantity > Decimal::ZERO && render_end > interval_start {
            output.runs.push(VisualLiquidityRun {
                generation: key.generation,
                side,
                price_bucket: key.price_bucket,
                quantity,
                start_ms: interval_start,
                end_ms: render_end,
            });
        }
    }

    // Unstable is exact here: a group's intervals and observations are
    // disjoint in time, so no two entries share a whole key.
    output.runs.sort_unstable_by(|a, b| {
        a.start_ms
            .cmp(&b.start_ms)
            .then_with(|| a.end_ms.cmp(&b.end_ms))
            .then_with(|| a.generation.cmp(&b.generation))
            .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
    });
    output.transitions.sort_unstable_by(|a, b| {
        a.timestamp_ms
            .cmp(&b.timestamp_ms)
            .then_with(|| a.generation.cmp(&b.generation))
            .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
            .then_with(|| a.price_bucket.cmp(&b.price_bucket))
    });
    output
}

fn transition_is_inside_coverage(
    coverage: &BTreeMap<u64, (i64, Option<i64>)>,
    generation: u64,
    timestamp_ms: i64,
) -> bool {
    coverage.get(&generation).is_some_and(|(start_ms, end_ms)| {
        timestamp_ms > *start_ms && end_ms.is_none_or(|end_ms| timestamp_ms < end_ms)
    })
}

fn side_key(side: RestingSide) -> u8 {
    match side {
        quantick_orderbook::BookSide::Bid => 0,
        quantick_orderbook::BookSide::Ask => 1,
    }
}

#[cfg(test)]
#[path = "grouping_tests.rs"]
mod grouping_tests;
