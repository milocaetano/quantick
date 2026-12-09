//! The layout strip: one tab per layout in the footer of every visible chart
//! pane — the door to [`crate::layouts`] a trader reaches with the mouse.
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

use crate::layouts::{ChartLayout, LayoutId, MAX_LAYOUT_NAME};
use crate::scene_painter::{self, boxed};
use crate::theme;

/// The strip's height, in pixels. One text line, its padding, and a floating
/// horizontal scrollbar when the pane cannot hold the whole catalogue.
pub const STRIP_HEIGHT: f32 = 28.0;
/// Gap between tabs.
const TAB_GAP_PX: f32 = 2.0;
/// Width of the rename box: room for [`MAX_LAYOUT_NAME`] characters of body
/// text, so the longest legal name is typed without scrolling.
const RENAME_WIDTH_PX: f32 = 150.0;
/// Size of the `+` glyph, a touch larger than the labels so it reads as a
/// button rather than a tab called "+".
const ADD_ICON_SIZE_PX: f32 = 12.0;
/// Thin floating scrollbar fits below the footer labels without shrinking them.
const SCROLLBAR_WIDTH_PX: f32 = 3.0;

/// What the app hands the strip each frame.
pub struct StripModel<'a> {
    pub layouts: &'a [ChartLayout],
    /// The layout this strip's own pane shows — the one it lights.
    pub active: LayoutId,
    /// The layout under rename and its draft when this pane owns the editor.
    /// Other pane strips keep drawing the shared catalogue normally.
    pub rename: Option<(LayoutId, String)>,
    /// Whether another layout may be added.
    pub can_add: bool,
    /// Whether a layout may be deleted (never the last).
    pub can_delete: bool,
}

pub use quantick_ui_model::layout_dialogs::StripAction;

/// Draw one pane-local strip and collect what it asked for.
///
/// `salt` is the pane's stable id. Each replica needs independent egui scroll
/// and interaction memory even though every one reads the same catalogue.
pub fn draw(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    salt: u64,
    mut model: StripModel<'_>,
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
    let active_memory = egui::Id::new(("layout_strip_active", salt));
    let reveal_active = ui.ctx().data_mut(|data| {
        let changed = data.get_temp::<LayoutId>(active_memory) != Some(model.active);
        data.insert_temp(active_memory, model.active);
        changed
    });
    egui::ScrollArea::horizontal()
        .id_salt(("layout_strip_tabs", salt))
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .auto_shrink([false, false])
        .drag_to_scroll(true)
        .show(&mut content, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = TAB_GAP_PX;
                for layout in model.layouts {
                    let renaming = model
                        .rename
                        .as_ref()
                        .is_some_and(|(id, _)| *id == layout.id);
                    if renaming {
                        let (_, draft) = model.rename.as_mut().expect("rename checked above");
                        draw_rename_box(ui, draft, session);
                    } else {
                        draw_tab(
                            ui,
                            layout,
                            layout.id == model.active,
                            reveal_active,
                            model.can_delete,
                            &mut actions,
                        );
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
            });
        });
    actions
}

fn draw_tab(
    ui: &mut egui::Ui,
    layout: &ChartLayout,
    active: bool,
    reveal_active: bool,
    can_delete: bool,
    actions: &mut Vec<StripAction>,
) {
    let palette = theme::get(ui.ctx());
    let label_width = ui.fonts(|f| {
        f.layout_no_wrap(
            layout.name.clone(),
            egui::FontId::proportional(chrome_widgets::LAYOUT_LABEL_SIZE_PX),
            egui::Color32::PLACEHOLDER,
        )
        .size()
        .x
    });
    let size = egui::vec2(
        label_width + 2.0 * chrome_widgets::LAYOUT_TAB_PAD_X_PX,
        ui.available_height(),
    );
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
    if response.double_clicked() {
        actions.push(StripAction::BeginRename(layout.id));
    } else if response.clicked() && !active {
        actions.push(StripAction::Switch(layout.id));
    }
    response.context_menu(|ui| {
        if ui.button("Rename").clicked() {
            actions.push(StripAction::BeginRename(layout.id));
            ui.close_menu();
        }
        let delete = ui
            .add_enabled(can_delete, egui::Button::new("Delete"))
            .on_disabled_hover_text("The last layout stays");
        if delete.clicked() {
            actions.push(StripAction::Delete(layout.id));
            ui.close_menu();
        }
    });
}

fn draw_rename_box(
    ui: &mut egui::Ui,
    draft: &mut String,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::layout_dialogs::Model>,
) {
    let edit = egui::TextEdit::singleline(draft)
        .desired_width(RENAME_WIDTH_PX)
        .char_limit(MAX_LAYOUT_NAME)
        .font(egui::TextStyle::Body)
        .hint_text("Layout name");
    let response = ui.add(edit);
    if !response.has_focus() && !response.lost_focus() {
        response.request_focus();
    }
    // Consumed, not read: a key the box answered must not fall through to
    // the chart, where Escape drops a selection and Enter places an anchor.
    let escape = ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let enter =
        !escape && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    use quantick_ui_model::layout_dialogs::Intent;
    if response.changed() {
        session.update(Intent::Edit(draft.clone()));
    }
    if escape || enter || response.lost_focus() {
        session.update(Intent::Finish {
            escaped: escape,
            enter,
            lost_focus: response.lost_focus(),
        });
    }
}
