//! The window's half of the drawing gestures: egui's pointer read into the
//! plain frames `quantick_drawings::gesture` takes, and its answers carried
//! out. Nothing here decides what a gesture does.

use eframe::egui;
use quantick_drawings::gesture::{
    self, Band, GestureCursor, PaneGestures, PlacementDefaults, PlacementOptions, PlacementOutcome,
};

use super::primary_button::pane_chrome_hit;
use crate::drawings::{Drawings, egui_rect, pos, px, to_color32};
use crate::plot_area::PlotAreas;

/// The egui cursor a gesture's cursor names.
pub(super) fn cursor_icon(cursor: GestureCursor) -> egui::CursorIcon {
    match cursor {
        GestureCursor::Move => egui::CursorIcon::Move,
        GestureCursor::Resize => egui::CursorIcon::ResizeNwSe,
        GestureCursor::ResizeHorizontal => egui::CursorIcon::ResizeHorizontal,
        GestureCursor::ResizeVertical => egui::CursorIcon::ResizeVertical,
        // Not a resize arrow: on Windows every horizontal resize icon is the
        // same system cursor, and the band sits right beside the side line.
        GestureCursor::ExtendSide => egui::CursorIcon::PointingHand,
        GestureCursor::NotAllowed => egui::CursorIcon::NotAllowed,
        GestureCursor::Crosshair => egui::CursorIcon::Crosshair,
        // Painted by hand at the pointer instead ([`update_placement`]).
        GestureCursor::Pencil(_) => egui::CursorIcon::None,
    }
}

/// Glyph size of the armed pencil's cursor.
const PENCIL_CURSOR_PX: f32 = 20.0;
/// The glyph sits up and right of the hot-spot dot, its tip beside it.
const PENCIL_LIFT: egui::Vec2 = egui::vec2(2.0, -2.0);

/// Whether floating chrome — the inspector, the manager, a flyout — sits over
/// `position`.
pub(super) fn over_chrome(ui: &egui::Ui, position: egui::Pos2) -> bool {
    ui.ctx()
        .layer_id_at(position)
        .is_some_and(|layer| layer != ui.layer_id())
}

/// What the placement surface reads off egui for one frame.
pub(super) struct PlacementInput<'a> {
    pub(super) ui: &'a egui::Ui,
    pub(super) areas: &'a PlotAreas,
    pub(super) bands: &'a [Band],
    pub(super) id: egui::Id,
    pub(super) history_right: f32,
}

/// One frame of drawing placement: the surface takes the pointer only while a
/// tool is armed, and the cursor and refusal the update asks for are shown.
pub(super) fn update_placement(
    gestures: &mut PaneGestures,
    drawings: &mut Drawings,
    projection: &gesture::DrawingProjection<'_>,
    input: PlacementInput<'_>,
    options: PlacementOptions,
    defaults: PlacementDefaults<'_>,
) -> PlacementOutcome {
    let ui = input.ui;
    let tool = options.tool;
    let surface = gesture::placement_surface(input.bands);
    let response = options
        .tool
        .map(|_| ui.interact(egui_rect(surface), input.id, egui::Sense::click_and_drag()));
    let (latest, pressed, released, down) = ui.input(|input| {
        let pointer = &input.pointer;
        (
            pointer.latest_pos(),
            pointer
                .primary_pressed()
                .then(|| pointer.interact_pos())
                .flatten(),
            pointer
                .primary_released()
                .then(|| pointer.latest_pos())
                .flatten(),
            pointer.primary_down(),
        )
    });
    // The chart's own response, registered after this one, tops it in egui's
    // hit test, so the surface never reads as hovered: the cursor tests the
    // pointer against it directly, which another layer (the bar) still hides.
    let over_surface = response.is_some() && ui.rect_contains_pointer(egui_rect(surface));
    let over = |position| over_chrome(ui, pos(position));
    let on_pane_chrome = |position| pane_chrome_hit(input.areas, pos(position));
    let outcome = gestures.update_placement(
        drawings,
        projection,
        gesture::PlacementFrame {
            bands: input.bands,
            surface,
            history_right: input.history_right,
            hover: response
                .as_ref()
                .and_then(egui::Response::hover_pos)
                .map(px),
            surface_active: over_surface
                || (response.as_ref()).is_some_and(egui::Response::dragged),
            latest: latest.map(px),
            pressed: pressed.map(px),
            released: released.map(px),
            down,
            over_chrome: &over,
            on_pane_chrome: &on_pane_chrome,
        },
        options,
        defaults,
    );
    if let Some(cursor) = outcome.cursor {
        ui.ctx().set_cursor_icon(cursor_icon(cursor));
    }
    if let Some(GestureCursor::Pencil(ink)) = outcome.cursor
        && let (Some(tool), Some(at)) = (tool, latest)
    {
        // The dot is the hot spot the stroke starts at, whatever the glyph's
        // bearing; an edge in the ink readable on this colour keeps any stroke
        // colour visible on the canvas.
        let ink = to_color32(ink);
        let edge = crate::theme::get(ui.ctx()).ink_on(ink);
        let (font, glyph) = (egui::FontId::proportional(PENCIL_CURSOR_PX), tool.icon());
        let layer = egui::LayerId::new(egui::Order::Tooltip, input.id);
        let (painter, tip) = (ui.ctx().layer_painter(layer), egui::Align2::LEFT_BOTTOM);
        for offset in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
            let origin = at + PENCIL_LIFT + egui::Vec2::from(offset);
            painter.text(origin, tip, glyph, font.clone(), edge);
        }
        painter.text(at + PENCIL_LIFT, tip, glyph, font, ink);
        painter.circle(at, 2.5, ink, egui::Stroke::new(1.0_f32, edge));
    }
    if let (Some(response), Some(refusal)) = (response, outcome.refusal) {
        response.on_hover_text(refusal);
    }
    outcome
}
