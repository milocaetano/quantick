//! The one scale every heat band is coloured against, measured on the whole
//! newest book at capture resolution: never on the visible slice, the display
//! grouping or the cell cap, so wheel zoom and pan cannot recolour a level.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use crate::config::theme::PRESENCE_INTENSITY;
use crate::config::{HeatmapConfig, IntensityMode};
use crate::history::LiquidityHistory;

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

impl HeatScale {
    /// The scale of the newest book `history` holds: its open runs, both sides,
    /// every price; failing those, every retained run of the newest
    /// generation. `None` when neither holds a positive size.
    #[must_use]
    pub fn measure(history: &LiquidityHistory, config: &HeatmapConfig) -> Option<Self> {
        let mut sample: Vec<Decimal> = history
            .open_runs()
            .map(|run| run.quantity)
            .filter(|quantity| *quantity > Decimal::ZERO)
            .collect();
        if sample.is_empty() {
            let newest = history.runs().map(|run| run.generation).max();
            sample = history
                .runs()
                .filter(|run| Some(run.generation) == newest)
                .map(|run| run.quantity)
                .filter(|quantity| *quantity > Decimal::ZERO)
                .collect();
        }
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

/// `p(k)` over an ascending, non-empty `sorted`: the element at
/// `max(1, ceil(k * n / 100)) - 1`.
fn percentile(sorted: &[Decimal], k: usize) -> Decimal {
    let rank = (k * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
pub(crate) mod tests;
