//! Where a settings window first opens.
//!
//! One rule, named once, for every settings-style window the app puts on
//! screen: indicator settings, chart settings, exit strategies, the market
//! picker, agent access and the performance report. They open **centred** in
//! the room the panels leave, and stay draggable.
//!
//! The previous rule sent them to the bottom-left corner so they would not
//! cover the chart. In use that read as a window appearing somewhere
//! unrelated to the click, far from where the eye was, and the trader asked
//! for the centre instead (2026-11-08). A settings window is a short,
//! deliberate visit, not a live overlay; the centre is where a dialog is
//! looked for. A trader who wants it elsewhere drags it once and it reopens
//! there.
//!
//! The window is centred from its drawn size while that settles, then held by its
//! top-left corner like any window. Pivoting on its centre instead would make
//! it grow up and down at once whenever its content changes height — a tab
//! switch would move the tab strip out from under the pointer. egui's first
//! frame of a window is an invisible sizing pass, so the centred spot is the
//! first one seen.
//!
//! Drawing settings are the exception and keep their own rule: they open
//! beside the drawing they configure (`quantick_chart_interaction::panel_placement`).
//!
//! Measured from [`panel_room`] rather than from the window, so the toolbar
//! and the status bar — both panels — are excluded by construction, and no
//! caller has to know how tall either is.

use eframe::egui;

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
    // (frames of settling left, where it was last put). A window's size can
    // take a few frames to settle, so it is re-centred while it does — and
    // left alone the moment a hand has moved it.
    let state = id.with("centring");
    let (left, placed) = ctx
        .data(|data| data.get_temp(state))
        .unwrap_or((SETTLE_FRAMES, drawn.min));
    if left == 0 || drawn.min.distance(placed) > 0.5 {
        ctx.data_mut(|data| data.insert_temp(state, (0_u8, placed)));
        return window;
    }
    let at = panel_room(ctx).center() - drawn.size() / 2.0;
    ctx.data_mut(|data| data.insert_temp(state, (left - 1, at)));
    window.current_pos(at)
}

/// How many frames a settings window is re-centred for while its size
/// settles after it first appears.
const SETTLE_FRAMES: u8 = 4;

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
    let width = quantick_ui_model::window_geometry::popup_under(widget.rect.width(), margin);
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
/// on the root `Ui` alone, which window code drawing from a context cannot
/// reach. A spent root (after the central panel) keeps the last room.
pub(crate) fn note_panel_room(ui: &egui::Ui) {
    let room = ui.available_rect_before_wrap();
    if quantick_ui_model::window_geometry::keeps_panel_room(room.size().into()) {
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
/// (default 340 by 420), by [`quantick_ui_model::window_geometry`].
pub(crate) fn window_size(ctx: &egui::Context, content: egui::Vec2) -> egui::Vec2 {
    use quantick_ui_model::window_geometry::{title_bar, titled_window};
    let style = ctx.global_style();
    let heading =
        ctx.fonts_mut(|fonts| fonts.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let title = title_bar(heading, style.spacing.window_margin.sum().y);
    let frame = egui::Frame::window(&style).total_margin().sum();
    titled_window(content.into(), frame.into(), title).into()
}

/// [`window_size`]'s width: the title bar adds none.
pub(crate) fn window_width(ctx: &egui::Context, content: f32) -> f32 {
    window_size(ctx, egui::vec2(content, 0.0)).x
}
