//! The bounds a FLOW merge never crosses, and the zoom ladder that picks them.
//!
//! A region is keyed in market data and nothing else, so a closed one never
//! regroups as the tape rolls or the chart pans. A zoom region is `k` whole
//! candles counted from the series' first (`slot / k`), `k` a power of two held
//! across frames, so only a zoom step pools or splits spheres.

use super::constants::{
    FLOW_REGION_CANDLE_LADDER, FLOW_REGION_HOLD_BAND, FLOW_REGION_MIN_WIDTH_PX,
    FLOW_REGION_WINDOW_MS,
};

/// What a merged FLOW region may not cross.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlowRegionSpan {
    /// Windows of [`FLOW_REGION_WINDOW_MS`] of market time.
    #[default]
    Time,
    /// This many whole candles, counted from the series' first.
    Candles(usize),
    /// The candles of [`Self::Candles`], each region divided at the valleys
    /// of its volume-by-price profile: one sphere per peak.
    Peaks(usize),
}

impl FlowRegionSpan {
    /// The region holding a native cell of candle `slot` first printed at
    /// `timestamp_ms`.
    #[must_use]
    pub fn key(self, slot: usize, timestamp_ms: i64) -> i64 {
        match self {
            Self::Time => timestamp_ms.div_euclid(FLOW_REGION_WINDOW_MS),
            Self::Candles(candles) | Self::Peaks(candles) => {
                i64::try_from(slot / candles.max(1)).unwrap_or(i64::MAX)
            }
        }
    }

    /// The candles of a zoom region; `None` for market time.
    #[must_use]
    pub fn candles(self) -> Option<usize> {
        match self {
            Self::Time => None,
            Self::Candles(candles) | Self::Peaks(candles) => Some(candles.max(1)),
        }
    }

    /// Whether a region is divided at the valleys of its volume profile
    /// rather than merged by proximity.
    #[must_use]
    pub fn divides_at_peaks(self) -> bool {
        matches!(self, Self::Peaks(_))
    }

    /// This span's candles divided at their peaks when `peaks` says so; a
    /// span of market time stays one.
    #[must_use]
    pub fn with_peaks(self, peaks: bool) -> Self {
        match self {
            Self::Candles(candles) | Self::Peaks(candles) if peaks => Self::Peaks(candles),
            Self::Peaks(candles) => Self::Candles(candles),
            other => other,
        }
    }

    /// Whether a region merges whole before the painted clip reads it. A zoom
    /// region is many pixels wide, so clipping its cells first would regroup
    /// the region at the view's edge on every pan.
    #[must_use]
    pub(super) fn merges_before_clip(self) -> bool {
        self.candles().is_some()
    }

    /// The candles of a zoom region on a chart drawing one candle
    /// `px_per_candle` wide: the `held` rung while its region is at least
    /// [`FLOW_REGION_MIN_WIDTH_PX`] wide and its half is under
    /// [`FLOW_REGION_HOLD_BAND`] times that, otherwise the narrowest rung at
    /// least that wide (the widest when none is).
    #[must_use]
    pub fn held(held: Option<usize>, px_per_candle: f64) -> usize {
        let widest = FLOW_REGION_CANDLE_LADDER[FLOW_REGION_CANDLE_LADDER.len() - 1];
        if !(px_per_candle.is_finite() && px_per_candle > 0.0) {
            return held.unwrap_or(widest);
        }
        let width = |candles: usize| candles as f64 * px_per_candle;
        let halve_at = FLOW_REGION_MIN_WIDTH_PX * FLOW_REGION_HOLD_BAND;
        held.filter(|candles| {
            FLOW_REGION_CANDLE_LADDER.contains(candles)
                && width(*candles) >= FLOW_REGION_MIN_WIDTH_PX
                && (*candles == 1 || width(candles / 2) < halve_at)
        })
        .unwrap_or_else(|| {
            FLOW_REGION_CANDLE_LADDER
                .into_iter()
                .find(|candles| width(*candles) >= FLOW_REGION_MIN_WIDTH_PX)
                .unwrap_or(widest)
        })
    }
}

#[cfg(test)]
#[path = "region_tests.rs"]
mod region_tests;
