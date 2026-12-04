//! The pencil: a freehand stroke, placed by a *held drag* ([`MarkTool::freehand`]). The host
//! captures the path; the tool only draws it.
//!
//! Every point is anchored in (bar, price), so a circled cluster deforms when the vertical
//! zoom changes but stays on what was circled; a pixel shape would point at the wrong bars.

use crate::{MarkScene, MarkShape, Px, PxRect, Stroke};
#[cfg(test)]
use crate::pos2;
use crate::icons;

use super::{
    Constrain, DrawContext, DrawingStyle, MarkTool, Handles, ToolFamily, ToolShortcut,
    distance_to_segment,
};

pub(super) static TOOL: Brush = Brush;

pub(super) struct Brush;

/// The rail family the freehand tools share.
pub(super) const BRUSH_FAMILY: ToolFamily = ToolFamily {
    id: "brush",
    title: "Freehand",
    icon: icons::PENCIL_SIMPLE,
    icon_strokes: &[],
    icon_dots: &[],
    icon_letter: None,
};

impl MarkTool for Brush {
    fn id(&self) -> &'static str {
        "brush"
    }
    fn name(&self) -> &'static str {
        "Pencil"
    }
    fn settings_title(&self) -> &'static str {
        "Pencil settings"
    }
    /// The instrument, not the result: a scribble read as a snake on the rail.
    fn icon(&self) -> &'static str {
        icons::PENCIL_SIMPLE
    }
    fn hover_text(&self) -> &'static str {
        "Pencil - hold and draw (P)"
    }
    /// Zero means "as many as the gesture gives": the draft completes on release, not on an
    /// anchor count.
    fn required_points(&self) -> usize {
        0
    }
    fn freehand(&self) -> bool {
        true
    }
    /// The colour and width chosen while sketching carry on to the next stroke.
    fn remembers_last_style(&self) -> bool {
        true
    }
    fn placement_hint(&self, _placed: usize) -> Option<&'static str> {
        Some("hold and draw")
    }
    fn shortcut(&self) -> Option<ToolShortcut> {
        Some(ToolShortcut {
            key: 'P',
            shift: false,
        })
    }
    fn family(&self) -> Option<ToolFamily> {
        Some(BRUSH_FAMILY)
    }
    /// Its two ends only: a ring on every captured point is a cloud.
    fn selection_marks(&self, points: &[Px]) -> Option<Handles> {
        Some(points.first().into_iter().chain(points.last()).copied().collect())
    }
    /// No handles: a ring on every captured point is an unaimable cloud. A scribble is moved
    /// as a whole by dragging its body.
    fn handles(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) -> Option<Handles> {
        Some(Handles::new())
    }
    fn drag_handle(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _handle: usize,
        _to: Px,
        _ctxt: &DrawContext<'_>,
        _constrain: Constrain,
    ) -> Option<Handles> {
        // Unreachable: there are no handles. Answered explicitly because a tool that
        // owns its handles owns their drag too.
        None
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        _chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) {
        if points.len() < 2 {
            return;
        }
        painter.add(MarkShape::line(
            points.to_vec(),
            Stroke::new(style.width_px, style.color),
        ));
    }
    fn hit_test(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        _ctxt: &DrawContext<'_>,
    ) -> bool {
        points
            .windows(2)
            .any(|pair| distance_to_segment(position, pair[0], pair[1]) <= radius_px)
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![
                pos2(200.0, 150.0),
                pos2(230.0, 180.0),
                pos2(260.0, 150.0),
            ],
            pos2(230.0, 180.0),
        )
    }
}
