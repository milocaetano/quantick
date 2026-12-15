//! The exact lane's cell cap over its held runs.
//!
//! Past the cap, the lane keeps its strongest bands. The settled runs are
//! held in the cap's order ([`LaneRuns::ranked`]), so a pass places only the
//! bands it keeps, plus the few it built fresh, however long the window.
//! A band's start orders it as its x does: the lane's clock gives each
//! millisecond its own x, and only a lane that holds that is capped here.

use std::cmp::Reverse;

use rust_decimal::Decimal;

use super::run_cache::LaneRuns;
use crate::grouping::GroupingWindow;
use crate::projection::heat_cells::{DraftCell, PriceRows};
use crate::timeline::BarTimeline;

/// Where a fresh band stands among bands tied on quantity, generation,
/// bucket and start, as the drafts list them: a run's band (`0`) by the
/// run's start, end and side and the band's part, the current book's rows
/// (`1`) after every run, by their position.
pub(super) type Tie = (u8, i64, i64, bool, usize);

/// A band built this pass: its tie, the instant its band begins, the band.
pub(super) type Fresh = (Tie, i64, DraftCell);

/// The cap's order: biggest quantity first, then generation, bucket, start
/// and tie.
type Key = (Reverse<Decimal>, u64, Decimal, i64, Tie);

/// The lane window the bands are placed in.
pub(super) struct LaneCut<'a> {
    pub(super) window: GroupingWindow,
    pub(super) width: Decimal,
    pub(super) timeline: &'a BarTimeline,
    pub(super) cap: usize,
}

/// The bands the cap keeps, in its order, and how many it drops; `None`
/// when they fit under the cap (all are kept, in the drafts' own order) or
/// the lane's clock is too fine to order bands by their start.
pub(super) fn select(
    runs: &LaneRuns,
    cut: &LaneCut<'_>,
    rows: &mut PriceRows,
    fresh: Vec<Fresh>,
) -> Option<(Vec<DraftCell>, usize)> {
    let (lane_start_ms, lane_end_ms) = cut.timeline.lane_bounds_ms()?;
    let span = (lane_end_ms - lane_start_ms).max(1) as f64;
    if span * cut.timeline.region_count() as f64 >= 2f64.powi(40) {
        return None;
    }
    let (start_ms, high) = (cut.window.start_ms, cut.window.price_high);
    // A range shows when it reaches into the prices: `bucket + width > low`.
    let lowest = cut.window.price_low - cut.width;
    let held: usize = runs
        .held_between(lowest, high)
        .filter(|(bucket, _)| rows.get(**bucket).is_some())
        .map(|(_, count)| count)
        .sum();
    // A settled run the window's start clips is among the fresh bands.
    let clipped = runs
        .buckets_starting_before(start_ms)
        .filter(|bucket| *bucket > lowest && *bucket < high && rows.get(*bucket).is_some())
        .count();
    let total = held - clipped + fresh.len();
    if total <= cut.cap {
        return None;
    }
    let mut fresh: Vec<(Key, DraftCell)> = fresh
        .into_iter()
        .map(|(tie, from_ms, draft)| {
            let key = (
                Reverse(draft.quantity),
                draft.generation,
                draft.price_bucket,
                from_ms,
                tie,
            );
            (key, draft)
        })
        .collect();
    fresh.sort_unstable_by_key(|(key, _)| *key);
    let mut fresh = fresh.into_iter().peekable();
    let x = |time_ms: i64| {
        cut.timeline
            .locate_in_lane_clamped(time_ms)
            .map(|position| position.normalized)
    };
    let mut kept = Vec::with_capacity(cut.cap);
    for &(Reverse(quantity), generation, price_bucket, from_ms, to_ms, ask, peak) in runs.ranked() {
        if kept.len() == cut.cap {
            break;
        }
        if from_ms < start_ms || price_bucket <= lowest || price_bucket >= high {
            continue;
        }
        let Some((y0, y1)) = rows.get(price_bucket) else {
            continue;
        };
        let key = (
            Reverse(quantity),
            generation,
            price_bucket,
            from_ms,
            (0, from_ms, to_ms, ask, 0),
        );
        while kept.len() < cut.cap
            && let Some((_, draft)) = fresh.next_if(|(other, _)| *other < key)
        {
            kept.push(draft);
        }
        if kept.len() == cut.cap {
            break;
        }
        let (x0, x1) = (x(from_ms)?, x(to_ms)?);
        kept.push(DraftCell {
            generation,
            side: if ask {
                quantick_orderbook::BookSide::Ask
            } else {
                quantick_orderbook::BookSide::Bid
            },
            price_bucket,
            quantity,
            peak,
            x0,
            x1,
            y0,
            y1,
            at_ms: runs.since((generation, ask, price_bucket), from_ms),
            carried: false,
            time_averaged: false,
            current_book: false,
            lead_span: None,
        });
    }
    kept.extend(fresh.take(cut.cap - kept.len()).map(|(_, draft)| draft));
    debug_assert_eq!(kept.len(), cut.cap, "the counted bands fill the cap");
    Some((kept, total - cut.cap))
}
