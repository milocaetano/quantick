//! A pane's bands, cut from its area in the window's points: the header strip
//! on top, the layout-tab strip at the bottom, the flow pane's chrome, a lane's
//! span across the chart and the jump-to-live chip on the time strip.
//!
//! Contract: one geometry for paint and pointer, so a click can never miss the
//! pixels it aims at. Every cut clamps inside its area, never inverting a box.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: f32, top: f32, right: f32, bottom: f32) -> FlowRect {
        FlowRect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The chip's click region is its paint: right-aligned inside the strip,
    /// inset on every side, so the click can never miss the pixels.
    #[test]
    fn the_live_chip_sits_inside_the_strips_right_end() {
        let strip = rect(0.0, 576.0, 800.0, 600.0);
        assert_eq!(
            live_chip_rect(strip),
            rect(738.0, 579.0, 794.0, 597.0),
            "margin {LIVE_CHIP_MARGIN_PX}, width {LIVE_CHIP_WIDTH_PX}, inset {LIVE_CHIP_VPAD_PX}"
        );
    }

    /// The header is a strip carved off the pane, not an overlay: the selector
    /// must never be painted across market data.
    #[test]
    fn the_pane_header_costs_the_chart_its_own_height() {
        let area = rect(0.0, 0.0, 400.0, 600.0);
        let bands = split_pane_header(area, 24.0);
        assert_eq!(bands.header, rect(0.0, 0.0, 400.0, 24.0));
        assert_eq!(
            bands.chart,
            rect(0.0, 24.0, 400.0, 600.0),
            "no gap, no overlap"
        );
        let short = split_pane_header(rect(0.0, 0.0, 400.0, 10.0), 24.0);
        assert_eq!(short.chart.height(), 0.0, "a short pane never inverts");
    }

    /// A layout selector belongs to one pane, so its footer is carved from that
    /// pane rather than overlaid on market data or reserved once globally.
    #[test]
    fn the_layout_strip_costs_each_pane_its_own_footer() {
        let bands = split_pane_layout_strip(rect(20.0, 10.0, 420.0, 610.0), 28.0);
        assert_eq!(bands.body, rect(20.0, 10.0, 420.0, 582.0), "no overlap");
        assert_eq!(bands.layout_strip, rect(20.0, 582.0, 420.0, 610.0));

        let tiny = split_pane_layout_strip(rect(0.0, 0.0, 100.0, 10.0), 28.0);
        assert_eq!(tiny.body.height(), 0.0, "a tiny band never inverts");
        assert_eq!(tiny.layout_strip.height(), 10.0, "the footer stays bounded");
    }

    /// The flow header block is the band and the side row, ending where the
    /// framed chart begins.
    #[test]
    fn the_flow_header_reaches_down_to_the_chart() {
        let carved = split_flow_pane(rect(100.0, 50.0, 900.0, 650.0), 1.0);
        assert_eq!(carved.header, rect(100.0, 50.0, 900.0, 104.0));
        assert_eq!(carved.header.bottom, carved.chart.top);
    }

    #[test]
    fn a_lane_span_keeps_the_charts_height() {
        let span = lane_span(rect(100.0, 20.0, 900.0, 600.0), (30.0, 50.0));
        assert_eq!(span, rect(130.0, 20.0, 150.0, 600.0));
    }
}
