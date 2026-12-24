//! The layout strip: one tab per layout in the footer of every visible chart
//! pane — the door to [`quantick_workspace::layout_document`] a trader reaches with the mouse.
//!
//! Drawn from the book and nothing else: a tab per layout in strip order,
//! the active one lit, a `+` after the last. Click switches; double-click
//! renames in place; the context menu holds Rename and Delete, so the two
//! rarer actions are discoverable without a hover hint. Every action goes
//! back to the app as a [`StripAction`] and is applied there — the strip
//! never edits the book, which is what keeps the keyboard, the menu and the
//! control plane on the same code path as the click.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::chrome_widgets;

use crate::scene_painter::{self, FontMeasure, boxed};
use crate::theme;
use quantick_ui_model::layout_strip::{
    ADD_ICON_SIZE_PX, RENAME_WIDTH_PX, SCROLLBAR_WIDTH_PX, StripModel, StripTab, TAB_GAP_PX,
};
use quantick_workspace::layout_document::{LayoutId, MAX_LAYOUT_NAME};

pub use quantick_ui_model::layout_dialogs::StripAction;

/// Where the last draw of pane `salt`'s strip ended its tabs.
pub fn tabs_end(ctx: &egui::Context, salt: u64) -> Option<f32> {
    ctx.data(|data| data.get_temp(tabs_end_id(salt)))
}

fn tabs_end_id(salt: u64) -> egui::Id {
    egui::Id::unique(("layout_strip_tabs_end", salt))
}

/// Draw one pane-local strip and collect what it asked for.
///
/// `salt` is the pane's stable id. Each replica needs independent egui scroll
/// and interaction memory even though every one reads the same catalogue.
pub fn draw(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    salt: u64,
    model: StripModel<'_>,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::layout_dialogs::Model>,
) -> Vec<StripAction> {
    let palette = theme::get(ui.ctx());
    let mut actions = Vec::new();
    let chrome = chrome_widgets::layout_strip_chrome(boxed(rect));
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &chrome, &palette);
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("layout_strip", salt))
            .max_rect(rect.shrink2(egui::vec2(6.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let scroll = &mut content.spacing_mut().scroll;
    scroll.floating = true;
    scroll.bar_width = SCROLLBAR_WIDTH_PX;
    scroll.floating_allocated_width = 0.0;
    let active_memory = egui::Id::unique(("layout_strip_active", salt));
    let reveal_active = ui.ctx().data_mut(|data| {
        let changed = data.get_temp::<LayoutId>(active_memory) != Some(model.active);
        data.insert_temp(active_memory, model.active);
        changed
    });
    egui::ScrollArea::horizontal()
        .id_salt(("layout_strip_tabs", salt))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .auto_shrink([false, false])
        .scroll_source(egui::scroll_area::ScrollSource::ALL)
        .show(&mut content, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = TAB_GAP_PX;
                for tab in model.tabs() {
                    if let Some(draft) = tab.draft {
                        draw_rename_box(ui, draft.to_owned(), session);
                    } else {
                        draw_tab(ui, &tab, reveal_active, model.can_delete, &mut actions);
                    }
                }
                let add = ui.add_enabled(
                    model.can_add,
                    egui::Button::new(
                        egui::RichText::new(icons::PLUS)
                            .size(ADD_ICON_SIZE_PX)
                            .color(palette.text_muted()),
                    )
                    .frame(false),
                );
                let add = add
                    .on_hover_text("New layout")
                    .on_disabled_hover_text("The workspace holds as many layouts as it can");
                if add.clicked() {
                    actions.push(StripAction::Create);
                }
                let end = add.rect.right();
                (ui.ctx()).data_mut(|data| data.insert_temp(tabs_end_id(salt), end));
            });
        });
    actions
}

fn draw_tab(
    ui: &mut egui::Ui,
    tab: &StripTab<'_>,
    reveal_active: bool,
    can_delete: bool,
    actions: &mut Vec<StripAction>,
) {
    let (layout, active) = (tab.layout, tab.active);
    let palette = theme::get(ui.ctx());
    let width = chrome_widgets::layout_tab_width(&layout.name, &FontMeasure(ui.ctx(), &palette));
    let size = egui::vec2(width, ui.available_height());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_text("Click to switch · double-click to rename");
    if active && reveal_active {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    if ui.is_rect_visible(rect) {
        let prims =
            chrome_widgets::layout_strip_tab(boxed(rect), &layout.name, active, response.hovered());
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
    actions.extend(tab.click(response.clicked(), response.double_clicked()));
    crate::menus::context_menu(&response, |ui| {
        if ui.button("Rename").clicked() {
            actions.push(StripAction::BeginRename(layout.id));
            ui.close();
        }
        let delete = ui
            .add_enabled(can_delete, egui::Button::new("Delete"))
            .on_disabled_hover_text("The last layout stays");
        if delete.clicked() {
            actions.push(StripAction::Delete(layout.id));
            ui.close();
        }
    });
}

fn draw_rename_box(
    ui: &mut egui::Ui,
    mut draft: String,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::layout_dialogs::Model>,
) {
    let edit = egui::TextEdit::singleline(&mut draft)
        .desired_width(RENAME_WIDTH_PX)
        .char_limit(MAX_LAYOUT_NAME)
        .font(egui::TextStyle::Body)
        .hint_text("Layout name");
    let response = ui.add(edit);
    let lost = crate::widgets::lost_focus(&response);
    if !response.has_focus() && !lost {
        response.request_focus();
    }
    // Consumed, not read: a key the box answered must not fall through to
    // the chart, where Escape drops a selection and Enter places an anchor.
    let escape = ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let enter =
        !escape && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    use quantick_ui_model::layout_dialogs::Intent;
    if response.changed() {
        session.update(Intent::Edit(draft));
    }
    if let Some(finish) = Intent::finish(escape, enter, lost) {
        session.update(finish);
    }
}
