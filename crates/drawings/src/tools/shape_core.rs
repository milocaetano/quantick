//! The closed-outline geometry the Shapes family (rectangle, ellipse, triangle) shares: an
//! outline with an optional interior, selectable by its border always and by its middle only
//! while that interior is visible, so an invisible fill never swallows chart clicks.

use crate::icons;
use crate::{MarkScene, MarkShape, Px, PxRect, Stroke, pos2};

use super::{
    DrawContext, DrawingStyle, ToolFamily, distance_to_segment, drawing_fill, drawing_stroke,
};

/// The one rail family every closed shape declares.
pub(super) const SHAPES_FAMILY: ToolFamily = ToolFamily {
    id: "shapes",
    title: "Shapes",
    icon: icons::SHAPES,
    icon_strokes: &[],
    icon_dots: &[],
    icon_letter: None,
};

/// Segments in an ellipse outline. Fixed so the shape does not change with zoom; 48 are
/// already sub-pixel on a full-height ellipse.
const ELLIPSE_SEGMENTS: usize = 48;

/// The ellipse inscribed in the box spanned by two corners, as a closed
/// polygon in winding order.
pub(super) fn ellipse_outline(corners: [Px; 2]) -> Vec<Px> {
    let rect = PxRect::from_two_pos(corners[0], corners[1]);
    let centre = rect.center();
    let radius = rect.size() / 2.0;
    (0..ELLIPSE_SEGMENTS)
        .map(|step| {
            let angle = std::f32::consts::TAU * step as f32 / ELLIPSE_SEGMENTS as f32;
            pos2(
                centre.x + radius.x * angle.cos(),
                centre.y + radius.y * angle.sin(),
            )
        })
        .collect()
}

/// Paint a closed outline with the drawing's fill and stroke. The fill is a separate pass,
/// so the halo (`fill_alpha: 0`) paints only the outline.
pub(super) fn paint_outline(painter: &mut MarkScene, style: DrawingStyle, outline: &[Px]) {
    if outline.len() < 3 {
        return;
    }
    if style.fill_alpha > 0 {
        painter.add(MarkShape::convex_polygon(
            outline.to_vec(),
            drawing_fill(style),
            Stroke::NONE,
        ));
    }
    let stroke = drawing_stroke(style);
    let mut closed: Vec<Px> = outline.to_vec();
    closed.push(outline[0]);
    painter.add(MarkShape::line(closed, stroke));
}

/// Whether `position` is inside a closed polygon — the even-odd ray cast.
fn inside(outline: &[Px], position: Px) -> bool {
    let mut inside = false;
    let mut previous = outline[outline.len() - 1];
    for &current in outline {
        let crosses = (current.y > position.y) != (previous.y > position.y);
        if crosses {
            let span = previous.y - current.y;
            if span.abs() > f32::EPSILON {
                let x = current.x + (position.y - current.y) / span * (previous.x - current.x);
                if position.x < x {
                    inside = !inside;
                }
            }
        }
        previous = current;
    }
    inside
}

/// Hit-test a closed outline: the border always, the interior only while the fill is
/// visible.
pub(super) fn hit_outline(
    outline: &[Px],
    position: Px,
    radius_px: f32,
    ctxt: &DrawContext<'_>,
) -> bool {
    if outline.len() < 3 {
        return false;
    }
    let on_border = outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .any(|(start, end)| distance_to_segment(position, *start, *end) <= radius_px);
    on_border || (ctxt.style.fill_alpha > 0 && inside(outline, position))
}

#[cfg(test)]
#[path = "shape_core_tests.rs"]
mod shape_core_tests;
