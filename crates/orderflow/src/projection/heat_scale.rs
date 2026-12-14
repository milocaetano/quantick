//! The one scale every heat band is coloured against, measured on the newest
//! book's levels nearest the touch at capture resolution: never on the
//! visible slice, the display grouping or the cell cap, so wheel zoom and pan
//! cannot recolour a level.

use std::collections::BTreeMap;

use quantick_orderbook::BookSide;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::config::theme::PRESENCE_INTENSITY;
use crate::config::{HeatmapConfig, IntensityMode};
use crate::history::{LiquidityHistory, LiquidityRun};

/// The scale's anchors in quarter-octave indices: a value is `2^(index / 4)`.
///
/// Snapping to quarter octaves (about 19%) is what keeps colours still while
/// the book breathes, with no memory between projections: an anchor moves
/// only when its percentile crosses a boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeatScale {
    /// The quiet end: the 10th percentile, snapped down.
    pub floor_q: i32,
    /// The full end: the 99th percentile, snapped up.
    pub full_q: i32,
}

/// Narrowest and widest span between the anchors, in quarter octaves.
const MIN_SPAN_Q: i32 = 8;
const MAX_SPAN_Q: i32 = 32;

/// Price levels a side, nearest the touch, the scale is measured on. A deep
/// book (BTC: 1,850 levels a side) is mostly far dust and far round-number
/// walls; measured whole, the dust set the quiet anchor and every level a
/// trader reads climbed the ramp. A book no deeper than this is measured
/// whole.
pub(crate) const NEAR_LEVELS: usize = 200;

/// How far back the scale remembers the book, so one update cannot recolour it.
pub(crate) const SCALE_WINDOW_MS: i64 = 60_000;

impl HeatScale {
    /// The scale of the book `history` held over the last [`SCALE_WINDOW_MS`]:
    /// every size the price levels nearest the touch rested at in that
    /// window. A level that comes and goes between updates (a shallow MT5
    /// book's top wall) stays in the sample, so the anchors, and every band's
    /// colour, hold still while the book breathes.
    /// Without a book timestamp, the open runs alone. `None` when nothing
    /// holds a positive size.
    #[must_use]
    pub fn measure(history: &LiquidityHistory, config: &HeatmapConfig) -> Option<Self> {
        let sample = match history.latest_book_ms() {
            Some(latest) => near_touch(history.runs_intersecting(
                latest.saturating_sub(SCALE_WINDOW_MS),
                latest.saturating_add(1),
            )),
            None => near_touch(history.open_runs()),
        };
        Self::from_sample(sample, &config.intensity_mode)
    }

    /// The scale of `sample` (positive sizes per base price level) under `mode`.
    #[must_use]
    pub fn from_sample(mut sample: Vec<Decimal>, mode: &IntensityMode) -> Option<Self> {
        sample.retain(|quantity| *quantity > Decimal::ZERO);
        let (floor_raw, full_raw) = match mode {
            IntensityMode::Fixed(maximum) if *maximum > Decimal::ZERO => {
                (*maximum / Decimal::from(64), *maximum)
            }
            _ => {
                if sample.is_empty() {
                    return None;
                }
                sample.sort_unstable();
                (percentile(&sample, 10), percentile(&sample, 99))
            }
        };
        let full_q = (4.0 * full_raw.to_f64()?.log2() - 1e-9).ceil() as i32;
        let floor_q = (4.0 * floor_raw.to_f64()?.log2() + 1e-9).floor() as i32;
        let span_q = (full_q - floor_q).clamp(MIN_SPAN_Q, MAX_SPAN_Q);
        Some(Self {
            floor_q: full_q - span_q,
            full_q,
        })
    }

    /// The size per base price level that reads full.
    #[must_use]
    pub fn full(&self) -> f64 {
        2.0_f64.powf(f64::from(self.full_q) / 4.0)
    }

    /// The size per base price level at the quiet end.
    #[must_use]
    pub fn floor(&self) -> f64 {
        2.0_f64.powf(f64::from(self.floor_q) / 4.0)
    }

    /// Where `per_level` (resting size per base price level) sits between the
    /// anchors on a log scale, 0 at the floor and 1 at full: equal size
    /// ratios are equal steps, and at or above the 99th percentile is the top.
    #[must_use]
    pub fn position(&self, per_level: f64) -> f64 {
        if !(per_level.is_finite() && per_level > 0.0) {
            return 0.0;
        }
        let span = f64::from((self.full_q - self.floor_q).max(1));
        ((4.0 * per_level.log2() - f64::from(self.floor_q)) / span).clamp(0.0, 1.0)
    }

    /// The ramp position of `per_level` under the look's `gamma`: the
    /// position raised to it, never below the presence band, so any resting
    /// size is painted.
    #[must_use]
    pub fn intensity(&self, per_level: f64, gamma: f32) -> f32 {
        let curve = self.position(per_level).powf(f64::from(gamma)) as f32;
        curve.max(PRESENCE_INTENSITY)
    }
}

/// Every positive size `runs` held on the [`NEAR_LEVELS`] prices a side
/// nearest the touch: the highest bids and the lowest asks.
fn near_touch<'a>(runs: impl Iterator<Item = &'a LiquidityRun>) -> Vec<Decimal> {
    let mut sides: [BTreeMap<Decimal, Vec<Decimal>>; 2] = Default::default();
    for run in runs.filter(|run| run.quantity > Decimal::ZERO) {
        let side = usize::from(run.side == BookSide::Ask);
        sides[side]
            .entry(run.price_bucket)
            .or_default()
            .push(run.quantity);
    }
    let [bids, asks] = sides;
    let bids = bids.into_values().rev().take(NEAR_LEVELS);
    let asks = asks.into_values().take(NEAR_LEVELS);
    bids.chain(asks).flatten().collect()
}

/// `p(k)` over an ascending, non-empty `sorted`: the element at
/// `max(1, ceil(k * n / 100)) - 1`.
fn percentile(sorted: &[Decimal], k: usize) -> Decimal {
    let rank = (k * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
pub(crate) mod tests;
