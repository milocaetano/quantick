//! egui 0.29's menus on 0.38's [`egui::Popup`], so a menu looks and behaves
//! as it did before the upgrade.
//!
//! 0.29 closed a menu only on a press outside it, on Escape or on an explicit
//! `ui.close()`; 0.38 also closes it on any click inside, which would drop a
//! menu of checkboxes or fields after the first tick; the pointer rule is
//! [`quantick_ui_model::menu_close`]'s. 0.29 also opened a button's menu
//! `menu_spacing` below it with the first item's text under the button's,
//! `menu_width` wide, and kept the open button's border.
//! Submenus inherit all of it from the root they open in.

use eframe::egui;
use egui::containers::menu::MenuState;
use quantick_ui_model::menu_close::{Gesture, MenuPress};

/// A top-level menu under `button`, toggled by its click.
fn below<'a>(button: &egui::Response) -> egui::Popup<'a> {
    let style = button.ctx.global_style();
    let shift = egui::Frame::menu(&style).total_margin().left;
    pinned(egui::Popup::menu(button), &style)
        .anchor(button.rect.translate(egui::vec2(-shift, 0.0)))
        .gap(style.spacing.menu_spacing)
}

/// [`egui::Ui::menu_button`] with the 0.29 menu: a button opening [`below`],
/// or a submenu when `ui` is already inside a menu.
pub(crate) fn button<'a, R>(
    ui: &mut egui::Ui,
    button: egui::Button<'a>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    if egui::containers::menu::is_in_menu(ui) {
        let (response, inner) =
            egui::containers::menu::SubMenuButton::from_button(button).ui(ui, add);
        return egui::InnerResponse::new(inner.map(|shown| shown.inner), response);
    }
    let response = ui.add(button);
    let inner = show(below(&response), false, add);
    egui::InnerResponse::new(inner.map(|shown| shown.inner), response)
}

/// The context menu `response` opens, or moves, on a secondary click, at the pointer.
pub(crate) fn context_menu(
    response: &egui::Response,
    add: impl FnOnce(&mut egui::Ui),
) -> Option<egui::InnerResponse<()>> {
    let style = response.ctx.global_style();
    let popup = pinned(egui::Popup::context_menu(response), &style);
    show(popup, response.secondary_clicked(), add)
}

/// Show `popup`, closed when its [`MenuPress`] says; `reopened` by egui this pass.
fn show<R>(
    popup: egui::Popup<'_>,
    reopened: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    let (ctx, id) = (popup.ctx().clone(), popup.get_id());
    let was_open = egui::Popup::is_id_open(&ctx, id);
    let shown = popup.show(add)?;
    let (at, down, gesture) = ctx.input(|input| {
        let pointer = &input.pointer;
        let gesture = Gesture::of(pointer.any_click(), pointer.is_decidedly_dragging());
        // A press released on its own pass has no origin left; it is where it released.
        let at = pointer
            .any_pressed()
            .then(|| pointer.press_origin().or(pointer.interact_pos()));
        (at.flatten(), pointer.any_down(), gesture)
    });
    let pressed = at.map(|at| outside(&ctx, id, at));
    let key = id.with("menu_press");
    let mut press: MenuPress = ctx.data(|data| data.get_temp(key)).unwrap_or_default();
    if press.pass(was_open, reopened, pressed, down, gesture) {
        egui::Popup::close_id(&ctx, id);
    }
    ctx.data_mut(|data| data.insert_temp(key, press));
    Some(shown)
}

/// Whether `at` lies outside the menu `id` and the submenus open down from it.
fn outside(ctx: &egui::Context, id: egui::Id, at: egui::Pos2) -> bool {
    let layer = ctx.layer_id_at(at).map(|layer| layer.id);
    let mut chain = std::iter::successors(Some(id), |&menu| {
        MenuState::from_id(ctx, menu, |state| state.open_item)
    });
    !chain.any(|menu| layer == Some(menu))
}

fn pinned<'a>(popup: egui::Popup<'a>, style: &egui::Style) -> egui::Popup<'a> {
    popup
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .style(menu_style)
        .width(style.spacing.menu_width)
}

/// 0.29's `set_menu_style`: 0.38's also drops the open button's border.
fn menu_style(style: &mut egui::Style) {
    style.spacing.button_padding = egui::vec2(2.0, 0.0);
    let widgets = &mut style.visuals.widgets;
    widgets.active.bg_stroke = egui::Stroke::NONE;
    widgets.hovered.bg_stroke = egui::Stroke::NONE;
    widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = egui::Stroke::NONE;
}

#[cfg(test)]
#[path = "menus_tests.rs"]
mod menus_tests;
