//! The budget fold: how a pane brings its marks inside the frame's bubble
//! budget without deleting a single contract.
//!
//! The parent module places the marks; this module decides which merge when a
//! pane is over budget, conserving every exact quantity. Nothing here reads
//! the tape or the book.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::constants::MAX_FOLD_IDS;

use super::model::{AggressionPrimitive, normalized_area_size};
use crate::config::LiveLaneStyle;
use crate::history::AggressorSide;
use crate::timeline::BarTimeline;

/// A total order over sides, so a fold can sort and group by one.
/// `AggressorSide` carries no `Ord`: it is a fact about a print, not a rank.
fn side_key(side: AggressorSide) -> u8 {
    match side {
        AggressorSide::Buy => 0,
        AggressorSide::Sell => 1,
    }
}

/// Split the frame's bubble budget between the two panes.
///
/// Split before anything is ranked: the candles' marks each carry a bar, the
/// tape's each a print, so ranked together the tape always lost.
/// The split is the tape's own width share ([`LiveLaneStyle::width_share`]),
/// not a number of its own, so a trader who drags the divider moves both.
/// While the market holds the tape away the candles spend it
/// ([`LiveLaneStyle::budget_share`]).
/// With the tape switched off the candles get the whole budget.
/// Both shares are at least two whenever the tape is on, which is what lets a
/// pane always fit: two marks is one per side, and a fold never crosses sides.
pub(super) fn pane_budgets(limit: usize, lane: &LiveLaneStyle) -> (usize, usize) {
    if !lane.enabled {
        return (limit, 0);
    }
    let share = lane.budget_share();
    let lane_budget = ((limit as f32) * share).round().max(0.0) as usize;
    let lane_budget = lane_budget.clamp(2, limit.saturating_sub(2).max(2));
    (limit.saturating_sub(lane_budget).max(2), lane_budget)
}

/// Fold `other` into `mark`, conserving every exact quantity it carried.
///
/// `mark` is the group's heaviest member ([`fold_chunk`] puts it there), so
/// the merged mark keeps its position: a quantity-weighted midpoint would
/// place a bubble where nothing traded.
/// The declared price band covers *every* member, so a range-drawing consumer
/// is told the whole zone the folded quantity came from.
fn merge_marks(
    mark: &mut AggressionPrimitive,
    other: &mut AggressionPrimitive,
    reference: Decimal,
) {
    debug_assert_eq!(mark.live, other.live, "a fold may not cross the panes");
    debug_assert_eq!(mark.side, other.side, "a fold may not cross sides");
    let total = mark.quantity + other.quantity;
    let low = mark.price_bucket.min(other.price_bucket);
    let high = (mark.price_bucket + mark.price_span).max(other.price_bucket + other.price_span);
    let total_f64 = total.to_f64().unwrap_or(0.0);
    // A fold of folds counts the marks underneath it, not the folds: a virgin
    // mark stands for itself, so it enters the sum as one.
    mark.folded_marks = mark
        .folded_marks
        .max(1)
        .saturating_add(other.folded_marks.max(1));
    mark.buy_share = if total_f64 > 0.0 {
        ((f64::from(mark.buy_share) * mark.quantity.to_f64().unwrap_or(0.0)
            + f64::from(other.buy_share) * other.quantity.to_f64().unwrap_or(0.0))
            / total_f64) as f32
    } else {
        mark.buy_share
    };
    mark.quantity = total;
    mark.trade_count = mark.trade_count.saturating_add(other.trade_count);
    mark.first_timestamp_ms = mark.first_timestamp_ms.min(other.first_timestamp_ms);
    mark.last_timestamp_ms = mark.last_timestamp_ms.max(other.last_timestamp_ms);
    mark.timestamp_quantity += other.timestamp_quantity;
    mark.matched_quantity += other.matched_quantity;
    mark.buy_quantity += other.buy_quantity;
    mark.matched_fraction = if total > Decimal::ZERO {
        (mark.matched_quantity / total)
            .to_f64()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    // Moved, never cloned, never sorted here: sorting once per absorption is
    // quadratic. `settle_ids` tidies each finished fold exactly once.
    mark.agg_ids.append(&mut other.agg_ids);
    mark.agg_id = mark.agg_id.min(other.agg_id);
    mark.liquidity_event_ids
        .append(&mut other.liquidity_event_ids);
    if mark.generation != other.generation {
        mark.generation = None;
    }
    mark.price_bucket = low;
    mark.price_span = (high - low).max(mark.price_span);
    // Sized against the reference the pane was already drawn on: merging must
    // not rescale the marks it left alone.
    mark.size = normalized_area_size(mark.quantity, reference);
}

/// Put one finished fold's id lists back in order, once, and bound them.
fn settle_ids(mark: &mut AggressionPrimitive) {
    mark.agg_ids.sort_unstable();
    mark.agg_ids.dedup();
    mark.agg_ids.truncate(MAX_FOLD_IDS);
    mark.liquidity_event_ids.sort_unstable();
    mark.liquidity_event_ids.dedup();
    mark.liquidity_event_ids.truncate(MAX_FOLD_IDS);
}

#[allow(clippy::expect_used, reason = "invariant established by the caller or constructor, stated at the call")]
/// Merge one group of compatible marks into a single mark anchored on the
/// heaviest of them — the group's point of control.
fn fold_chunk(mut chunk: Vec<AggressionPrimitive>, reference: Decimal) -> AggressionPrimitive {
    let heaviest = chunk
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            a.quantity
                .cmp(&b.quantity)
                .then_with(|| b.agg_id.cmp(&a.agg_id))
        })
        .map_or(0, |(index, _)| index);
    chunk.swap(0, heaviest);
    let mut rest = chunk.split_off(1);
    let mut merged = chunk.pop().expect("a chunk is never empty");
    for other in &mut rest {
        merge_marks(&mut merged, other, reference);
    }
    if merged.folded_marks > 0 {
        settle_ids(&mut merged);
    }
    merged
}

/// Which mark folds first, per pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FoldOrder {
    /// The candles fold their *smallest* marks together, keeping the big prints
    /// a trader reads off the compressed history untouched.
    SmallestFirst,
    /// The tape folds its *oldest* marks together: its point is the newest
    /// prints at the right edge, so budget pressure is paid at the left edge.
    OldestFirst,
}

/// Bring a pane inside its budget without deleting a single contract.
///
/// The excess is *folded*: compatible neighbours merge into one bigger mark
/// carrying the exact summed quantity and the union of their evidence, so the
/// sum of the ink is the sum of the tape whatever the budget.
/// The result can sit *above* the budget, deliberately. A fold may not cross a
/// side, a pane, or a bar, and with more of those groups than the budget has
/// marks the only way further down is to misattribute volume. The budget is a
/// performance target; correctness outranks it.
pub(super) fn fold_to_budget(
    marks: &mut Vec<AggressionPrimitive>,
    limit: usize,
    order: FoldOrder,
    reference: Decimal,
    bars: Option<&BarTimeline>,
) {
    let limit = limit.max(2);
    if marks.len() <= limit {
        return;
    }
    // Ranked by what the pane is willing to lose resolution on first, across
    // every group: the candles rank by size, the tape by age.
    match order {
        FoldOrder::SmallestFirst => marks.sort_by(|a, b| {
            a.quantity
                .cmp(&b.quantity)
                .then_with(|| a.first_timestamp_ms.cmp(&b.first_timestamp_ms))
                .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
                .then_with(|| a.price_bucket.cmp(&b.price_bucket))
                .then_with(|| a.agg_id.cmp(&b.agg_id))
        }),
        FoldOrder::OldestFirst => marks.sort_by(|a, b| {
            a.first_timestamp_ms
                .cmp(&b.first_timestamp_ms)
                .then_with(|| a.quantity.cmp(&b.quantity))
                .then_with(|| side_key(a.side).cmp(&side_key(b.side)))
                .then_with(|| a.price_bucket.cmp(&b.price_bucket))
                .then_with(|| a.agg_id.cmp(&b.agg_id))
        }),
    }

    // Only the front of that ranking is touched; the tail comes through untouched.
    let excess = marks.len() - limit;
    let (pool_len, target) = if excess * 2 <= marks.len() {
        // Twice the excess folded two-at-a-time is the smallest pool that fits,
        // so the loss is spread thin and most of the pane is untouched.
        (excess * 2, excess)
    } else {
        // Far past budget: everything folds, in even groups.
        (marks.len(), limit)
    };

    let mut ranked = std::mem::take(marks);
    let tail = ranked.split_off(pool_len);
    // What a fold may never mix: pane (clipped, sized and switched separately),
    // side (a buy and a sell are not one pressure), and bar (a mark in a bar's
    // slot claims that bar took its volume, as `regionalize_clusters` keys on
    // `bar_index`). The tape has no bars, so its marks key on `None`.
    let mut groups: BTreeMap<(bool, u8, Option<usize>), Vec<AggressionPrimitive>> = BTreeMap::new();
    for mark in ranked {
        let bar = if mark.live {
            None
        } else {
            bars.and_then(|timeline| {
                timeline
                    .locate(mark.first_timestamp_ms)
                    .map(|position| position.bar_index)
            })
        };
        groups
            .entry((mark.live, side_key(mark.side), bar))
            .or_default()
            .push(mark);
    }

    // Enough marks per fold that the pane fits, given how many groups there are
    // (two part-full groups are two marks). When the groups alone outnumber the
    // target no group size can reach it, so the search stops.
    let mut group = pool_len.div_ceil(target.max(1)).max(2);
    if groups.len() <= target.max(1) {
        let folds_at = |size: usize| -> usize {
            groups
                .values()
                .map(|members| members.len().div_ceil(size))
                .sum()
        };
        while group < pool_len && folds_at(group) > target.max(1) {
            group += 1;
        }
    }

    let mut folded: Vec<AggressionPrimitive> = Vec::with_capacity(limit + 2);
    for mut members in groups.into_values() {
        while members.len() > group {
            let rest = members.split_off(group);
            folded.push(fold_chunk(members, reference));
            members = rest;
        }
        folded.push(fold_chunk(members, reference));
    }
    folded.extend(tail);
    *marks = folded;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{DEFAULT_LIVE_LANE_SHARE, MAX_LIVE_LANE_SHARE, MIN_LIVE_LANE_SHARE};

    /// Widening the tape buys it more marks, because marks need room.
    ///
    /// The split is the lane's own width share rather than a constant of its
    /// own, so the one control the trader already has over the tape moves both
    /// its band and its budget. Without this the number would be a magic
    /// constant that disagrees with the canvas the moment the divider moves.
    #[test]
    fn the_tape_budget_follows_the_room_the_tape_was_given() {
        let lane_of = |share: f32| LiveLaneStyle {
            enabled: true,
            width_share: share,
            ..LiveLaneStyle::default()
        };
        let (narrow_chart, narrow_lane) = pane_budgets(100, &lane_of(MIN_LIVE_LANE_SHARE));
        let (wide_chart, wide_lane) = pane_budgets(100, &lane_of(MAX_LIVE_LANE_SHARE));
        assert!(
            wide_lane > narrow_lane,
            "a wider tape has room for more marks and did not get them"
        );
        assert!(
            wide_chart < narrow_chart,
            "and it takes that room from the candles, not from thin air"
        );
        for share in [
            f32::NAN,
            -1.0,
            5.0,
            MIN_LIVE_LANE_SHARE,
            MAX_LIVE_LANE_SHARE,
        ] {
            let (chart, lane) = pane_budgets(100, &lane_of(share));
            assert!(chart >= 2 && lane >= 2, "every pane can draw both sides");
            assert!(
                chart + lane <= 100,
                "the two shares together overspent the frame's budget"
            );
        }
        // A budget too small to split still leaves both panes able to draw.
        let (chart, lane) = pane_budgets(1, &lane_of(DEFAULT_LIVE_LANE_SHARE));
        assert!(chart >= 2 && lane >= 2);

        // With the tape switched off there is no second pane to protect, and
        // reserving a share for a band nobody is drawing would fold the candles
        // harder for nothing.
        let (all, none) = pane_budgets(
            100,
            &LiveLaneStyle {
                enabled: false,
                ..LiveLaneStyle::default()
            },
        );
        assert_eq!((all, none), (100, 0), "the candles get the whole budget");
    }

    /// A side closed by drag is the side closed by click, so a tape-only pane
    /// splits the frame by its share and a tape off gives the candles it all.
    #[test]
    fn a_closed_sides_budget_is_the_views() {
        let alone = LiveLaneStyle {
            tape_only: true,
            width_share: 0.3,
            ..LiveLaneStyle::default()
        };
        assert_eq!(pane_budgets(100, &alone), (70, 30));
        let off = LiveLaneStyle {
            enabled: false,
            ..LiveLaneStyle::default()
        };
        assert_eq!(pane_budgets(100, &off), (100, 0));
    }
}
