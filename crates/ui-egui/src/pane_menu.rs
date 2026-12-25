//! Paints a chart's ⋯ at its header's right end, the menu it hangs, its
//! corner button and the strip it folds to. What the rows say and do is
//! `quantick_workspace::canvas::menu`'s and `quantick_control_wire::canvas`'s;
//! a press is only recorded here, for the window to carry out.

use eframe::egui::{self, Align2, Color32, Rect, Sense, vec2};
use egui_phosphor::regular as icons;
use quantick_chart::geometry::PixelRect;
use quantick_ui_model::canvas_capabilities::item_capability;
use quantick_workspace::canvas::{CanvasState, Edge, PANE_MENU_BUTTON_PX, PaneMenuItem as Item};
use quantick_workspace::canvas::{PaneSlot, pane_menu};

use crate::scene_painter::{self, FontMeasure, boxed, premultiplied};
use crate::theme;
#[cfg(test)]
mod drag_tests;
use crate::toolbar::DrawnControl;
use quantick_ui_model::{
    UpdateSession, pane_menu_scene,
    remove_chart::{Intent, Model},
};

/// The menu's width, a row's height and a separator's.
const MENU_PX: f32 = 190.0;
const ROW_PX: f32 = 26.0;
const RULE_PX: f32 = 9.0;
/// How far in from its door's right end a ⋯ sits.
const DOOR_INSET_PX: f32 = 4.0;

/// One tab's chart menus: a ⋯ dragged this frame to lift its chart, and
/// every ⋯, row, restore and dialog button as drawn, for the scene.
#[derive(Default)]
pub(crate) struct PaneMenus {
    pub(crate) lift: Option<PaneSlot>,
    pub(crate) drawn: Vec<DrawnControl>,
    /// The folded charts a handle or its list opens this frame, in order.
    pub(crate) opens: Vec<PaneSlot>,
}

impl PaneMenus {
    /// Register before header controls so their clicks and drags keep priority.
    pub(crate) fn header(
        &mut self,
        ui: &egui::Ui,
        strip: Rect,
        slot: PaneSlot,
        state: &CanvasState,
    ) {
        use quantick_control_wire::canvas::{FLOAT_CAPABILITY_ID, POP_OUT_CAPABILITY_ID};
        use quantick_workspace::canvas::{PaneMode, RESIZE_GRIP_PX};
        let windowed = state.mode(slot) == Some(PaneMode::OsWindow);
        let hit = if state.mode(slot) == Some(PaneMode::Floating) {
            strip
                .shrink2(vec2(RESIZE_GRIP_PX, 0.0))
                .with_min_y(strip.top() + RESIZE_GRIP_PX)
        } else {
            strip
        };
        let id = ui.scope_id().with(("pane_title_drag", slot));
        let response = ui.interact(hit, id, Sense::click_and_drag());
        if ui.input(|i| i.pointer.primary_pressed() || !i.pointer.primary_down()) {
            let hits = ui
                .ctx()
                .interaction_snapshot(|s| s.contains_pointer.clone());
            let blocked = hits.into_iter().filter(|hit| *hit != id).any(|hit| {
                ui.ctx().read_response(hit).is_some_and(|r| {
                    r.layer_id == ui.layer_id()
                        && r.sense.senses_click()
                        && r.rect.height() <= strip.height()
                        && r.rect.intersects(strip)
                })
            });
            ui.ctx().data_mut(|data| data.insert_temp(id, blocked));
        }
        let blocked = ui
            .ctx()
            .data(|data| data.get_temp::<bool>(id))
            .unwrap_or(true);
        if !blocked {
            let moved = ui.input(|i| {
                i.pointer
                    .press_origin()
                    .zip(i.pointer.latest_pos())
                    .is_some_and(|(start, now)| {
                        start.distance(now) >= quantick_workspace::canvas::LIFT_PX
                    })
            });
            if response.dragged_by(egui::PointerButton::Primary) && moved {
                if windowed {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                } else {
                    self.lift = Some(slot);
                }
            }
            response.on_hover_cursor(egui::CursorIcon::Grab);
        }
        self.publish(
            format!("pane_title.{slot}"),
            "Drag title bar to move chart",
            hit,
            Some(if windowed {
                POP_OUT_CAPABILITY_ID
            } else {
                FLOAT_CAPABILITY_ID
            }),
        );
    }

    pub(crate) fn publish(
        &mut self,
        id: String,
        label: &str,
        rect: Rect,
        cap: Option<&'static str>,
    ) -> &mut DrawnControl {
        let control = DrawnControl {
            id,
            label: label.to_owned(),
            rect,
            selected: false,
            capability: cap,
            description: None,
        };
        let at = self.drawn.len();
        self.drawn.push(control);
        &mut self.drawn[at]
    }

    /// A rail as drawn, named `id` and saying `words`: its restore, as a strip's is.
    pub(crate) fn publish_rail(&mut self, id: String, rect: Rect, words: String) {
        let restore = Some(item_capability(Item::Restore));
        self.publish(id, "Restore", rect, restore).description = Some(words);
    }
}

/// The ⋯ at `strip`'s right end, in `ink`, and its menu while open. It is
/// the chart's grip too: dragging it lifts the chart to float and move.
pub(crate) fn button(
    ui: &egui::Ui,
    strip: Rect,
    (slot, state): (PaneSlot, &CanvasState),
    menus: &mut PaneMenus,
    ink: Color32,
    session: &mut UpdateSession<'_, Model>,
) {
    let palette = theme::get(ui.ctx());
    let side = PANE_MENU_BUTTON_PX.min(strip.height());
    let centre = egui::pos2(strip.right() - side / 2.0 - DOOR_INSET_PX, strip.center().y);
    let rect = Rect::from_center_size(centre, vec2(side, side));
    let id = ui.scope_id().with(("pane_menu", slot));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    if response.clicked() {
        session.update(Intent::ToggleMenu(slot));
    }
    menus.lift = menus.lift.or(response.dragged().then_some(slot));
    let open = session.state().menu_open() == Some(slot);
    // A chart with its strip stands open: the list it headed is over.
    if session.state().folds_open() == Some(slot) {
        session.update(Intent::DismissMenu);
    }
    let prims = pane_menu_scene::menu_button(
        boxed(rect),
        response.hovered() || open,
        icons::DOTS_THREE,
        premultiplied(ink).into(),
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    let response = response.on_hover_text("Chart options · drag to move");
    menus.publish(format!("pane_menu.{slot}"), "Chart options", rect, None);
    if open {
        hang(ui.ctx(), rect, (slot, state), menus, &response, session);
    }
}

/// Paints the corner button [`pane_menu_scene::corner_button`] offers in `area`, for the chart
/// `pane` with its `time` row there, unless a price tag drawn in this layer hangs into it. It has
/// a layer of its own, as the layout label has: no press on it reaches the chart.
pub(crate) fn corner_button(
    ui: &egui::Ui,
    (area, pane, time): (Rect, u64, PixelRect),
    (slot, state): (PaneSlot, &CanvasState),
    menus: &mut PaneMenus,
    ink: Color32,
    session: &mut UpdateSession<'_, Model>,
) {
    let (ctx, palette) = (ui.ctx(), theme::get(ui.ctx()));
    let id = egui::Id::unique(("pane_corner", pane));
    let at = ctx.pointer_hover_pos().filter(|at| area.contains(*at));
    let over = at.and_then(|at| ctx.layer_id_at(at));
    let over = over.is_some_and(|layer| layer == ui.layer_id() || layer.id == id);
    let offer = pane_menu_scene::corner_button(boxed(area), time, over, slot, state);
    let Some(button) = offer else { return };
    let tag = |drawn: &egui::epaint::ClippedShape| {
        matches!(drawn.shape, egui::Shape::Rect(_) | egui::Shape::Text(_))
            && button.gives_way(boxed(
                (drawn.shape.visual_bounding_rect()).intersect(drawn.clip_rect),
            ))
    };
    let chart = |layers: &egui::layers::GraphicLayers| {
        (layers.get(ui.layer_id())).is_some_and(|list| list.all_entries().any(tag))
    };
    if ctx.graphics(chart) {
        return;
    }
    let ([left, top, right, bottom], item) = (button.cell, button.item);
    let cell = Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
    let layer = (egui::Area::new(id).order(egui::Order::Background)).fixed_pos(cell.min);
    layer.constrain(false).fade_in(false).show(ctx, |ui| {
        // Senses drags too, so one begun here never falls to the axis beside it.
        let response = ui.allocate_rect(cell, Sense::click_and_drag());
        if response.clicked() {
            session.update(Intent::Pick(slot, item));
        }
        let prims = button.prims(response.hovered(), glyph(item), premultiplied(ink).into());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        response.on_hover_text(item.label());
    });
    menus.publish(button.id, item.label(), cell, Some(item_capability(item)));
}

/// The menu under the ⋯ at `door`, its right edge on the door's.
fn hang(
    ctx: &egui::Context,
    door: Rect,
    (slot, state): (PaneSlot, &CanvasState),
    menus: &mut PaneMenus,
    response: &egui::Response,
    session: &mut UpdateSession<'_, Model>,
) {
    let palette = theme::get(ctx);
    let at = (door.right_bottom() + vec2(0.0, 4.0), Align2::RIGHT_TOP);
    popup(ctx, slot, at, 6, response, session, |ui, session| {
        for item in pane_menu(state, slot) {
            if item == Item::Remove {
                let size = vec2(MENU_PX, RULE_PX);
                let (at, _) = ui.allocate_exact_size(size, Sense::hover());
                let prim = pane_menu_scene::separator(boxed(at));
                scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
            }
            row(ui, item, (slot, menus), session);
        }
    });
}

/// The list a handle of more than one folded chart hangs beside it, while it
/// is open: a row per chart by its strip's name, then all of them, `order` the
/// one that gives each its size back.
pub(crate) fn folds(
    (click, drag): (&egui::Response, &egui::Response),
    (handle, canvas): (Rect, Rect),
    rows: &[(PaneSlot, String)],
    order: &[PaneSlot],
    menus: &mut PaneMenus,
    session: &mut UpdateSession<'_, Model>,
) {
    let Some((key, _)) = rows.first() else {
        return;
    };
    // A folded chart has no ⋯: a call that opens its menu opens the list.
    if click.clicked()
        || rows
            .iter()
            .any(|(slot, _)| session.state().menu_open() == Some(*slot))
    {
        session.update(Intent::ToggleFolds(*key));
    } else if drag.dragged()
        && drag
            .ctx
            .input(|input| input.pointer.is_decidedly_dragging())
        && session.state().folds_open().is_some()
    {
        session.update(Intent::DismissMenu);
    }
    if session.state().folds_open() != Some(*key) {
        return;
    }
    let ctx = &click.ctx;
    let palette = theme::get(ctx);
    let measure = FontMeasure(ctx, &palette);
    let names = rows.iter().map(|(_, name)| name.as_str());
    let width = pane_menu_scene::fold_list_width(names, &measure);
    let (at, pivot) = pane_menu_scene::fold_list_at(boxed(handle), boxed(canvas), width);
    let pivot = scene_painter::anchor(pivot);
    popup(
        ctx,
        *key,
        (at.into(), pivot),
        4,
        click,
        session,
        |ui, session| {
            for (slots, name, id) in pane_menu_scene::fold_rows(rows, order) {
                let size = vec2(width, pane_menu_scene::FOLD_ROW_PX);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let all = slots.len() > 1;
                let prims = pane_menu_scene::fold_row(boxed(rect), response.hovered(), name, all);
                scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                let restores = (!all).then(|| item_capability(Item::Restore));
                menus.publish(id, name, rect, restores);
                if response.clicked() {
                    menus.opens.extend_from_slice(slots);
                    session.update(Intent::DismissMenu);
                }
            }
        },
    );
}

/// A popup of rows under `slot`'s door, its `pivot` at `at`. A press outside
/// it and its door, Esc or a row closes it.
fn popup(
    ctx: &egui::Context,
    slot: PaneSlot,
    (at, pivot): (egui::Pos2, Align2),
    pad: i8,
    response: &egui::Response,
    session: &mut UpdateSession<'_, Model>,
    rows: impl FnOnce(&mut egui::Ui, &mut UpdateSession<'_, Model>),
) {
    let shown = egui::Area::new(egui::Id::unique(("pane_menu_rows", slot)))
        .order(egui::Order::Foreground)
        .fixed_pos(at)
        .pivot(pivot)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .inner_margin(egui::Margin::symmetric(4, pad))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    rows(ui, session);
                });
        });
    let (rect, layer) = (shown.response.rect, shown.response.layer_id);
    let inside = |at| rect.contains(at) || response.rect.contains(at);
    if crate::popup::dismissed(ctx, layer, inside) || crate::popup::take_escape(ctx, layer.id) {
        session.update(Intent::DismissMenu);
    }
}

/// The icon a menu item wears, on its row and on the corner button.
fn glyph(item: Item) -> &'static str {
    match item {
        Item::Minimize => icons::MINUS,
        Item::Maximize => icons::CORNERS_OUT,
        Item::Restore => icons::CORNERS_IN,
        Item::Float => icons::PICTURE_IN_PICTURE,
        Item::Dock(Edge::Left) => icons::ARROW_LINE_LEFT,
        Item::Dock(Edge::Right) => icons::ARROW_LINE_RIGHT,
        Item::Dock(Edge::Top) => icons::ARROW_LINE_UP,
        Item::Dock(Edge::Bottom) => icons::ARROW_LINE_DOWN,
        Item::OpenInNewWindow => icons::ARROW_SQUARE_OUT,
        Item::ReturnToCanvas => icons::ARROW_SQUARE_IN,
        Item::Remove => icons::X,
    }
}

/// One row: a hover patch, its icon and words, red for removal.
fn row(
    ui: &mut egui::Ui,
    item: Item,
    (slot, menus): (PaneSlot, &mut PaneMenus),
    session: &mut UpdateSession<'_, Model>,
) {
    let palette = theme::get(ui.ctx());
    let size = vec2(MENU_PX, ROW_PX);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let icon = glyph(item);
    let prims = pane_menu_scene::menu_row(
        boxed(rect),
        response.hovered(),
        icon,
        item.label(),
        item == Item::Remove,
        ui.visuals().dark_mode,
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    let id = format!("pane_menu.{slot}.{}", item.id());
    menus.publish(id, item.label(), rect, Some(item_capability(item)));
    if response.clicked() {
        session.update(Intent::Pick(slot, item));
    }
}

/// The red a destructive word and a doomed chart's outline wear.
pub(crate) fn danger_ink(ui: &egui::Ui) -> Color32 {
    let palette = theme::get(ui.ctx());
    *palette.get(pane_menu_scene::danger_token(ui.visuals().dark_mode))
}

/// A minimized chart's strip: the whole of it restores, its » on top, and
/// its `name` written along it, upwards in a tall strip, across in a flat
/// one. Answers the door its [`button`] takes, in the far square.
pub(crate) fn strip(
    ui: &egui::Ui,
    rect: Rect,
    name: &str,
    slot: PaneSlot,
    menus: &mut PaneMenus,
    session: &mut UpdateSession<'_, Model>,
) -> Rect {
    let palette = theme::get(ui.ctx());
    let painter = ui.painter_at(rect);
    let side = rect.width().min(rect.height());
    let id = ui.scope_id().with(("pane_strip", slot));
    let response = ui.interact(rect, id, Sense::click());
    let font_scale =
        palette.body_font(pane_menu_scene::STRIP_NAME_PX).size / pane_menu_scene::STRIP_NAME_PX;
    let measure = FontMeasure(ui.ctx(), &palette);
    let prims = pane_menu_scene::minimized_strip(
        boxed(rect),
        response.hovered(),
        icons::CARET_DOUBLE_RIGHT,
        name,
        font_scale,
        &measure,
    );
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
    if response.on_hover_text("Restore").clicked() {
        session.update(Intent::Pick(slot, Item::Restore));
    }
    let restores = Some(item_capability(Item::Restore));
    menus.publish(format!("pane_menu.{slot}.strip"), "Restore", rect, restores);
    // The ⋯ fills the far square: its door reaches past it by the inset.
    let far = rect.max + vec2(DOOR_INSET_PX, 0.0);
    Rect::from_min_max(rect.max - vec2(side, side), far)
}
