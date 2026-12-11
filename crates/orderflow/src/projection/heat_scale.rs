//! The one scale every heat band is coloured against, measured on the whole
//! newest book at capture resolution: never on the visible slice, the display
//! grouping or the cell cap, so wheel zoom and pan cannot recolour a level.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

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
}

/// `p(k)` over an ascending, non-empty `sorted`: the element at
/// `max(1, ceil(k * n / 100)) - 1`.
fn percentile(sorted: &[Decimal], k: usize) -> Decimal {
    let rank = (k * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
pub(crate) mod tests;
