//! egui 0.29's menus on 0.38's [`egui::Popup`], so a menu looks and behaves
//! as it did before the upgrade.
//!
//! 0.29 closed a menu only on a press outside it, on Escape or on an explicit
//! `ui.close()`; 0.38 also closes it on any click inside, which would drop a
//! menu of checkboxes or fields after the first tick; the pointer rule is
//! [`crate::popup::settle`]'s, a press outside. 0.29 also opened a button's menu
//! `menu_spacing` below it with the first item's text under the button's,
//! `menu_width` wide, and kept the open button's border.
//! Submenus inherit all of it from the root they open in.

use eframe::egui;
use egui::containers::menu::MenuState;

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
    let inner = show(below(&response), response.rect, false, add);
    egui::InnerResponse::new(inner.map(|shown| shown.inner), response)
}

/// The menu a painted `door` opens beside `place`: a click toggles it, a right
/// click opens it.
pub(crate) fn from_door(door: &egui::Response, place: egui::Rect, add: impl FnOnce(&mut egui::Ui)) {
    let command = if door.secondary_clicked() {
        Some(egui::SetOpenCommand::Bool(true))
    } else {
        door.clicked().then_some(egui::SetOpenCommand::Toggle)
    };
    let placed = door.clone().with_new_rect(place);
    show(below(&placed).open_memory(command), door.rect, false, add);
}

/// The context menu `response` opens, or moves, on a secondary click, at the pointer.
pub(crate) fn context_menu(
    response: &egui::Response,
    add: impl FnOnce(&mut egui::Ui),
) -> Option<egui::InnerResponse<()>> {
    let style = response.ctx.global_style();
    let popup = pinned(egui::Popup::context_menu(response), &style);
    show(
        popup,
        egui::Rect::NOTHING,
        response.secondary_clicked(),
        add,
    )
}

/// Show `popup`, closed by a press outside it and its `door` unless `reopened`.
fn show<R>(
    popup: egui::Popup<'_>,
    door: egui::Rect,
    reopened: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    let (ctx, id) = (popup.ctx().clone(), popup.get_id());
    let shown = popup.show(add)?;
    crate::popup::settle(&ctx, id, shown.response.layer_id, |at| {
        reopened || door.contains(at) || !outside(&ctx, id, at)
    });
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
