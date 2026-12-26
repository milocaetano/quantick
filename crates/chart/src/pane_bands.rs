//! A pane's bands, cut from its area in the window's points: the header strip
//! on top, the flow pane's chrome, a lane's span across the chart and the
//! jump-to-live chip on the time strip.
//!
//! Contract: one geometry for paint and pointer, so a click can never miss the
//! pixels it aims at. The pane splits clamp inside their area, never inverting
//! a box; the lane span and the chip trust their caller's offsets and strip.
//! Owned here, headless; the window converts [`FlowRect`].

use crate::flow_band::{FlowPaneLayout, flow_pane_layout_scaled};
use crate::flow_geometry::FlowRect;

/// Width of the jump-to-live chip on the time strip, in pixels.
pub const LIVE_CHIP_WIDTH_PX: f32 = 56.0;

/// Gap between the chip and the strip's right edge, in pixels.
pub const LIVE_CHIP_MARGIN_PX: f32 = 6.0;

/// Vertical inset of the chip inside the strip, in pixels.
pub const LIVE_CHIP_VPAD_PX: f32 = 3.0;

/// A pane's area, split into the strip its header sits in and the chart below it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneHeaderBands {
    pub header: FlowRect,
    pub chart: FlowRect,
}

/// Carve a pane's header strip off the top of its area (§11); the rest is the
/// chart. The header is a strip rather than an overlay so it is never painted
/// across market data.
#[must_use]
pub fn split_pane_header(area: FlowRect, height: f32) -> PaneHeaderBands {
    let split_y = (area.top + height).min(area.bottom);
    PaneHeaderBands {
        header: FlowRect {
            bottom: split_y,
            ..area
        },
        chart: FlowRect {
            top: split_y,
            ..area
        },
    }
}

/// Carve the flow pane's band, side headers and framed chart out of its area.
#[must_use]
pub fn split_flow_pane(area: FlowRect, scale: f32) -> FlowPaneLayout {
    flow_pane_layout_scaled(area.left, area.top, area.right, area.bottom, scale)
}

/// The full-height slice of `chart` between two offsets from its left edge.
#[must_use]
pub fn lane_span(chart: FlowRect, (from, to): (f32, f32)) -> FlowRect {
    FlowRect {
        left: chart.left + from,
        right: chart.left + to,
        ..chart
    }
}

/// Where the jump-to-live chip sits (audit F6): right-aligned inside the
/// history segment of the time strip — the live end of the axis, which is
/// where the eye looks for the way back. One geometry for the input region
/// and the paint, so the click can never miss the pixels.
#[must_use]
pub fn live_chip_rect(history_strip: FlowRect) -> FlowRect {
    FlowRect {
        left: history_strip.right - LIVE_CHIP_MARGIN_PX - LIVE_CHIP_WIDTH_PX,
        top: history_strip.top + LIVE_CHIP_VPAD_PX,
        right: history_strip.right - LIVE_CHIP_MARGIN_PX,
        bottom: history_strip.bottom - LIVE_CHIP_VPAD_PX,
    }
}

/// What the last price may take of the time `row` while a jump-to-live chip stands in
/// `strip`, a part of it: the chip keeps its room at the strip's near end.
#[must_use]
pub fn past_live_chip(row: FlowRect, strip: Option<FlowRect>) -> FlowRect {
    let room = LIVE_CHIP_WIDTH_PX + 2.0 * LIVE_CHIP_MARGIN_PX;
    let left = strip.map_or(row.left, |strip| strip.left + room);
    FlowRect { left, ..row }
}

#[cfg(test)]
#[path = "pane_bands_tests.rs"]
mod pane_bands_tests;
