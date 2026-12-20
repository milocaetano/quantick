//! The price rows a frame is built over: the visible axis padded by a screen
//! on each side, held while a vertical pan or a price zoom stays inside it.
//!
//! The painter maps a frame built on one price window onto the axis painted
//! now ([`MarketTransform`](crate::projection::MarketTransform)), so heat built past the
//! axis is already there when a drag exposes it, on the same frame as the
//! bubbles. Holding the rows also holds what they key: the settled half is
//! not rebuilt, and the adaptive grouping, measured on the span the rows were
//! opened for, does not flip mid-gesture.
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use crate::{HeatmapConfig, PriceWindow};

/// Screens of price built past each edge of the visible axis.
const OVERSCAN_SCREENS: u8 = 1;
/// How far the visible span may grow or shrink, either way, from the span
/// the rows were opened for before they are opened again: a hysteresis wide
/// enough that a gesture's zoom never regroups.
const ZOOM_BAND: f64 = 2.0;

/// The rows a frame is built over. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PriceRows {
    /// `(low, high)`: the visible axis the rows were opened on, padded.
    window: (f64, f64),
    /// The visible span the rows were opened on: what the grouping reads.
    span: f64,
}

impl PriceRows {
    /// `held` again while it still holds `visible`, else rows opened on it.
    pub(super) fn next(held: Option<&Self>, visible: (f64, f64)) -> Self {
        held.filter(|held| held.holds(visible))
            .copied()
            .unwrap_or_else(|| Self::around(visible))
    }

    fn around(visible: (f64, f64)) -> Self {
        let span = visible.1 - visible.0;
        let pad = span * f64::from(OVERSCAN_SCREENS);
        Self {
            window: (visible.0 - pad, visible.1 + pad),
            span,
        }
    }

    fn holds(&self, visible: (f64, f64)) -> bool {
        let span = visible.1 - visible.0;
        visible.0 >= self.window.0
            && visible.1 <= self.window.1
            && span * ZOOM_BAND >= self.span
            && span <= self.span * ZOOM_BAND
    }

    /// The exact price window the frame is projected on; `None` when it is
    /// not a finite, non-degenerate window.
    pub(super) fn window(&self) -> Option<PriceWindow> {
        PriceWindow::from_f64_range(self.window)
    }

    /// The visible span the adaptive grouping resolves against.
    pub(super) fn grouping_span(&self) -> Option<Decimal> {
        Decimal::from_f64(self.span)
    }

    /// Bit-exact identity, for the projection cache's key.
    pub(super) fn bits(&self) -> [u64; 3] {
        [
            self.window.0.to_bits(),
            self.window.1.to_bits(),
            self.span.to_bits(),
        ]
    }
}

/// The configuration the history projects with: the trader's cap on
/// visible cells, granted to every screen the rows cover, so the padding
/// never thins the heat on the axis.
pub(super) fn history_config(config: &HeatmapConfig) -> HeatmapConfig {
    let screens = 1 + 2 * usize::from(OVERSCAN_SCREENS);
    HeatmapConfig {
        max_visible_cells: config.max_visible_cells.saturating_mul(screens),
        ..config.clone()
    }
}

#[cfg(test)]
#[path = "engine_price_rows_tests.rs"]
mod engine_price_rows_tests;
