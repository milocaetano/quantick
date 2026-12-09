//! The frame's geometry: where a price is, and what is under the pointer.
//!
//! [`PaintCtx`] turns a price into a `y` and hands the lines, gutter chips
//! and tags the chart layer is made of to `quantick_chart::paper_scene`,
//! which lays them out headless. The geometry a press has to agree
//! with is the desk's (`quantick_paper::desk::geometry`); the functions at
//! the bottom of this file only carry it across the window's edge, so the ✕
//! is pressable exactly while it is painted: the paint here and the desk's
//! hit-test ask one function the same question and get the same rectangle.

use eframe::egui;
use quantick_appearance::{PremultipliedRgba, ResolvedTheme};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::paper_scene::{Desk, PaperScene};
use quantick_paper::desk::geometry::{self, Bounds, Point};
use quantick_paper::desk::geometry::{
    LINE_GRAB_RADIUS_PX, TAG_BUTTON_PX, TAG_GAP_PX, TAG_HEIGHT_PX,
};
pub(crate) use quantick_paper::desk::geometry::{clamp_tag_center, dodged_chip_y};

use crate::chart::PriceScale;

/// The desk's tag geometry the overlay is painted on: the functions the
/// press-time hit-test reads.
pub(super) const DESK: Desk = Desk {
    tag_height: TAG_HEIGHT_PX,
    tag_gap: TAG_GAP_PX,
    tag_button: TAG_BUTTON_PX,
    tag_center: clamp_tag_center,
    close_button: |tag_right, center_y| flow(geometry::close_button_rect(tag_right, center_y)),
    chip_y: dodged_chip_y,
    signed_figure: quantick_paper::format::signed_figure,
};

/// The frame geometry every paper paint step reads, and the scene it builds:
/// one struct so a tag, a chip and a line can never disagree about where the
/// plot ends.
pub(crate) struct PaintCtx<'a> {
    pub(crate) scene: PaperScene<'a>,
    /// The pane's surface theme, which every level colour is resolved in.
    pub(crate) theme: &'a ResolvedTheme,
    pub(crate) chart_rect: egui::Rect,
    /// Right edge of the tag band (`tag_band`: the candles' band, or the
    /// whole plot in tape only) — tags anchor inside it.
    pub(crate) tag_right: f32,
    /// Left edge of the price axis — lines run to it, gutter chips sit past
    /// it.
    pub(crate) axis_x: f32,
    pub(crate) scale: &'a PriceScale,
    /// The pointer, `Some` only on the pane that owns paper input.
    pub(crate) pointer: Option<egui::Pos2>,
}

impl PaintCtx<'_> {
    pub(super) fn in_range(&self, y: f32) -> bool {
        y >= self.chart_rect.top() && y <= self.chart_rect.bottom()
    }

    /// Whether the pointer is within grab range of the line at `y`.
    pub(super) fn hovers_line(&self, y: f32) -> bool {
        self.pointer.is_some_and(|pointer| {
            self.chart_rect.contains(pointer) && (pointer.y - y).abs() <= LINE_GRAB_RADIUS_PX
        })
    }

    pub(super) fn color(&self, token: quantick_appearance::Token) -> PremultipliedRgba {
        self.theme.color(token)
    }
}

/// A desk rectangle as the scene's.
fn flow(bounds: Bounds) -> FlowRect {
    FlowRect {
        left: bounds.left(),
        top: bounds.top(),
        right: bounds.right(),
        bottom: bounds.bottom(),
    }
}

/// A window point, in the desk's plain values.
pub(super) fn point(pos: egui::Pos2) -> Point {
    Point::new(pos.x, pos.y)
}

/// A desk point, back in the window's type.
pub(super) fn pos(point: Point) -> egui::Pos2 {
    egui::pos2(point.x, point.y)
}

/// A window rectangle, in the desk's plain values.
pub(super) fn bounds(rect: egui::Rect) -> Bounds {
    Bounds::from_min_max(point(rect.min), point(rect.max))
}

/// A desk rectangle, back in the window's type.
pub(super) fn rect(bounds: Bounds) -> egui::Rect {
    egui::Rect::from_min_max(pos(bounds.min), pos(bounds.max))
}

/// Where the paper tags and their controls anchor; see `geometry::tag_band`.
pub(crate) fn tag_band(candles: egui::Rect, plot: egui::Rect) -> egui::Rect {
    rect(geometry::tag_band(bounds(candles), bounds(plot)))
}

/// The ✕ zone every closable tag reserves at its right edge; see
/// `geometry::close_button_rect`.
pub(crate) fn close_button_rect(tag_right: f32, center_y: f32) -> egui::Rect {
    rect(geometry::close_button_rect(tag_right, center_y))
}

/// Whether a bracket owner's `SL`/`TP` handles paint this frame; see
/// `geometry::handles_visible`.
pub(super) fn handles_visible(
    pointer: Option<egui::Pos2>,
    reveal: bool,
    over_handle: bool,
) -> bool {
    geometry::handles_visible(pointer.map(point), reveal, over_handle)
}

/// A bracket handle's rect; see `geometry::bracket_handle_rect`.
pub(super) fn bracket_handle_rect(tag_right: f32, entry_y: f32, above: bool) -> egui::Rect {
    rect(geometry::bracket_handle_rect(tag_right, entry_y, above))
}

/// The cmd preview's line and label; see `desk::cmd::cmd_preview_layout`.
pub(crate) fn cmd_preview_layout(
    band: egui::Rect,
    axis_x: f32,
    pointer: egui::Pos2,
) -> (egui::Pos2, egui::Pos2, egui::Rect) {
    let (start, end, label) =
        quantick_paper::desk::cmd::cmd_preview_layout(bounds(band), axis_x, point(pointer));
    (pos(start), pos(end), rect(label))
}
