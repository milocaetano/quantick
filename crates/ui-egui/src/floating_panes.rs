//! Paints a chart floating over the canvas or standing in its own OS window:
//! its shadow and outline, the edges that resize it, the slot a drop
//! would dock it into, and the window it pops out to.
//!
//! Where it goes is `quantick_workspace::canvas`'s: the held gesture, the
//! one drop rule and the dock preview are the model's, fed the pointer here.
//! What letting go asks for is recorded, and the window carries it out
//! through the `canvas.*` capabilities.

use eframe::egui::{self, Rect, Sense, pos2, vec2};
use quantick_appearance::chrome_scene::{FLOAT_OUTLINE_PX, float_frame};
use quantick_ui_model::canvas_guides;
use quantick_workspace::canvas::{
    CanvasPoint, CanvasRect, CanvasState, DropOutcome, DropTarget, FloatGesture, MIN_FLOAT_SIZE,
    PaneSlot, RESIZE_GRIP_PX, ResizeEdges, SeenWindow,
};

use crate::scene_painter::{self, FontMeasure, bounds};
use crate::theme;

/// What a chart's own window did this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WindowEvents {
    /// It settled at this rectangle, in desktop points, on this monitor.
    pub(crate) moved: Option<(CanvasRect, Option<String>)>,
    /// Its close button was pressed: it returns to the canvas.
    pub(crate) closed: bool,
}

/// One tab's floating charts: the one held, what letting go asked for, and
/// what their windows did, until the window carries them out.
#[derive(Default)]
pub(crate) struct FloatingPanes {
    pub(crate) held: Option<FloatGesture>,
    pub(crate) dropped: Option<(PaneSlot, DropOutcome)>,
    pub(crate) windows: Vec<(PaneSlot, WindowEvents)>,
    /// The lock script's question answered on one of them, and whether with a yes.
    pub(crate) answered: std::cell::Cell<Option<(String, bool)>>,
    /// Drop targets for the scene: identity, label, geometry, capability, selection.
    pub(crate) drawn: Vec<(String, String, CanvasRect, DropTarget, bool)>,
    /// The window's desktop origin, in points, and its scale, as last read.
    pub(crate) origin: (f32, f32),
    pub(crate) scale: f32,
    /// Each chart window's place when it opened, which its builder keeps so
    /// egui never moves it back, and where it was last seen.
    pub(crate) placed: std::collections::BTreeMap<PaneSlot, (CanvasRect, SeenWindow)>,
    /// A pointer a capture holds the gesture at, in place of the hand's.
    #[cfg(any(feature = "harness", test))]
    pub(crate) pinned: Option<egui::Pos2>,
}

impl FloatingPanes {
    fn pointer(&self, ctx: &egui::Context) -> Option<egui::Pos2> {
        #[cfg(any(feature = "harness", test))]
        if self.pinned.is_some() {
            return self.pinned;
        }
        ctx.input(|input| input.pointer.latest_pos())
    }
}

/// The monitor holding `rect` (desktop points at `scale`), by device name.
pub(crate) fn monitor_of(rect: CanvasRect, scale: f32) -> Option<String> {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (x, y) = (rect.x + rect.w / 2.0, rect.y + 10.0);
    quantick_platform::monitor_at(x * scale, y * scale)
}

pub(crate) fn model_rect(rect: Rect) -> CanvasRect {
    CanvasRect::new(rect.left(), rect.top(), rect.width(), rect.height())
}

pub(crate) fn screen_rect(rect: CanvasRect) -> Rect {
    Rect::from_min_size(pos2(rect.x, rect.y), vec2(rect.w, rect.h))
}

fn model_point(point: egui::Pos2) -> CanvasPoint {
    CanvasPoint::new(point.x, point.y)
}

/// Where `slot` draws this frame: where the hand holds it, else `saved`.
pub(crate) fn placed(
    floats: &FloatingPanes,
    slot: PaneSlot,
    saved: CanvasRect,
    ctx: &egui::Context,
) -> Rect {
    let held = floats.held.filter(|held| held.slot() == slot);
    let at = held
        .zip(floats.pointer(ctx))
        .map(|(held, pointer)| held.rect(model_point(pointer)));
    screen_rect(at.unwrap_or(saved))
}

/// A Ui on the layer `slot` floats on, registered for this frame at `rect`
/// so it stands above the canvas and takes the pointer there.
pub(crate) fn layer(ctx: &egui::Context, (tab, slot): (u64, PaneSlot), rect: Rect) -> egui::Ui {
    let id = egui::Id::unique(("floating_pane", tab, slot));
    let shown = egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(ctx, |ui| {
            _ = ui.allocate_exact_size(rect.size(), Sense::hover())
        });
    let builder = egui::UiBuilder::new()
        .layer_id(shown.response.layer_id)
        .max_rect(rect);
    let mut ui = egui::Ui::new(ctx.clone(), id.with("body"), builder);
    ui.set_clip_rect(rect.expand(RESIZE_GRIP_PX + 8.0));
    ui
}

/// A floating chart's frame and resize edges; returns its content rectangle.
pub(crate) fn frame(
    ui: &mut egui::Ui,
    rect: Rect,
    slot: PaneSlot,
    floats: &mut FloatingPanes,
) -> Rect {
    let palette = theme::get(ui.ctx());
    let content = rect.shrink(FLOAT_OUTLINE_PX);
    let pointer = floats.pointer(ui.ctx()).map(model_point);
    let from = model_rect(rect);
    let ring = rect.expand(RESIZE_GRIP_PX);
    let edge = ui.interact(ring, ui.scope_id().with("edges"), Sense::drag());
    let edges = pointer.and_then(|pointer| ResizeEdges::at(from, pointer).zip(Some(pointer)));
    if let (true, Some((edges, start))) = (edge.drag_started(), edges) {
        floats.held = Some(FloatGesture::Resize {
            slot,
            edges,
            from,
            start,
        });
    }
    if let Some((edges, _)) = edges.filter(|_| floats.held.is_none()) {
        edge.on_hover_cursor(resize_cursor(edges));
    }
    let frame = float_frame(bounds(rect), ui.visuals().dark_mode);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &frame, &palette);
    content
}

fn resize_cursor(edges: ResizeEdges) -> egui::CursorIcon {
    match (edges.left || edges.right, edges.top || edges.bottom) {
        (true, true) if edges.left == edges.top => egui::CursorIcon::ResizeNwSe,
        (true, true) => egui::CursorIcon::ResizeNeSw,
        (true, false) => egui::CursorIcon::ResizeHorizontal,
        _ => egui::CursorIcon::ResizeVertical,
    }
}

/// Publish the visible drop guides and paint their destination while a chart moves.
pub(crate) fn preview(
    ctx: &egui::Context,
    floats: &mut FloatingPanes,
    state: &CanvasState,
    canvas: Rect,
) {
    let held = floats
        .held
        .filter(|held| matches!(held, FloatGesture::Move { .. }))
        .map(|held| held.slot());
    let pointer = floats.pointer(ctx).map(model_point);
    let targets = quantick_workspace::canvas::drop_targets(
        state,
        model_rect(canvas),
        held,
        pointer.filter(|_| held.is_some()),
    );
    floats.drawn.extend(targets);
    let (Some(held), Some(pointer)) = (floats.held, floats.pointer(ctx)) else {
        return;
    };
    let (area, at) = (model_rect(canvas), model_point(pointer));
    let window = model_rect(ctx.content_rect());
    let released = ctx.input(|input| !input.pointer.primary_down());
    #[cfg(any(feature = "harness", test))]
    let released = released && floats.pinned.is_none();
    if released {
        floats.dropped = Some((held.slot(), held.release(state, area, window, at)));
        floats.held = None;
        return;
    }
    if !matches!(held, FloatGesture::Move { .. }) {
        return;
    }
    let palette = theme::get(ctx);
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("canvas_drop"));
    let slot = held.drop_preview(state, area, window, at);
    let guides = canvas_guides::guides(state, area, held.slot(), at);
    let dark = ctx.global_style().visuals.dark_mode;
    let typography = &palette.resolved.typography;
    let measure = FontMeasure(ctx, &palette);
    let prims = canvas_guides::drop_scene(&guides, area, slot, dark, typography, &measure);
    scene_painter::paint(
        &ctx.layer_painter(layer),
        egui::Pos2::ZERO,
        &prims,
        &palette,
    );
}

/// A chart in its own OS window at `rect` (desktop points), drawn by
/// `draw`, `kill`'s words in its title; answers where the window went and
/// whether it was closed.
pub(crate) fn os_window(
    ctx: &egui::Context,
    (tab, slot): (u64, PaneSlot),
    (saved, (opened, seen)): (CanvasRect, &mut (CanvasRect, SeenWindow)),
    kill: Option<&str>,
    mut draw: impl FnMut(&mut egui::Ui),
) -> WindowEvents {
    let id = egui::ViewportId::from_hash_of(("canvas_pane", tab, slot));
    let rect = *opened;
    let builder = egui::ViewportBuilder::default()
        .with_title(kill.map_or("Quantick chart".into(), |kill| format!("{kill} - Quantick")))
        .with_position(pos2(rect.x, rect.y))
        .with_inner_size([rect.w, rect.h])
        .with_min_inner_size([MIN_FLOAT_SIZE.0, MIN_FLOAT_SIZE.1]);
    ctx.show_viewport_immediate(id, builder, |child, class| {
        if class == egui::ViewportClass::EmbeddedWindow {
            egui::Window::new("Quantick chart")
                .id(egui::Id::unique(("embedded_pane", tab, slot)))
                .default_rect(screen_rect(rect))
                .show(child, |ui| draw(ui));
            return WindowEvents::default();
        }
        crate::question_keys::follow(child);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::get(child).chrome()))
            .show(child, |ui| draw(ui));
        let (outer, inner, closed) = child.input(|input| {
            let viewport = input.viewport();
            (
                viewport.outer_rect,
                viewport.inner_rect,
                viewport.close_requested(),
            )
        });
        let at = outer
            .zip(inner)
            .map(|(outer, inner)| (outer.min, inner.size()));
        let at = at.map(|(min, size)| CanvasRect::new(min.x, min.y, size.x, size.y));
        let settled = at.and_then(|at| quantick_workspace::canvas::settled(at, seen, saved));
        let scale = child.pixels_per_point();
        let moved = settled.map(|at| (at, monitor_of(at, scale)));
        WindowEvents { moved, closed }
    })
}
