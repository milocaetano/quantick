//! The chain at the toolbar's right end: the floppy (while the workspace holds
//! unsaved edits), the +, the live layout miniature and the tab's workspace,
//! each its own button, linked in the workspace's colour (design A-3).
//!
//! It draws what the app hands it and answers what was pressed; the dirty
//! comparison, the saved layout and the tree it pictures are the headless
//! model's.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_appearance::{PremultipliedRgba, layout_picker::ColourInks};
use quantick_workspace::canvas::PaneTree;

use super::ToolbarAction;
use crate::scene_painter::{self, boxed, premultiplied};
use crate::theme;
use egui::Response;
use quantick_appearance::{Token, tab_strip::WORKSPACE_CAPSULE_BAR_PT as BAR};
use quantick_ui_model::chrome_toolbar::{RevertSlot, capsule_scene as look};
use quantick_ui_model::layout_picker as picker;

/// The chain's buttons' height: just under the +'s (the trader's ask of
/// 2026-11-24).
const HEIGHT_PX: f32 = 28.0;
/// The live layout miniature, inside the layout button.
const MINIATURE: egui::Vec2 = egui::vec2(40.0, 14.0);
/// Air around the miniature, the name and the carets.
const PAD_PX: f32 = look::PAD_PT;
/// The link between two buttons of the chain: its length.
const LINK_PX: f32 = 8.0;
/// The revert's glyph, a fifth over the floppy's so its arrow reads.
const REVERT_GLYPH_PX: f32 = 15.5;

/// What the capsule shows this frame.
pub struct CapsuleModel<'a> {
    /// The docked panes the canvas draws, as the model's tree.
    pub tree: &'a PaneTree,
    /// The tab's workspace name, and its colour: the tint, border and left bar.
    pub workspace: &'a str,
    pub colour: Option<quantick_workspace::workspace_colour::WorkspaceColour>,
    /// Auto save is off and the workspace differs from its save.
    pub unsaved: bool,
    /// What differs is the layout: the miniature wears the dot too.
    pub layout_unsaved: bool,
    pub revert: &'a RevertSlot,
    /// The workspace menu hangs from the name.
    pub menu_open: bool,
    /// The layout popover hangs from the miniature.
    pub popover_open: bool,
    /// The ADD TO CANVAS menu hangs from the + left of the capsule.
    pub add_open: bool,
    /// A short row: the name gives way to its caret (its hover still names
    /// it), so TRADE keeps its place.
    pub compact: bool,
}

/// Where the capsule's parts ended up, for the popover, the workspace menu
/// and the observer scene.
#[derive(Clone, Copy, Debug)]
pub struct CapsuleRects {
    pub add: Option<egui::Rect>,
    pub floppy: Option<egui::Rect>,
    pub revert: Option<egui::Rect>,
    pub miniature: egui::Rect,
    pub name: egui::Rect,
}

impl Default for CapsuleRects {
    fn default() -> Self {
        Self {
            add: None,
            floppy: None,
            revert: None,
            miniature: egui::Rect::NOTHING,
            name: egui::Rect::NOTHING,
        }
    }
}

/// The name the capsule paints: none while compact.
fn shown_name<'a>(model: &CapsuleModel<'a>) -> &'a str {
    if model.compact { "" } else { model.workspace }
}

/// The layout and workspace buttons' widths: air, face and caret.
fn widths(ui: &egui::Ui, model: &CapsuleModel<'_>) -> (f32, f32) {
    // Measured in the font the scene paints the label in.
    let font = theme::get(ui.ctx()).font_at(look::LABEL_FONT, look::LABEL_FONT.reference_size());
    let text = |text: &str| {
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE);
        galley.size().x
    };
    let caret = text(icons::CARET_DOWN);
    let name = text(shown_name(model));
    let layout = PAD_PX + MINIATURE.x + PAD_PX + caret + PAD_PX;
    // The name stands clear of the colour bar; compact shows no name.
    let lead = if name > 0.0 { BAR } else { 0.0 };
    (layout, lead + PAD_PX + name + PAD_PX + caret + PAD_PX)
}

/// The width [`draw`] takes, + and floppy included, for the collapse plan.
pub fn width(ui: &egui::Ui, model: &CapsuleModel<'_>) -> f32 {
    let (layout, workspace) = widths(ui, model);
    let squares = u8::from(model.unsaved) + u8::from(model.revert.press().is_some());
    let chain = LINK_PX + layout + LINK_PX + crate::add_widget::BUTTON_PX;
    workspace + chain + f32::from(squares) * (LINK_PX + HEIGHT_PX)
}

/// `prims` ([`look`]) in the window's palette.
fn blit(ui: &egui::Ui, prims: &[ScenePrim]) {
    let palette = theme::get(ui.ctx());
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, prims, &palette);
}

/// A widget colour as a scene's fixed ink.
fn ink(colour: egui::Color32) -> Ink {
    premultiplied(colour).into()
}

fn line(edge: egui::Stroke) -> Stroke {
    let (width, ink) = (edge.width, ink(edge.color));
    Stroke { width, ink }
}

/// A short line in `colour` across the row's middle, joining two buttons.
fn link(ui: &mut egui::Ui, colour: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(LINK_PX, HEIGHT_PX), egui::Sense::hover());
    blit(ui, &[look::link(boxed(rect), ink(colour))]);
}

/// One square button of the chain, linked to the one before it.
fn square(ui: &mut egui::Ui, edge: egui::Stroke, glyph: (&str, f32, Token)) -> Response {
    link(ui, edge.color);
    let (rect, response) =
        ui.allocate_exact_size(egui::Vec2::splat(HEIGHT_PX), egui::Sense::click());
    let fill = if response.hovered() {
        Token::Control.into()
    } else {
        ink(ui.visuals().widgets.inactive.weak_bg_fill)
    };
    let scale = theme::get(ui.ctx())
        .resolved
        .typography
        .scale(look::GLYPH_FONT);
    let (glyph, size, token) = glyph;
    let at = boxed(rect);
    let glyph = look::glyph(at, (glyph, size, token.into()), scale);
    blit(ui, &[look::button(at, fill, line(edge)), glyph]);
    response
}

/// Draw the chain right to left (the toolbar's right run grows inwards):
/// workspace, layout, +, the revert slot, then the floppy while unsaved, each
/// its own button, joined by short links in the workspace's colour.
pub fn draw(
    ui: &mut egui::Ui,
    model: &CapsuleModel<'_>,
    actions: &mut Vec<ToolbarAction>,
) -> CapsuleRects {
    let palette = theme::get(ui.ctx());
    let theme = &palette.resolved;
    let caret = |ui: &egui::Ui, rect| blit(ui, &[look::caret(boxed(rect), icons::CARET_DOWN)]);
    let stroke = ui.visuals().widgets.inactive.bg_stroke;
    let hovered = ui.visuals().widgets.hovered.weak_bg_fill;
    // A workspace's colour tints the two fills and takes every border and link.
    let fill = |lit: bool| match model.colour {
        Some(colour) => {
            let [r, g, b, a] = quantick_stores::workspaces::capsule_fill(colour, theme, lit);
            egui::Color32::from_rgba_premultiplied(r, g, b, a)
        }
        None if lit => hovered,
        None => palette.control(),
    };
    let edge = model.colour.map(|colour| {
        let [r, g, b] = colour.rgb(theme.dark);
        egui::Stroke::new(stroke.width, egui::Color32::from_rgb(r, g, b))
    });
    let border = edge.unwrap_or(stroke);
    let (layout_w, name_w) = widths(ui, model);
    let (name_rect, menu) =
        ui.allocate_exact_size(egui::vec2(name_w, HEIGHT_PX), egui::Sense::click());
    let lit = model.menu_open || menu.hovered();
    blit(
        ui,
        &[look::button(boxed(name_rect), ink(fill(lit)), line(border))],
    );
    if let Some(edge) = edge {
        let ([left, top, right, bottom], bar) =
            look::workspace_bar(boxed(name_rect), ink(edge.color));
        let clip = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
        let painter = ui.painter().with_clip_rect(clip);
        scene_painter::paint(&painter, egui::Pos2::ZERO, &[bar], &palette);
    }
    blit(ui, &[look::name(boxed(name_rect), shown_name(model))]);
    let mid = name_rect.center().y;
    caret(ui, name_rect);
    if menu
        .on_hover_text(format!("Workspace \u{201c}{}\u{201d}", model.workspace))
        .clicked()
    {
        actions.push(ToolbarAction::ToggleWorkspaceMenu);
    }
    link(ui, border.color);
    let (miniature, layout) =
        ui.allocate_exact_size(egui::vec2(layout_w, HEIGHT_PX), egui::Sense::click());
    let ground = fill(model.popover_open || layout.hovered());
    blit(
        ui,
        &[look::button(boxed(miniature), ink(ground), line(border))],
    );
    let face = egui::pos2(miniature.left() + PAD_PX, mid - MINIATURE.y / 2.0);
    let face = egui::Rect::from_min_size(face.round(), MINIATURE);
    let at = picker::Rect::new(face.left(), face.top(), face.width(), face.height());
    let tree = picker::miniature(model.tree, at, model.colour, ground.to_array(), theme);
    super::layout_popover::paint(ui.painter(), egui::Pos2::ZERO, &tree);
    if model.layout_unsaved {
        blit(ui, &[look::unsaved_dot(face.right_top().into())]);
    }
    caret(ui, miniature);
    if layout.on_hover_text("Layout (Ctrl+Shift+1…)").clicked() {
        actions.push(ToolbarAction::ToggleLayoutPopover);
    }
    link(ui, border.color);
    let add = crate::add_widget::button(ui, model.add_open, edge);
    if add.clicked() {
        actions.push(ToolbarAction::ToggleAddMenu);
    }
    let revert = model.revert.press().map(|press| {
        let undo = matches!(model.revert, RevertSlot::Undo);
        let glyph = [icons::ARROW_U_UP_LEFT, icons::ARROW_U_UP_RIGHT][usize::from(undo)];
        let ink = [Token::TextPrimary, Token::Accent][usize::from(undo)];
        let response = square(ui, border, (glyph, REVERT_GLYPH_PX, ink));
        let rect = response.rect;
        (response.on_hover_text(press.hover).clicked()).then(|| actions.push(press.action));
        rect
    });
    let floppy = model
        .unsaved
        .then(|| save_button(ui, model, border, actions));
    CapsuleRects {
        add: Some(add.rect),
        floppy,
        revert,
        miniature,
        name: name_rect,
    }
}

fn save_button(
    ui: &mut egui::Ui,
    model: &CapsuleModel<'_>,
    border: egui::Stroke,
    actions: &mut Vec<ToolbarAction>,
) -> egui::Rect {
    let response = square(ui, border, (icons::FLOPPY_DISK, 13.0, Token::TextPrimary));
    let rect = response.rect;
    let dot = rect.right_top() + egui::vec2(-3.0, 3.0);
    blit(ui, &[look::unsaved_dot(dot.into())]);
    if response
        .on_hover_text(format!("Save \u{201c}{}\u{201d} (Ctrl+S)", model.workspace))
        .clicked()
    {
        actions.push(ToolbarAction::SaveWorkspace);
    }
    rect
}

/// The tree's panes inside `rect`, exactly as the canvas lays them out: a
/// timeframe chart outlined, the flow pane filled with `flow`'s tint.
pub fn paint_tree(painter: &egui::Painter, rect: egui::Rect, tree: &PaneTree, flow: Token) {
    let palette = theme::get(painter.ctx());
    let ink = |colour: egui::Color32| PremultipliedRgba::from_premultiplied(colour.to_array());
    let inks = ColourInks::panes(ink(*palette.get(flow)), ink(palette.text_faint()));
    let at = picker::Rect::new(rect.left(), rect.top(), rect.width(), rect.height());
    super::layout_popover::paint(
        painter,
        egui::Pos2::ZERO,
        &picker::thumbnail(tree, at, &inks),
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A capsule for a toolbar under test: the flow pane alone, saved.
    pub(crate) fn model() -> CapsuleModel<'static> {
        CapsuleModel {
            tree: crate::canvas_layout::LAYOUT_PRESETS[0].tree,
            workspace: "Default",
            colour: None,
            unsaved: false,
            layout_unsaved: false,
            revert: &RevertSlot::Empty,
            menu_open: false,
            popover_open: false,
            add_open: false,
            compact: false,
        }
    }
}
