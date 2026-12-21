//! Shared bubble paint measurements; toolkit colors remain with the painter.
/// Label font size as a fraction of the bubble radius, and the range it is
/// held to.
const LABEL_FONT_SCALE: f32 = 0.68;
const LABEL_MIN_FONT_PX: f32 = 8.0;
const LABEL_MAX_FONT_PX: f32 = 11.0;

/// A bubble label's font size for its painted radius, snapped down to whole
/// points so a label never outgrows the fit it was sized for.
/// Each distinct size is a new glyph size in the painter's font atlas: a
/// continuous size grows it on every zoom step until it is wiped and rebuilt,
/// so labels take one of the few whole sizes between the bounds instead.
#[must_use]
pub fn label_font_px(radius: f32) -> f32 {
    (radius * LABEL_FONT_SCALE)
        .floor()
        .clamp(LABEL_MIN_FONT_PX, LABEL_MAX_FONT_PX)
}

/// Angle a pie starts at: straight up. Screen y grows downward, so a positive
/// sweep from here runs clockwise, the direction a pie chart is read in.
pub const PIE_START_ANGLE: f32 = -std::f32::consts::FRAC_PI_2;

/// Gap between a folded bubble's disc and the ring that marks it as a fold,
/// in points.
pub const FOLD_RING_GAP: f32 = 2.0;
/// Stroke width of that ring.
pub const FOLD_RING_WIDTH: f32 = 1.0;

/// Its alpha: below the rim's, because a fold ring is a caveat about the mark,
/// not part of it.
pub const FOLD_RING_ALPHA: f32 = 0.55;

/// Width, in pixels, of the rule dividing the trail from the tape. It is the fold
/// handle too, so it reads as a part of the pane's frame.
pub const LANE_DIVIDER_WIDTH_PX: f32 = 2.0;

/// Dash and gap of the live-time line.
pub const LANE_NOW_DASH_PX: f32 = 6.0;
pub const LANE_NOW_GAP_PX: f32 = 3.0;
/// Stroke width of the live-time line.
pub const LANE_MARK_WIDTH_PX: f32 = 1.0;

/// Pixel slack for deciding that a gap boundary coincides with the chart edge:
/// an exact float comparison would miss by a rounding bit.
pub const GAP_EDGE_EPSILON: f32 = 0.5;

/// How near a leading gap's boundary the pointer brings out its reason, and how
/// far from the pointer the reason stands.
pub const GAP_HOVER_PX: f32 = 6.0;

/// How far down the canvas the stack above the key may push it, as a share
/// of the canvas height. Past it the key stands down instead of printing over
/// the chips; nothing it says is data.
pub const MAX_LEGEND_TOP_INSET_FRAC: f32 = 0.5;
/// The key's hairline, included in its published painted footprint.
pub const LEGEND_BORDER_WIDTH_PX: f32 = 0.75;

/// Normalized sizes of the two sample prints in the settings preview.
pub const PREVIEW_LARGE_PRINT_SIZE: f32 = 0.85;
pub const PREVIEW_SMALL_PRINT_SIZE: f32 = 0.45;

/// Matched fraction of the preview's consuming print: mid-range.
pub const PREVIEW_MATCHED_FRACTION: f32 = 0.6;

/// Buy share of the preview's summarized print, lopsided so the sectors differ.
pub const PREVIEW_SUMMARY_BUY_SHARE: f32 = 0.62;

/// A muted hairline keeps execution order readable behind the volume discs:
/// its width in pixels and its unmultiplied RGBA colour.
pub const PATH_WIDTH_PX: f32 = 0.8;
pub const PATH_RGBA: [u8; 4] = [142, 166, 177, 95];

/// The tape's best bid and best ask lines stand out over the book: bold,
/// in the side's own colour at full opacity ([`crate::projection::BboPath`]),
/// each laid on its own side of the spread
/// ([`crate::projection::bbo_outward_offset_px`]).
pub const BBO_LINE_WIDTH_PX: f32 = 3.0;
/// The dark halo under each BBO line past the stroke on either side, in the
/// theme's label-shadow colour.
pub const BBO_HALO_PX: f32 = 1.0;
/// The median held-price span, in pixels, below which the BBO lines are
/// hidden ([`crate::projection::bbo_zoom_needed`]): four stroke widths, so a
/// held price reads as a step and not as a blot of its own verticals.
pub const BBO_MIN_STEP_SPAN_PX: f32 = 4.0 * BBO_LINE_WIDTH_PX;
/// Shown BBO lines stay until the median held-price span narrows below this
/// share of [`BBO_MIN_STEP_SPAN_PX`]: a live top of the book sliding through
/// the window moves the median every frame, and a span resting near the
/// floor never flickers the lines on and off.
pub const BBO_HIDE_SHARE: f32 = 2.0 / 3.0;

/// Chart width below which the chart legend hides, in pixels.
pub const LEGEND_MIN_CHART_WIDTH_PX: f32 = 150.0;
/// Gap between a legend glyph and its label, in pixels.
pub const LEGEND_GLYPH_GAP_PX: f32 = 5.0;
/// Space a legend entry keeps after its label, in pixels.
pub const LEGEND_ENTRY_PADDING_PX: f32 = 10.0;
/// Legend panel distance from the chart corner, in pixels.
pub const LEGEND_OUTER_MARGIN_PX: f32 = 6.0;
/// Legend panel padding around its entries, in pixels.
pub const LEGEND_INNER_MARGIN_PX: f32 = 7.0;
/// Narrowest legend panel, in pixels.
pub const LEGEND_MIN_PANEL_WIDTH_PX: f32 = 120.0;
/// Narrowest legend content column, in pixels.
pub const LEGEND_MIN_CONTENT_WIDTH_PX: f32 = 100.0;
/// Legend row height on the chart, in pixels.
pub const LEGEND_ROW_HEIGHT_PX: f32 = 17.0;
/// Gap between legend entries and rows, in pixels.
pub const LEGEND_ENTRY_GAP_PX: f32 = 3.0;
/// Legend panel corner radius, in pixels.
pub const LEGEND_CORNER_RADIUS_PX: f32 = 4.0;
/// Legend label size, in points.
pub const LEGEND_FONT_PX: f32 = 10.0;
/// Height of one legend entry, in pixels: its label centres in it, its glyph on its midline.
pub const LEGEND_ENTRY_HEIGHT_PX: f32 = 14.0;
/// Width of the liquidity ramp glyph, in pixels.
pub const LEGEND_HEAT_WIDTH_PX: f32 = 42.0;
/// Height of the liquidity ramp glyph, in pixels.
pub const LEGEND_HEAT_HEIGHT_PX: f32 = 8.0;
/// Width of a buy or sell aggression dot glyph, in pixels.
pub const LEGEND_DOT_WIDTH_PX: f32 = 12.0;
/// Width of a depletion, L2 reduction or L2 gap band glyph, in pixels.
pub const LEGEND_BAND_WIDTH_PX: f32 = 18.0;

/// Gap between the retained-edge line and its label, in pixels.
pub const RETAINED_EDGE_LABEL_GAP_PX: f32 = 4.0;
/// Retained-edge label distance below the lane top, in pixels.
pub const RETAINED_EDGE_LABEL_TOP_PX: f32 = 20.0;

#[cfg(test)]
#[path = "painting_tests.rs"]
mod painting_tests;
