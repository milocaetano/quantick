//! Paints the Ctrl favorites popup beside the pointer and reads its input;
//! when it opens and closes is `quantick_ui_model::tool_rail::FavoritesPopup`'s.

use eframe::egui;

use super::{Intent, RailPaint};
use quantick_ui_model::tool_rail::{FavoritesPopup, PopupInput};

/// Pointer-to-popup gap, so the hand holding Ctrl still sees its target.
const POPUP_POINTER_GAP_PX: f32 = 12.0;

impl RailPaint<'_, '_> {
    pub(super) fn draw_favorites_popup(&mut self, ctx: &egui::Context) {
        // Every native window paints the rail; only the one with the
        // keyboard reads Ctrl, so an unfocused window cannot reset the hold.
        if !ctx.input(|input| input.focused) {
            return;
        }
        let typing = ctx.memory(|memory| memory.focused().is_some());
        let hover = ctx.input(|input| input.pointer.hover_pos());
        let popup = self.view.popup_rect;
        // The chart and panels own no area; windows, menus and popups do.
        let over_chart = hover.is_some_and(|position| {
            ctx.layer_id_at(position)
                .is_none_or(|layer| layer.order == egui::Order::Background)
        });
        let input = ctx.input(|input| PopupInput {
            ctrl_alone: input.modifiers.command_only() && !typing,
            chord: input.events.iter().any(|event| match event {
                egui::Event::Key { key, pressed: true, .. } => !is_modifier(*key),
                egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => true,
                _ => false,
            }) || crate::widgets::raw_scroll_delta(input) != egui::Vec2::ZERO
                || input.zoom_delta() != 1.0,
            pressed_outside: input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_none_or(|position| popup.is_none_or(|rect| !rect.contains(position))),
            // egui forgets the press origin on the release frame, so that
            // frame reads where the button came up.
            held_inside: popup.is_some_and(|rect| {
                let pointer = &input.pointer;
                let down = pointer.press_origin().filter(|_| pointer.primary_down());
                let up = pointer
                    .interact_pos()
                    .filter(|_| pointer.primary_released());
                down.or(up).is_some_and(|position| rect.contains(position))
            }),
            over_chart,
            now: input.time,
        });
        self.update(Intent::ObservePopup(input));
        if let Some(seconds) = self.favorites_popup.wakeup(input.now) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(seconds));
        }
        let anchor = self.view.popup_anchor.or(hover);
        let (FavoritesPopup::Open, Some(anchor)) = (self.favorites_popup, anchor) else {
            self.view.popup_anchor = None;
            self.view.popup_rect = None;
            return;
        };
        self.view.popup_anchor = Some(anchor);
        let palette = crate::theme::get(ctx);
        let area = egui::Area::new(egui::Id::unique((ctx.viewport_id(), "favorites_popup")))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor + egui::Vec2::splat(POPUP_POINTER_GAP_PX))
            .constrain(true)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(palette.control())
                    .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| self.draw_pinned(ui, 0..self.favorites.len()))
                    });
            });
        self.view.popup_rect = Some(area.response.rect);
    }
}

/// A modifier key's own press. egui-winit sends one when Ctrl goes down, and
/// the OS repeats it for as long as Ctrl is held: that is the hold itself,
/// never a chord.
fn is_modifier(key: egui::Key) -> bool {
    use egui::Key;
    matches!(
        key,
        Key::ControlLeft
            | Key::ControlRight
            | Key::ShiftLeft
            | Key::ShiftRight
            | Key::AltLeft
            | Key::AltRight
            | Key::SuperLeft
            | Key::SuperRight
    )
}
