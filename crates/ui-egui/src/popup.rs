//! Where a settings window first opens, by
//! [`quantick_ui_model::window_geometry::Centring`], egui 0.29's popup and
//! window sizes on 0.38, and how every popup closes: a press outside it
//! ([`dismissed`]) or Esc while it is in front ([`take_escape`]).

use eframe::egui;
use quantick_ui_model::dismiss::EscapeStack;
use quantick_ui_model::window_geometry::Centring;

/// Whether this pass's press landed where `inside` is false.
pub(crate) fn press_outside(ctx: &egui::Context, inside: impl FnOnce(egui::Pos2) -> bool) -> bool {
    let pointer = ctx.input(|input| input.pointer.clone());
    let at = pointer.interact_pos().filter(|_| pointer.any_pressed());
    at.is_some_and(|at| !inside(at))
}

/// Whether the popup drawn as `layer` closes: [`press_outside`] it and the
/// doors that toggle it, which `inside` names. A popup first drawn on this
/// pass stays: the press that opened it is not a press outside it.
pub(crate) fn dismissed(
    ctx: &egui::Context,
    layer: egui::LayerId,
    inside: impl FnOnce(egui::Pos2) -> bool,
) -> bool {
    ctx.memory(|memory| memory.areas().visible_last_frame(&layer)) && press_outside(ctx, inside)
}

/// Whether Esc closes the window drawn as `layer`, asked on each pass it is
/// shown; a yes consumes the key, so nothing else reacts. A standing confirm
/// row has Esc first.
pub(crate) fn take_escape(ctx: &egui::Context, layer: egui::LayerId) -> bool {
    let (covered, pass) = (egui::Popup::is_any_open(ctx), ctx.cumulative_pass_nr());
    let order: Vec<u64> = ctx.memory(|memory| memory.layer_ids().map(|l| l.id.value()).collect());
    let own = stack(ctx, |stack| {
        stack.claim(layer.id.value(), pass, covered, &order)
    });
    own && !crate::widgets::confirm_pending(ctx) && consume_escape(ctx)
}

/// Whether an open popup or window has Esc, so whatever reads it before they
/// are drawn leaves it alone.
pub(crate) fn escape_held(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let held = stack(ctx, |stack| stack.held(pass)) || egui::Popup::is_any_open(ctx);
    held && !crate::widgets::confirm_pending(ctx)
}

fn consume_escape(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

fn stack<T>(ctx: &egui::Context, told: impl FnOnce(&mut EscapeStack) -> T) -> T {
    let id = egui::Id::unique(("escape_stack", ctx.viewport_id()));
    ctx.data_mut(|data| told(data.get_temp_mut_or_default(id)))
}

/// Close egui's popup `id`, drawn as `layer`, on a press outside it, and keep
/// the Esc egui closed it on from reaching anyone else.
pub(crate) fn settle(
    ctx: &egui::Context,
    id: egui::Id,
    layer: egui::LayerId,
    inside: impl FnOnce(egui::Pos2) -> bool,
) {
    if dismissed(ctx, layer, inside) {
        egui::Popup::close_id(ctx, id);
    }
    consume_escape(ctx);
}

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
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let margin = egui::Frame::popup(ui.style()).total_margin().sum().x;
    let width = widget.rect.width() - margin;
    let popup = egui::Popup::new(id, ui.ctx().clone(), widget.rect, ui.layer_id());
    let shown = popup
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .layout(egui::Layout::top_down_justified(egui::Align::LEFT))
        .width(width)
        .show(|ui| {
            ui.set_min_width(width);
            add(ui)
        })?;
    let layer = shown.response.layer_id;
    settle(ui.ctx(), id, layer, |at| {
        widget.rect.contains(at) || ui.ctx().layer_id_at(at) == Some(layer)
    });
    Some(shown.inner)
}

/// Note the room the panels declared so far leave on this viewport's root `ui`; a spent
/// root (after the central panel) keeps the last. egui 0.29 kept it on the context as
/// `available_rect`; 0.38 keeps it on the root `Ui` alone, out of reach from a context.
pub(crate) fn note_panel_room(ui: &egui::Ui) {
    let room = ui.available_rect_before_wrap();
    if room.is_positive() {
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
/// (default 340 by 420): 0.38 sizes the outer rect, title bar and frame included.
pub(crate) fn window_size(ctx: &egui::Context, content: egui::Vec2) -> egui::Vec2 {
    let style = ctx.global_style();
    let heading =
        ctx.fonts_mut(|fonts| fonts.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let title = egui::vec2(0.0, heading + style.spacing.window_margin.sum().y);
    content + egui::Frame::window(&style).total_margin().sum() + title
}

/// [`window_size`]'s width: the title bar adds none.
pub(crate) fn window_width(ctx: &egui::Context, content: f32) -> f32 {
    window_size(ctx, egui::vec2(content, 0.0)).x
}
