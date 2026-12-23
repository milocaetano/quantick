//! The window's half of the drawing gestures: egui's pointer read into the
//! plain frames `quantick_drawings::gesture` takes, and its answers carried
//! out. Nothing here decides what a gesture does.

use eframe::egui;
use quantick_chart_interaction::paper_press::{Hand, HandEvent};
use quantick_drawings::gesture::{
    self, Band, GestureCursor, PaneGestures, PlacementDefaults, PlacementOptions, PlacementOutcome,
};
use quantick_paper::desk::geometry::CLICK_TRAVEL_PX;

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

/// Whether floating chrome, the inspector or a flyout, sits over `position`.
pub(super) fn over_chrome(ui: &egui::Ui, position: egui::Pos2) -> bool {
    ui.ctx()
        .layer_id_at(position)
        .is_some_and(|layer| layer != ui.layer_id())
}

/// The hand this pass leaves, `from` where a press still held went down.
pub(crate) fn hand(ui: &egui::Ui, from: Option<[f32; 2]>) -> Hand<egui::Modifiers> {
    let read = |event: &egui::Event| match *event {
        egui::Event::PointerMoved(at) => Some(HandEvent::Moved(at.into())),
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        } => (button == egui::PointerButton::Primary)
            .then(|| HandEvent::Button(pos.into(), pressed, modifiers)),
        egui::Event::ModifiersChanged(keys) => Some(HandEvent::Keys(keys)),
        egui::Event::WindowFocused(false) => Some(HandEvent::Blurred),
        _ => None,
    };
    ui.input(|input| {
        let at = input.pointer.latest_pos().map(Into::into);
        let end = (at, input.modifiers, input.pointer.primary_down());
        let events = input.events.iter().filter_map(read);
        Hand::read(events, end, from, CLICK_TRAVEL_PX)
    })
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
            (pointer.interact_pos()).filter(|_| pointer.primary_pressed()),
            (pointer.latest_pos()).filter(|_| pointer.primary_released()),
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
        // The dot is the stroke's hot spot; its edge keeps any colour visible.
        let palette = crate::theme::get(ui.ctx());
        let ink_rgba = crate::scene_painter::premultiplied(to_color32(ink));
        let edge_rgba = palette.resolved.ink_on(ink_rgba);
        let prims = quantick_appearance::chrome_scene::pencil_cursor(
            at.into(),
            tool.icon(),
            ink_rgba,
            edge_rgba,
            &palette.resolved.typography,
        );
        let layer = egui::LayerId::new(egui::Order::Tooltip, input.id);
        crate::scene_painter::paint(
            &ui.ctx().layer_painter(layer),
            egui::Pos2::ZERO,
            &prims,
            &palette,
        );
    }
    if let (Some(response), Some(refusal)) = (response, outcome.refusal) {
        response.on_hover_text(refusal);
    }
    outcome
}
