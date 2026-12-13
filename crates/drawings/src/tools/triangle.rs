use crate::{MarkScene, Px, PxRect};
#[cfg(test)]
use crate::pos2;
use crate::icons;

use super::shape_core::{SHAPES_FAMILY, hit_outline, paint_outline};
use super::{
    Constrain, DrawContext, DrawingStyle, MarkTool, ToolFamily, drawing_stroke, off_line_by,
};

/// The shortest a born triangle's third corner may stand off the first side, in pixels:
/// the pointer sits on that side when the drag lets go. Corner handles move freely after.
const MIN_BORN_HEIGHT_PX: f32 = 12.0;

pub(super) static TOOL: Triangle = Triangle;

pub(super) struct Triangle;

impl MarkTool for Triangle {
    fn id(&self) -> &'static str {
        "triangle"
    }
    fn name(&self) -> &'static str {
        "Triangle"
    }
    fn settings_title(&self) -> &'static str {
        "Triangle settings"
    }
    fn icon(&self) -> &'static str {
        icons::TRIANGLE
    }
    fn hover_text(&self) -> &'static str {
        "Triangle - drag a side, then click the third corner"
    }
    fn required_points(&self) -> usize {
        3
    }
    fn placement_hint(&self, placed: usize) -> Option<&'static str> {
        match placed {
            1 => Some("Drag out the first side"),
            2 => Some("Move to shape it, click to place"),
            _ => None,
        }
    }
    /// The third corner never lands on the first side (see [`MIN_BORN_HEIGHT_PX`]). The
    /// constraint is ignored: a triangle has no obvious side for Shift to hold level.
    fn pending_anchor(
        &self,
        placed: &[Px],
        cursor: Px,
        _constrain: Constrain,
    ) -> Px {
        let [start, end] = placed else {
            return cursor;
        };
        off_line_by(*start, *end, cursor, MIN_BORN_HEIGHT_PX)
    }
    fn family(&self) -> Option<ToolFamily> {
        Some(SHAPES_FAMILY)
    }
    fn supports_fill(&self) -> bool {
        true
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        _chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) {
        match points {
            // The first side while the drag shapes it: the outline only exists once three
            // corners do, so this rubber band is the gesture's only feedback.
            [start, end] => {
                painter.line_segment([*start, *end], drawing_stroke(style));
            }
            [_, _, _] => paint_outline(painter, style, points),
            _ => {}
        }
    }
    fn hit_test(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        points.len() == 3 && hit_outline(points, position, radius_px, ctxt)
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![
                pos2(100.0, 200.0),
                pos2(200.0, 100.0),
                pos2(300.0, 200.0),
            ],
            pos2(200.0, 200.0),
        )
    }
}

#[cfg(test)]
#[path = "triangle_tests.rs"]
mod triangle_tests;
