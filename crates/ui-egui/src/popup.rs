//! Where a settings window first opens, by
//! [`quantick_ui_model::window_geometry::Centring`], and egui 0.29's popup
//! and window sizes on 0.38.

use eframe::egui;
#[cfg(test)]
use quantick_ui_model::window_geometry::SETTLE_FRAMES;
use quantick_ui_model::window_geometry::{self as geometry, Centring};

/// Give `window` the settings placement under `id`: centred on first open,
/// draggable, and reopened wherever it was left.
pub(crate) fn centred<'open>(
    window: egui::Window<'open>,
    id: egui::Id,
    ctx: &egui::Context,
) -> egui::Window<'open> {
    let window = window.id(id).pivot(egui::Align2::LEFT_TOP);
    let Some(drawn) = ctx.memory(|memory| memory.area_rect(id)) else {
        return window;
    };
    let key = id.with("centring");
    let first = Centring::new(drawn.min.into());
    let mut centring = ctx.data(|data| data.get_temp(key)).unwrap_or(first);
    let room = panel_room(ctx).center().into();
    let at = centring.frame(drawn.min.into(), drawn.size().into(), room);
    ctx.data_mut(|data| data.insert_temp(key, centring));
    let Some(at) = at else { return window };
    window.current_pos(at)
}

#[cfg(test)]
mod tests;

/// egui 0.29's `popup_below_widget` on 0.38's [`egui::Popup`]: shown while
/// `id` is the open popup, under `widget` and at least as wide as it, in a
/// left-aligned justified column.
pub(crate) fn below_widget<R>(
    ui: &egui::Ui,
    id: egui::Id,
    widget: &egui::Response,
    close: egui::PopupCloseBehavior,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
    let width = geometry::popup_under(widget.rect.width(), margin);
    let popup = egui::Popup::new(id, ui.ctx().clone(), widget.rect, ui.layer_id());
    popup
        .open_memory(None)
        .close_behavior(close)
        .layout(egui::Layout::top_down_justified(egui::Align::LEFT))
        .width(width)
        .show(|ui| {
            ui.set_min_width(width);
            add(ui)
        })
        .map(|shown| shown.inner)
}

/// Note the room the panels declared so far leave on this viewport's root
/// `ui`. egui 0.29 kept it on the context as `available_rect`; 0.38 keeps it
/// on the root `Ui` alone, which window code drawing from a context cannot reach.
pub(crate) fn note_panel_room(ui: &egui::Ui) {
    let room = ui.available_rect_before_wrap();
    if geometry::keeps_panel_room(room.size().into()) {
        let id = room_id(ui.ctx());
        ui.ctx().data_mut(|data| data.insert_temp(id, room));
    }
}

/// The room [`note_panel_room`] last noted on this viewport, or the whole
/// content rect before any was.
pub(crate) fn panel_room(ctx: &egui::Context) -> egui::Rect {
    let id = room_id(ctx);
    ctx.data(|data| data.get_temp(id))
        .unwrap_or_else(|| ctx.content_rect())
}

fn room_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("panel_room", ctx.viewport_id()))
}

/// The outer size of a window whose content 0.29 sized to `content`
/// (default 340 by 420), by [`geometry::titled_window`].
pub(crate) fn window_size(ctx: &egui::Context, content: egui::Vec2) -> egui::Vec2 {
    let style = ctx.global_style();
    let heading =
        ctx.fonts_mut(|fonts| fonts.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let title = geometry::title_bar(heading, style.spacing.window_margin.sum().y);
    let frame = egui::Frame::window(&style).total_margin().sum();
    geometry::titled_window(content.into(), frame.into(), title).into()
}

/// [`window_size`]'s width: the title bar adds none.
pub(crate) fn window_width(ctx: &egui::Context, content: f32) -> f32 {
    window_size(ctx, egui::vec2(content, 0.0)).x
}
