//! The frame's book moved onto the price axis being painted now.
//!
//! Cells, gaps, reductions and the best bid and ask hold normalized y on the
//! price window they were projected for ([`HeatmapProjection::price_window`]);
//! the bubbles reproject their prices on the current axis every frame. While
//! a vertical pan or zoom waits for the worker, the painter maps the first
//! onto the second, so both land on the same price in the same frame. Price
//! is linear in normalized y, so the map is affine.
use super::HeatmapProjection;

/// The affine map from normalized y on the projected price window to
/// normalized y on the current one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PriceShift {
    scale: f64,
    offset: f64,
}

impl PriceShift {
    const NONE: Self = Self {
        scale: 1.0,
        offset: 0.0,
    };

    /// The shift from `projection`'s price window to `axis`, a `(low, high)`
    /// range; `None` when either is unknown, degenerate or they are the same.
    #[must_use]
    pub fn between(projection: &HeatmapProjection, axis: (f64, f64)) -> Option<Self> {
        let built = projection.price_window?;
        let (low, high) = (decimal_f64(built.low)?, decimal_f64(built.high)?);
        let span = axis.1 - axis.0;
        let shift = Self {
            scale: (high - low) / span,
            offset: (axis.1 - high) / span,
        };
        (span.is_finite() && span > 0.0 && shift.offset.is_finite() && shift != Self::NONE)
            .then_some(shift)
    }

    /// Normalized `y` on the projected window, on the current one. Not
    /// clamped: a row the pan moved off the axis is clipped by the painter.
    #[must_use]
    pub fn y(self, y: f64) -> f64 {
        y * self.scale + self.offset
    }
}

fn decimal_f64(value: rust_decimal::Decimal) -> Option<f64> {
    rust_decimal::prelude::ToPrimitive::to_f64(&value)
}

#[cfg(test)]
#[path = "price_shift_tests.rs"]
mod price_shift_tests;
