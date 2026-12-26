//! The layout strip: one tab per layout, opened over a chart's foot from the button
//! naming its layout — the door to [`quantick_workspace::layout_document`] by mouse.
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

use crate::scene_painter::{self, EguiRect as _, FontMeasure, boxed};
use crate::theme;
use quantick_ui_model::layout_strip::{
    ADD_ICON_SIZE_PX, PaneStrip, RENAME_WIDTH_PX, SCROLLBAR_WIDTH_PX, StripModel, StripTab,
    TAB_GAP_PX,
};
use quantick_workspace::layout_document::{LayoutId, MAX_LAYOUT_NAME};

use quantick_ui_model::layout_button::{self, LayoutButton};
pub use quantick_ui_model::layout_dialogs::StripAction;
use quantick_ui_model::layout_dialogs::{self, Intent};

/// One chart's foot this frame, as the window wires it.
pub struct Foot<'a> {
    pub strip: &'a PaneStrip,
    pub button: &'a LayoutButton,
    /// The layout's whole name.
    pub name: &'a str,
    /// What the warning mark beside the button says.
    pub warning: &'a str,
    pub open: bool,
}

/// The layout button at `foot`, laid out in the window's fonts.
pub fn button(
    ctx: &egui::Context,
    foot: layout_button::Foot,
    name: &str,
    marked: bool,
) -> LayoutButton {
    let palette = theme::get(ctx);
    let size = chrome_widgets::LAYOUT_LABEL_SIZE_PX;
    let scales = (ctx.pixels_per_point(), palette.body_font(size).size / size);
    LayoutButton::at(foot, name, marked, scales, &FontMeasure(ctx, &palette))
}

/// Draw a chart's layout button in its pane's corner and, while it is open, the strip
/// over the chart. Each is on a layer of its own under every floating chart, so no press
/// on them reaches this one. Answers what the strip asked for and where it or the button
/// stands.
pub fn draw_foot(
    ui: &egui::Ui,
    foot: &Foot<'_>,
    model: StripModel<'_>,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::layout_dialogs::Model>,
) -> (Vec<StripAction>, egui::Rect) {
    let (ctx, strip) = (ui.ctx(), foot.strip);
    let layer = |name: &str, at: egui::Rect| {
        egui::Area::new(egui::Id::unique((name, strip.pane)))
            .order(egui::Order::Background)
            .fixed_pos(at.min)
            .constrain(false)
            .fade_in(false)
    };
    let (rect, bounds) = (unboxed(foot.button.rect), unboxed(foot.button.bounds()));
    layer("layout_button", bounds).show(ctx, |ui| draw_button(ui, foot, session));
    if !foot.open {
        ctx.data_mut(|data| data.insert_temp(tabs_end_id(strip.pane), rect.right()));
        return (Vec::new(), rect);
    }
    let rect = strip.rect.egui();
    let shown = layer("layout_foot", rect).show(ctx, |ui| {
        ui.allocate_rect(rect, egui::Sense::click());
        ctx.request_repaint_after(layout_dialogs::DOOR_TICK);
        draw(ui, rect, strip.pane, model, session)
    });
    if crate::popup::take_escape(ctx, egui::Id::unique(("layout_foot", strip.pane))) {
        session.update(Intent::CloseStrip);
    }
    (shown.inner, rect)
}

/// The button and the warning mark after it. They sense drags too, so one begun here never
/// falls to the time axis they stand in.
fn draw_button(
    ui: &mut egui::Ui,
    foot: &Foot<'_>,
    session: &mut quantick_ui_model::UpdateSession<'_, quantick_ui_model::layout_dialogs::Model>,
) {
    let (button, palette) = (foot.button, theme::get(ui.ctx()));
    let hand = ui.allocate_rect(unboxed(button.rect), egui::Sense::click_and_drag());
    if hand.clicked() {
        session.update(Intent::PressButton(foot.strip.at));
    }
    let lit = foot.open || hand.is_pointer_button_down_on();
    let mut prims = button.prims(hand.hovered(), lit, icons::LAYOUT);
    hand.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(button.hover_text(foot.name, "Layouts · Alt+0"));
    if let Some(mark) = button.mark {
        prims.extend(button.mark_prims(icons::WARNING));
        ui.allocate_rect(unboxed(mark), egui::Sense::click_and_drag())
            .on_hover_text(foot.warning);
    }
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
}

fn unboxed([left, top, right, bottom]: [f32; 4]) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom))
}

/// Where the last draw of pane `salt`'s strip or button ended.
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
fn draw(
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
    if response.changed() {
        session.update(Intent::Edit(draft));
    }
    if let Some(finish) = Intent::finish(escape, enter, lost) {
        session.update(finish);
    }
}
