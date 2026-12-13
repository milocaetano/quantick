//! egui 0.29's menus on 0.38's [`egui::Popup`], so a menu looks and behaves
//! as it did before the upgrade.
//!
//! 0.29 closed a menu only on a press outside it, on Escape or on an explicit
//! `ui.close()`; 0.38 also closes it on any click inside, which would drop a
//! menu of checkboxes or fields after the first tick. 0.29 also opened a
//! button's menu `menu_spacing` below it with the first item's text under the
//! button's, `menu_width` wide, and kept the open button's border.
//! Submenus inherit all of it from the root they open in.

use eframe::egui;

/// A top-level menu under `button`, toggled by its click.
pub(crate) fn below<'a>(button: &egui::Response) -> egui::Popup<'a> {
    let style = button.ctx.global_style();
    let shift = egui::Frame::menu(&style).total_margin().left;
    pinned(egui::Popup::menu(button), &style)
        .anchor(button.rect.translate(egui::vec2(-shift, 0.0)))
        .gap(style.spacing.menu_spacing)
}

/// The context menu `response` opens on a secondary click, at the pointer.
pub(crate) fn context<'a>(response: &egui::Response) -> egui::Popup<'a> {
    pinned(
        egui::Popup::context_menu(response),
        &response.ctx.global_style(),
    )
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
    let inner = below(&response).show(add);
    egui::InnerResponse::new(inner.map(|shown| shown.inner), response)
}

/// Show `response`'s context menu; see [`context`].
pub(crate) fn context_menu(
    response: &egui::Response,
    add: impl FnOnce(&mut egui::Ui),
) -> Option<egui::InnerResponse<()>> {
    context(response).show(add)
}

fn pinned<'a>(popup: egui::Popup<'a>, style: &egui::Style) -> egui::Popup<'a> {
    popup
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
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
