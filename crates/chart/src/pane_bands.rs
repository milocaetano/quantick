//! A pane's bands, cut from its area in the window's points: the header strip
//! on top, the layout-tab strip at the bottom, the flow pane's chrome, a lane's
//! span across the chart, the jump-to-live chip on the time strip and the
//! corner cell past both axes.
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

/// One visible pane split into its chart body and its layout-tab footer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaneBodyBands {
    pub body: FlowRect,
    pub layout_strip: FlowRect,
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

/// Reserve a layout-tab strip `strip_height` tall inside the bottom of one
/// visible pane.
///
/// The footer is part of the pane rather than the canvas around it: two panes
/// beside or above one another therefore keep two stable selectors, whatever
/// focus does. Clamping makes a temporarily tiny band spend its available
/// height on chrome instead of producing an inverted chart rectangle.
#[must_use]
pub fn split_pane_layout_strip(area: FlowRect, strip_height: f32) -> PaneBodyBands {
    let split_y = (area.bottom - strip_height).max(area.top);
    PaneBodyBands {
        body: FlowRect {
            bottom: split_y,
            ..area
        },
        layout_strip: FlowRect {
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

/// The cell in the bottom-right corner of a pane's outer plot rectangle,
/// `gutter` wide and `strip` tall: where a price gutter meets a time strip.
/// Cut from the pane, not from either axis, so it stays one cell however many
/// gutters and strips the pane holds.
#[must_use]
pub fn corner_cell(pane: FlowRect, gutter: f32, strip: f32) -> FlowRect {
    FlowRect {
        left: (pane.right - gutter).max(pane.left),
        top: (pane.bottom - strip).max(pane.top),
        ..pane
    }
}

#[cfg(test)]
#[path = "pane_bands_tests.rs"]
mod pane_bands_tests;
