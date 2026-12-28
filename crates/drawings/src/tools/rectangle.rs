use crate::{MarkScene, Px, PxRect, pos2};
use quantick_engine::invariant::Invariant;
use std::any::Any;

use crate::icons;
use serde::{Deserialize, Serialize};

use super::shape_core::SHAPES_FAMILY;
use super::{
    Constrain, DrawContext, DrawingPayload, DrawingStyle, Handles, MarkTool, PointerHint,
    ToolFamily, ToolShortcut, drawing_fill, drawing_stroke,
};

/// Registry id, for callers that gate on this one shape (the strategy seat: two anchors
/// honestly bound a price region).
pub const TOOL_ID: &str = "rectangle";

/// On-disk preset shape: only the tool-owned config, never coordinates.
const PRESET_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RectanglePresetData {
    version: u32,
    #[serde(default)]
    extend_right: bool,
    /// A preset or layout written before the left extension existed loads with it off.
    #[serde(default)]
    extend_left: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RectanglePayload {
    /// Run the band to the chart's right edge, whatever the second anchor says. The anchors
    /// are untouched, so switching it off restores the drawn span. An armed strategy reads it:
    /// the region never expires off the right anchor.
    pub extend_right: bool,
    /// The mirror of `extend_right`, to the left edge; an armed strategy's region is then
    /// active before its left anchor too.
    pub extend_left: bool,
}

/// About half a centimetre: how far inside a side the band reaches whose click extends
/// the rectangle that way.
pub(crate) const EDGE_ZONE_PX: f32 = 18.0;
/// Half the width of the strip around a side line that grabs that side.
const BORDER_PX: f32 = 4.0;
/// How near a corner its own resize handle takes the pointer, so no side zone reaches it.
const CORNER_PX: f32 = crate::gesture::DRAWING_ANCHOR_RADIUS_PX;
/// The side handles' indices follow the four corner handles: the side line
/// of the first anchor, then the second's.
const FIRST_SIDE_HANDLE: usize = 4;
const SECOND_SIDE_HANDLE: usize = FIRST_SIDE_HANDLE + 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// What the pointer is on. Cursor, hit-test and click all read this one answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// On a side line, not a corner: a drag moves that side sideways.
    Border(Side),
    /// The band just inside a side: one click runs that side to the chart edge.
    Extend(Side),
    /// Anywhere else inside: a double click puts back the original size.
    Inside,
}

/// The zone under `position`, or `None` off the rectangle and on its corners. A side
/// already run to the chart edge has no line or band; each band takes at most a third of
/// the drawn width.
fn zone_at(
    points: &[Px],
    chart_rect: PxRect,
    payload: &RectanglePayload,
    position: Px,
) -> Option<Zone> {
    let [first, second] = points else {
        return None;
    };
    let drawn = PxRect::from_two_pos(*first, *second);
    let on_corner = [
        drawn.left_top(),
        drawn.right_top(),
        drawn.right_bottom(),
        drawn.left_bottom(),
    ]
    .iter()
    .any(|corner| corner.distance_sq(position) <= CORNER_PX * CORNER_PX);
    if on_corner || position.y < drawn.top() || position.y > drawn.bottom() {
        return None;
    }
    let band = EDGE_ZONE_PX.min(drawn.width() / 3.0);
    for (side, edge, inward, extended) in [
        (Side::Left, drawn.left(), 1.0, payload.extend_left),
        (Side::Right, drawn.right(), -1.0, payload.extend_right),
    ] {
        if extended {
            continue;
        }
        let depth = (position.x - edge) * inward;
        if depth.abs() <= BORDER_PX {
            return Some(Zone::Border(side));
        }
        if depth > BORDER_PX && depth <= band {
            return Some(Zone::Extend(side));
        }
    }
    screen_rect(points, chart_rect, payload)
        .contains(position)
        .then_some(Zone::Inside)
}

impl RectanglePayload {
    /// One click: a band runs its side to the chart edge. Answers whether anything changed.
    fn apply_click(&mut self, zone: Zone) -> bool {
        match zone {
            Zone::Extend(Side::Left) => self.extend_left = true,
            Zone::Extend(Side::Right) => self.extend_right = true,
            Zone::Border(_) | Zone::Inside => return false,
        }
        true
    }

    /// A double click inside: back to the original size. Answers whether anything changed;
    /// a rectangle already at its original size leaves the double click to the chart.
    fn apply_double_click(&mut self, zone: Zone) -> bool {
        let extended = self.extend_left || self.extend_right;
        if matches!(zone, Zone::Border(_)) || !extended {
            return false;
        }
        (self.extend_left, self.extend_right) = (false, false);
        true
    }
}

impl DrawingPayload for RectanglePayload {
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(self.clone())
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| self == other)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn export_preset(&self) -> Option<toml::Value> {
        toml::Value::try_from(RectanglePresetData {
            version: PRESET_FORMAT_VERSION,
            extend_right: self.extend_right,
            extend_left: self.extend_left,
        })
        .ok()
    }
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Ok(data) = RectanglePresetData::deserialize(value.clone()) else {
            return false;
        };
        if data.version != PRESET_FORMAT_VERSION {
            return false;
        }
        self.extend_right = data.extend_right;
        self.extend_left = data.extend_left;
        true
    }
}

/// The rectangle's screen span, run to the chart's edges when the payload extends it.
/// Paint, hit-test and the double click share it.
fn screen_rect(points: &[Px], chart_rect: PxRect, payload: &RectanglePayload) -> PxRect {
    let mut rect = PxRect::from_two_pos(points[0], points[1]);
    if payload.extend_right {
        rect.max.x = rect.max.x.max(chart_rect.right());
    }
    if payload.extend_left {
        rect.min.x = rect.min.x.min(chart_rect.left());
    }
    rect
}

fn payload_of<'a>(ctxt: &'a DrawContext<'_>) -> &'a RectanglePayload {
    ctxt.payload
        .as_any()
        .downcast_ref::<RectanglePayload>()
        .invariant("a rectangle always carries a rectangle payload")
}

/// Four stable grab points built from the two diagonal anchors. Handle identity follows
/// anchor components, not sorted screen sides, so a drag across the opposite corner keeps
/// following the pointer.
fn rectangle_handles(points: &[Px]) -> Option<Handles> {
    let [first, second] = points else {
        return None;
    };
    Some(Handles::from_slice(&[
        *first,
        pos2(second.x, first.y),
        *second,
        pos2(first.x, second.y),
    ]))
}

/// Move the two anchor components owned by one corner while the diagonally
/// opposite corner stays fixed; a side handle moves one anchor's x.
fn resize_from_corner(points: &[Px], handle: usize, to: Px) -> Option<Handles> {
    let [first, second] = points else {
        return None;
    };
    let (first, second) = match handle {
        0 => (to, *second),
        1 => (pos2(first.x, to.y), pos2(to.x, second.y)),
        2 => (*first, to),
        3 => (pos2(to.x, first.y), pos2(second.x, to.y)),
        FIRST_SIDE_HANDLE => (pos2(to.x, first.y), *second),
        SECOND_SIDE_HANDLE => (*first, pos2(to.x, second.y)),
        _ => return None,
    };
    Some(Handles::from_slice(&[first, second]))
}

/// The handle of the side line on `side`; it follows anchors, not screen sides.
fn side_handle(points: &[Px], side: Side) -> usize {
    let first_is_left = points[0].x <= points[1].x;
    if (side == Side::Left) == first_is_left {
        FIRST_SIDE_HANDLE
    } else {
        SECOND_SIDE_HANDLE
    }
}

pub(super) static TOOL: Rectangle = Rectangle;

pub(super) struct Rectangle;

impl MarkTool for Rectangle {
    fn id(&self) -> &'static str {
        TOOL_ID
    }
    fn name(&self) -> &'static str {
        "Rectangle"
    }
    fn settings_title(&self) -> &'static str {
        "Rectangle settings"
    }
    fn icon(&self) -> &'static str {
        icons::RECTANGLE
    }
    fn hover_text(&self) -> &'static str {
        "Rectangle - click two corners or drag (R)"
    }
    fn required_points(&self) -> usize {
        2
    }
    fn shortcut(&self) -> Option<ToolShortcut> {
        Some(ToolShortcut {
            key: 'R',
            shift: false,
        })
    }
    fn levels_span_the_body(&self) -> bool {
        true
    }
    fn family(&self) -> Option<ToolFamily> {
        Some(SHAPES_FAMILY)
    }
    fn supports_fill(&self) -> bool {
        true
    }
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(RectanglePayload::default())
    }
    fn extra_tab(&self) -> Option<&'static str> {
        Some("Region")
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        if points.len() == 2 {
            let rect = screen_rect(points, chart_rect, payload_of(ctxt));
            painter.rect_filled(rect, 0.0, drawing_fill(style));
            painter.rect_stroke(rect, 0.0, drawing_stroke(style));
        }
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        if points.len() != 2 {
            return false;
        }
        let rect = screen_rect(points, chart_rect, payload_of(ctxt));
        if !rect.expand(radius_px).contains(position) {
            return false;
        }
        // The interior takes part only while the fill is visible; an outline-only
        // rectangle lets clicks through its middle reach the chart.
        ctxt.style.fill_alpha > 0 || !rect.shrink(radius_px).contains(position)
    }
    fn handles(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) -> Option<Handles> {
        rectangle_handles(points)
    }
    fn drag_handle(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        _ctxt: &DrawContext<'_>,
        // A corner changes two independent edges; there is no angle to level.
        _constrain: Constrain,
    ) -> Option<Handles> {
        resize_from_corner(points, handle, to)
    }
    fn handle_hint(&self, handle: usize) -> Option<PointerHint> {
        matches!(handle, FIRST_SIDE_HANDLE | SECOND_SIDE_HANDLE)
            .then_some(PointerHint::ResizeSide { handle })
    }
    fn pointer_hint(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        ctxt: &DrawContext<'_>,
    ) -> Option<PointerHint> {
        match zone_at(points, chart_rect, payload_of(ctxt), position)? {
            Zone::Border(side) => Some(PointerHint::ResizeSide {
                handle: side_handle(points, side),
            }),
            Zone::Extend(_) => Some(PointerHint::ExtendSide),
            Zone::Inside => None,
        }
    }
    fn click(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        payload: &mut dyn DrawingPayload,
    ) -> bool {
        let Some(payload) = payload.as_any_mut().downcast_mut::<RectanglePayload>() else {
            return false;
        };
        zone_at(points, chart_rect, payload, position).is_some_and(|zone| payload.apply_click(zone))
    }
    fn double_click(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        payload: &mut dyn DrawingPayload,
    ) -> bool {
        let Some(payload) = payload.as_any_mut().downcast_mut::<RectanglePayload>() else {
            return false;
        };
        zone_at(points, chart_rect, payload, position)
            .is_some_and(|zone| payload.apply_double_click(zone))
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![pos2(100.0, 100.0), pos2(200.0, 200.0)],
            pos2(150.0, 150.0),
        )
    }
}

#[cfg(test)]
#[path = "rectangle_tests.rs"]
mod rectangle_tests;
