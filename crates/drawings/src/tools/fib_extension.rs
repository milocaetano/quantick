use crate::icons;
#[cfg(test)]
use crate::pos2;
use crate::{MarkScene, Px, PxRect};

use super::fib::{self, FibKind, FibPayload};
use super::{DrawContext, DrawingPayload, DrawingStyle, MarkTool, PointerHint, ToolShortcut};

pub(super) static TOOL: FibExtension = FibExtension;

pub(super) struct FibExtension;

impl MarkTool for FibExtension {
    fn id(&self) -> &'static str {
        "fib-extension"
    }
    fn name(&self) -> &'static str {
        "Fib extension"
    }
    fn settings_title(&self) -> &'static str {
        "Fib extension settings"
    }
    fn icon(&self) -> &'static str {
        icons::ROWS_PLUS_TOP
    }
    fn icon_strokes(&self) -> super::IconStrokes {
        fib::FIB_EXTENSION_ICON
    }
    fn icon_dots(&self) -> super::IconDots {
        fib::FIB_EXTENSION_DOTS
    }
    fn icon_letter(&self) -> Option<super::IconLetter> {
        Some(fib::FIB_EXTENSION_LETTER)
    }
    /// No key is named: `Shift+F` flattens the position (see [`Self::shortcut`]). It names the
    /// icon's letter, `P` for the projection, since the registry calls the tool *extension*.
    fn hover_text(&self) -> &'static str {
        "Fib extension (P for projection) - drag the leg"
    }
    fn placement_hint(&self, placed: usize) -> Option<&'static str> {
        match placed {
            1 => Some("Release or click at the end of the leg"),
            _ => None,
        }
    }
    fn required_points(&self) -> usize {
        FibKind::Extension.required_points()
    }
    /// Two for every new extension, three for a legacy one that keeps projecting from its
    /// saved origin.
    fn accepts_points(&self, count: usize) -> bool {
        FibKind::Extension.accepts_points(count)
    }
    /// No key of its own: `Shift+F` is also *flatten*, and the rail reads shortcuts with
    /// `key_pressed`, which does not consume them. An order key is not something a drawing
    /// tool may share; the family flyout reaches it in two clicks.
    fn shortcut(&self) -> Option<ToolShortcut> {
        None
    }
    fn family(&self) -> Option<super::ToolFamily> {
        Some(fib::FIB_FAMILY)
    }
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(FibPayload::new(FibKind::Extension))
    }
    fn extra_tab(&self) -> Option<&'static str> {
        Some("Levels")
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        fib::paint(painter, chart_rect, style, points, ctxt);
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        fib::hit_test(chart_rect, points, position, radius_px, ctxt)
    }
    fn drag_payload_handle(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        ctxt: &DrawContext<'_>,
    ) -> Option<Box<dyn DrawingPayload>> {
        fib::drag_reach(chart_rect, points, handle, to, ctxt)
    }
    fn handle_hint(&self, handle: usize) -> Option<PointerHint> {
        (handle == fib::REACH_HANDLE).then_some(PointerHint::ResizeSide { handle })
    }
    fn pointer_hint(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        ctxt: &DrawContext<'_>,
    ) -> Option<PointerHint> {
        fib::reach_hint(chart_rect, points, position, ctxt)
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![pos2(100.0, 100.0), pos2(200.0, 200.0)],
            // Past the last anchor on the 100 % level: a fresh extension's
            // levels start there (see `Extend::for_kind`), so that is where
            // the object can be grabbed.
            pos2(250.0, 300.0),
        )
    }
}
