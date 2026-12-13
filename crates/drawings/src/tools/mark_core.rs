//! The shared body of the trade marks: a filled arrow stamped on one bar, at the pointer's
//! price or, with the magnet, clear of the candle. Unlike the two-anchor [`super::arrow`]
//! vector, a mark is a one-click stamp: "I acted on this bar".
//!
//! The magnet ([`super::AnchorSnap`]) snaps to the bar's low (up) or high (down). The glyph
//! is offset from the anchor and sized in screen *pixels*, so it neither drifts off the
//! candle nor grows when the zoom changes.

use crate::{MarkScene, MarkShape, Px, PxRect, Stroke, pos2};

use super::{DrawContext, DrawingPayload, DrawingStyle, GlyphSize, ToolFamily};

/// The rail family the marks share; not Lines, since marking an entry and drawing a trend
/// are not looked for in the same place.
pub(super) const MARKS_FAMILY: ToolFamily = ToolFamily {
    id: "marks",
    title: "Marks",
    icon: crate::icons::ARROW_FAT_UP,
    icon_strokes: &[],
    icon_dots: &[],
    icon_letter: None,
};

/// Gap between the candle's extreme and the mark's tip, in pixels.
const MARK_GAP_PX: f32 = 6.0;
pub(super) const DEFAULT_MARK_PX: f32 = 24.0;
pub(super) const MIN_MARK_PX: f32 = 10.0;
pub(super) const MAX_MARK_PX: f32 = 64.0;
/// Ratio of the arrowhead's half-width to the mark's height.
const HEAD_HALF_WIDTH: f32 = 0.5;
/// Ratio of the shaft's half-width to the mark's height.
const SHAFT_HALF_WIDTH: f32 = 0.2;
/// How much of the total height the head takes.
const HEAD_SHARE: f32 = 0.5;

/// Which way the mark points, which is also which extreme it hangs from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    /// Points up, sits below the bar's low: a buy.
    Up,
    /// Points down, sits above the bar's high: a sell.
    Down,
}

impl Direction {
    /// Screen-space sign: down the screen is +y, so an up mark grows -y.
    const fn sign(self) -> f32 {
        match self {
            Self::Up => 1.0,
            Self::Down => -1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct MarkPayload {
    pub size_px: f32,
}

impl Default for MarkPayload {
    fn default() -> Self {
        Self {
            size_px: DEFAULT_MARK_PX,
        }
    }
}

impl DrawingPayload for MarkPayload {
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(self.clone())
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| other == self)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    /// A preset carries the size, not the colour (the shared style's job), so one preset
    /// applies to both directions.
    fn export_preset(&self) -> Option<toml::Value> {
        let mut table = toml::value::Table::new();
        table.insert(
            "size_px".to_owned(),
            toml::Value::Float(f64::from(self.size_px)),
        );
        Some(toml::Value::Table(table))
    }
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Some(size) = value.get("size_px").and_then(toml::Value::as_float) else {
            return false;
        };
        self.size_px = (size as f32).clamp(MIN_MARK_PX, MAX_MARK_PX);
        true
    }
}

pub(super) fn glyph_size(payload: &dyn DrawingPayload) -> Option<GlyphSize> {
    payload
        .as_any()
        .downcast_ref::<MarkPayload>()
        .map(|payload| GlyphSize {
            px: payload.size_px,
            min: MIN_MARK_PX,
            max: MAX_MARK_PX,
        })
}

pub(super) fn set_glyph_size(payload: &mut dyn DrawingPayload, px: f32) {
    if let Some(payload) = payload.as_any_mut().downcast_mut::<MarkPayload>() {
        payload.size_px = px.clamp(MIN_MARK_PX, MAX_MARK_PX);
    }
}

fn size_of(ctxt: &DrawContext<'_>) -> f32 {
    ctxt.payload
        .as_any()
        .downcast_ref::<MarkPayload>()
        .map_or(DEFAULT_MARK_PX, |payload| payload.size_px)
}

/// The seven points of the arrow, tip first, in screen space.
///
/// `anchor` is the pointer's price, or the bar's extreme with the magnet on; the shape hangs
/// off it in pixels, keeping the mark outside the candle. `inverted` mirrors the hang: the
/// anchor is a *price*, and upside down the outside of the candle is the other direction.
pub(super) fn outline(anchor: Px, direction: Direction, size_px: f32, inverted: bool) -> Vec<Px> {
    let sign = direction.sign() * if inverted { -1.0 } else { 1.0 };
    let head = size_px * HEAD_SHARE;
    let head_half = size_px * HEAD_HALF_WIDTH;
    let shaft_half = size_px * SHAFT_HALF_WIDTH;
    // Tip nearest the candle, so the mark reads as an arrow *into* its bar.
    let tip = pos2(anchor.x, anchor.y + sign * MARK_GAP_PX);
    let shoulder = tip.y + sign * head;
    let tail = tip.y + sign * size_px;
    vec![
        tip,
        pos2(anchor.x - head_half, shoulder),
        pos2(anchor.x - shaft_half, shoulder),
        pos2(anchor.x - shaft_half, tail),
        pos2(anchor.x + shaft_half, tail),
        pos2(anchor.x + shaft_half, shoulder),
        pos2(anchor.x + head_half, shoulder),
    ]
}

pub(super) fn paint(
    painter: &mut MarkScene,
    style: DrawingStyle,
    points: &[Px],
    direction: Direction,
    ctxt: &DrawContext<'_>,
) {
    let Some(anchor) = points.first() else {
        return;
    };
    let outline = outline(*anchor, direction, size_of(ctxt), ctxt.scale.is_inverted());
    if ctxt.halo {
        // The halo pass paints stroke geometry only, like every other tool.
        painter.add(MarkShape::closed_line(
            outline,
            Stroke::new(style.width_px, style.color),
        ));
        return;
    }
    // Solid, not outlined, so it reads as a placed mark. The arrow is not convex, so
    // it is painted as its two convex parts.
    let opaque = style.color.to_array()[3] == u8::MAX;
    for part in convex_parts(&outline, opaque) {
        painter.add(MarkShape::convex_polygon(part, style.color, Stroke::NONE));
    }
}

/// The arrow [`outline`] split into the head's triangle and the shaft's rectangle. An
/// opaque shaft starts inside the head to cover the anti-aliased seam; a translucent one
/// butts at the shoulders, since an overlap would composite twice into a darker band.
pub(super) fn convex_parts(outline: &[Px], opaque: bool) -> [Vec<Px>; 2] {
    let [
        tip,
        head_left,
        waist_left,
        foot_left,
        foot_right,
        waist_right,
        head_right,
    ] = outline
    else {
        return [outline.to_vec(), Vec::new()];
    };
    let overlap = if opaque {
        (waist_left.y - tip.y) * 0.5
    } else {
        0.0
    };
    let inner = |waist: &Px| pos2(waist.x, waist.y - overlap);
    [
        vec![*tip, *head_left, *head_right],
        vec![
            inner(waist_left),
            *foot_left,
            *foot_right,
            inner(waist_right),
        ],
    ]
}

pub(super) fn hit_test(
    points: &[Px],
    position: Px,
    radius_px: f32,
    direction: Direction,
    ctxt: &DrawContext<'_>,
) -> bool {
    let Some(anchor) = points.first() else {
        return false;
    };
    let size = size_of(ctxt);
    let outline = outline(*anchor, direction, size, ctxt.scale.is_inverted());
    // The shape's bounding box grown by the grab radius: a small solid mark on a
    // moving chart is too hard to hit on its true edge.
    let mut bounds = PxRect::from_min_max(outline[0], outline[0]);
    for point in &outline {
        bounds.extend_with(*point);
    }
    bounds.expand(radius_px).contains(position)
}

#[cfg(test)]
#[path = "mark_core_tests.rs"]
mod mark_core_tests;
