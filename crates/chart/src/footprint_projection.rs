//! Exact footprint grouping and compact quantity/zone presentation, shared
//! by chart adapters without a renderer.
pub mod heat;

use quantick_engine::{BarFootprint, FootprintLevel, Side, StackedZone};
use rust_decimal::{
    Decimal,
    prelude::{FromPrimitive as _, ToPrimitive as _},
};
use std::collections::BTreeMap;

pub use crate::constants::ADAPTIVE_FLOOR_BARS;
use crate::constants::{
    ADAPTIVE_FLOOR_PERCENTILE, QTY_MILLIONS_FROM, QTY_THOUSANDS_FROM, QTY_WHOLE_FROM,
};

/// Fold a ladder onto rows `k` buckets tall. `k = 1` is the identity; the
/// merge is exact because display buckets are integer multiples of capture
/// buckets sharing the zero anchor.
pub fn regroup(fp: &BarFootprint, k: i64) -> BTreeMap<i64, FootprintLevel> {
    let mut rows: BTreeMap<i64, FootprintLevel> = BTreeMap::new();
    for (&bucket, level) in fp.levels() {
        let row = rows.entry(bucket.div_euclid(k)).or_default();
        row.buy = row.buy.saturating_add(level.buy);
        row.sell = row.sell.saturating_add(level.sell);
        row.trade_count += level.trade_count;
    }
    rows
}

/// Abbreviate a quantity for a fixed-width cell: `58.1k`, `1.2M`, `736`,
/// `0.52`, `0.004`. At most two decimals below 100 (a sub-cent value keeps
/// its significant digits), so a dense ladder's cells keep one visual weight.
pub fn fmt_qty(qty: Decimal) -> String {
    let value = qty.to_f64().unwrap_or(0.0);
    let magnitude = value.abs();
    // Suffix thresholds sit at the value that *rounds* to the next unit:
    // 999.96k would print "1000.0k" — seven glyphs where the cell budget
    // assumes five — so it rolls to "1.0M" instead.
    if magnitude >= QTY_MILLIONS_FROM {
        format!("{:.1}M", value / 1_000_000.0)
    } else if magnitude >= QTY_THOUSANDS_FROM {
        format!("{:.1}k", value / 1_000.0)
    } else if magnitude >= QTY_WHOLE_FROM {
        format!("{value:.0}")
    } else if value == value.trunc() {
        // A whole number of contracts is written as one: "92.00" spends two
        // fifths of a cell on characters that carry nothing, width taken out of
        // the font size every other number is drawn at.
        format!("{value:.0}")
    } else {
        quantick_engine::display::display_f64(value)
    }
}

/// A delta for display: a value that *rounds* to zero prints as an unsigned
/// `"0"` — "-0.00" reads as broken software, and the sign on nothing is a
/// wrong-side whisper. Returns `None` exactly when the row is balanced at
/// display resolution, so callers can also skip the winner color.
pub fn fmt_delta(delta: Decimal) -> Option<String> {
    let text = fmt_qty(delta);
    if text
        .trim_start_matches('-')
        .chars()
        .all(|c| c == '0' || c == '.')
    {
        return None;
    }
    Some(text)
}

/// A bar's whole-ladder delta: who won the bar. Saturating, like every
/// other quantity fold here — a corrupt feed must not panic the paint.
pub fn bar_delta(fp: &BarFootprint) -> Decimal {
    fp.levels()
        .values()
        .fold(Decimal::ZERO, |sum, cell| sum.saturating_add(cell.delta()))
}

/// One stacked zone spanning one or more adjacent bars, in display buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZoneMark {
    pub first_slot: usize,
    pub last_slot: usize,
    pub low_bucket: i64,
    pub high_bucket: i64,
    pub side: Side,
}

/// Coalesce per-bar stacked zones across adjacent bars: a zone continuing at
/// an overlapping price range in the next bar is one market fact, not two
/// marks. Then keep at most `cap`, tallest stacks first — and report whether
/// anything was dropped, because a silently thinned signal reads as absence.
pub fn coalesce_zones(mut zones: Vec<(usize, StackedZone)>, cap: usize) -> (Vec<ZoneMark>, bool) {
    zones.sort_by_key(|(slot, zone)| (*slot, zone.low_bucket, zone.side == Side::Sell));
    let mut marks: Vec<ZoneMark> = Vec::new();
    for (slot, zone) in zones {
        let merged = marks.iter_mut().find(|mark| {
            mark.side == zone.side
                && slot > mark.first_slot
                && slot <= mark.last_slot + 1
                && zone.low_bucket <= mark.high_bucket
                && zone.high_bucket >= mark.low_bucket
        });
        match merged {
            Some(mark) => {
                mark.last_slot = mark.last_slot.max(slot);
                mark.low_bucket = mark.low_bucket.min(zone.low_bucket);
                mark.high_bucket = mark.high_bucket.max(zone.high_bucket);
            }
            None => marks.push(ZoneMark {
                first_slot: slot,
                last_slot: slot,
                low_bucket: zone.low_bucket,
                high_bucket: zone.high_bucket,
                side: zone.side,
            }),
        }
    }
    let dropped = marks.len() > cap;
    if dropped {
        // Tallest stacks carry the most memory; ties resolve by place so the
        // pick is deterministic frame over frame.
        marks.sort_by_key(|mark| {
            (
                std::cmp::Reverse(mark.high_bucket - mark.low_bucket),
                mark.first_slot,
                mark.low_bucket,
            )
        });
        marks.truncate(cap);
        marks.sort_by_key(|mark| (mark.first_slot, mark.low_bucket));
    }
    (marks, dropped)
}

/// The adaptive imbalance quantity floor: the 60th percentile of per-row
/// total volume over the newest closed bars; one fixed number cannot serve
/// WIN contracts and BTC fractions at once. Closed bars only, independent of
/// what is on screen, so the highlights of history never move while read.
/// The config surface adds a manual override on top.
pub fn adaptive_min_qty<'a>(ladders: impl Iterator<Item = &'a BarFootprint>) -> Decimal {
    let mut volumes: Vec<f64> = ladders
        .flat_map(|fp| fp.levels().values())
        .map(|level| level.volume().to_f64().unwrap_or(0.0))
        .collect();
    if volumes.is_empty() {
        return Decimal::ZERO;
    }
    // Only the p60 is read, so partition around it (linear) instead of sorting.
    // The caller caches this until its source changes.
    let index = (volumes.len().saturating_sub(1)) * ADAPTIVE_FLOOR_PERCENTILE / 100;
    let (_, p60, _) = volumes.select_nth_unstable_by(index, f64::total_cmp);
    Decimal::from_f64(*p60).unwrap_or(Decimal::ZERO)
}

/// POC of already-regrouped rows: highest volume, ties to the lowest row —
/// the engine's own rule, restated on display rows.
pub fn poc_of(rows: &BTreeMap<i64, FootprintLevel>) -> Option<i64> {
    let mut best: Option<(i64, Decimal)> = None;
    for (&row, level) in rows {
        let volume = level.volume();
        match best {
            Some((_, best_volume)) if volume <= best_volume => {}
            _ => best = Some((row, volume)),
        }
    }
    best.map(|(row, _)| row)
}

/// Diagonal stacked zones on display rows: same rule the engine applies to
/// capture buckets, run over the rows the eye actually compares.
pub fn zones_of(
    rows: &BTreeMap<i64, FootprintLevel>,
    ratio: Decimal,
    min_qty: Decimal,
    min_run: usize,
) -> Vec<StackedZone> {
    let side_qty = |row: i64, side: Side| -> Decimal {
        rows.get(&row)
            .map(|level| match side {
                Side::Buy => level.buy,
                Side::Sell => level.sell,
            })
            .unwrap_or(Decimal::ZERO)
    };
    let dominates = |qty: Decimal, other: Decimal| -> bool {
        qty >= ratio.saturating_mul(other) && qty.saturating_sub(other) >= min_qty
    };
    let mut zones = Vec::new();
    for side in [Side::Buy, Side::Sell] {
        let buckets: Vec<i64> = rows
            .iter()
            .filter(|&(&row, level)| match side {
                Side::Buy => dominates(level.buy, side_qty(row - 1, Side::Sell)),
                Side::Sell => dominates(level.sell, side_qty(row + 1, Side::Buy)),
            })
            .map(|(&row, _)| row)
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
    zones
}

#[cfg(test)]
#[path = "footprint_projection_tests.rs"]
mod footprint_projection_tests;
