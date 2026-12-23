//! The price rows a frame is built over: the visible axis padded on each side
//! ([`read_range`]), held while a vertical pan or a price zoom stays well
//! inside them, and read again before the axis reaches their edge.
//!
//! The painter maps a frame built on one price window onto the axis painted
//! now ([`MarketTransform`](crate::projection::MarketTransform)), so heat built past the
//! axis is already there when a drag exposes it, on the same frame as the
//! bubbles. Holding the rows also holds what they key: the settled half is
//! not rebuilt, and the adaptive grouping, measured on the span the rows were
//! opened for, does not flip mid-gesture nor when only the padding is renewed.
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

use crate::{HeatmapConfig, PriceWindow};

/// Half screens of price read past each edge of the visible axis. Three, so
/// the axis may double around any price on it, an edge included, with half a
/// screen of the old one still read when the wider rows are asked for.
const READ_AHEAD_HALF_SCREENS: u8 = 3;
/// The share of the visible span left past either edge under which the rows
/// are read again.
const RENEW_MARGIN: f64 = 0.25;
/// How far the visible span may grow or shrink, either way, from the span
/// the rows were opened for before they are grouped again: a hysteresis wide
/// enough that a gesture's zoom never regroups.
const ZOOM_BAND: f64 = 2.0;

/// The `(low, high)` prices the worker reads for a `visible` axis: a margin
/// past each edge, in proportion to its span, so the cost of a read is bounded
/// by what is on screen.
pub(crate) fn read_range(visible: (f64, f64)) -> (f64, f64) {
    let pad = (visible.1 - visible.0) * f64::from(READ_AHEAD_HALF_SCREENS) / 2.0;
    (visible.0 - pad, visible.1 + pad)
}

/// The rows a frame is built over. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PriceRows {
    /// `(low, high)`: the [`read_range`] of the axis they were last read for.
    window: (f64, f64),
    /// The visible span the rows were opened on: what the grouping reads.
    span: f64,
}

impl PriceRows {
    /// `held` again while `visible` is well inside it, else rows read around
    /// `visible`, grouped as `held` was unless the zoom left its band.
    pub(super) fn next(held: Option<&Self>, visible: (f64, f64)) -> Self {
        let span = visible.1 - visible.0;
        let grouped =
            held.filter(|held| span * ZOOM_BAND >= held.span && span <= held.span * ZOOM_BAND);
        let margin = span * RENEW_MARGIN;
        let ahead = grouped.filter(|held| {
            held.window.0 <= visible.0 - margin && visible.1 + margin <= held.window.1
        });
        ahead.copied().unwrap_or_else(|| Self {
            window: read_range(visible),
            span: grouped.map_or(span, |held| held.span),
        })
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
    let screens = 1 + usize::from(READ_AHEAD_HALF_SCREENS);
    HeatmapConfig {
        max_visible_cells: config.max_visible_cells.saturating_mul(screens),
        ..config.clone()
    }
}

#[cfg(test)]
#[path = "price_rows_tests.rs"]
mod engine_price_rows_tests;
