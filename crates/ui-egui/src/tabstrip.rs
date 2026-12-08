//! The market tab strip and the source picker behind its `+`
//! (`docs/ux/ui-design-model.md` §11).
//!
//! One chip per open market in the native title strip. The picker shares the
//! toolbar's configured source catalog.

use eframe::egui;
use quantick_appearance::Token;
use quantick_appearance::tab_strip::{home_glow_strength, tab_ink};
use quantick_session::tab_chip::{self as face_layout, CloseSlot, FaceLayout, Squeeze};
use quantick_ui_model::chrome_tab_strip::{scene, squeezed_faces};
use quantick_workspace::arrangement::strip::{
    StripRoom, StripSurface, TabFeed, chip_parts, fit_tabs, tab_hover,
};
use std::sync::Arc;

use crate::scene_painter::{self, premultiplied};
use crate::theme::{self, Palette};

const STRIP_CONTROLS_WIDTH_PX: f32 = 66.0;
const CHIP_MIN_WIDTH_PX: f32 = 44.0;
/// A window so narrow the strip is in its compact form: the × and a sliver.
const CHIP_COMPACT_MIN_WIDTH_PX: f32 = 38.0;
pub(crate) const CHIP_HEIGHT: f32 = 30.0;

const CLOSE_GLYPH_PX: f32 = 14.0;
const ADD_GLYPH_PX: f32 = 17.0;
const ADD_WIDTH_PX: f32 = 30.0;

/// The plate-less Q, the wordmark's first letter: its 22 px box, the glyph inside.
const HOME_Q: egui::Vec2 = egui::Vec2::splat(22.0);
const HOME_TEXT_PX: f32 = 15.0;
// Window edge to the Home tab, tab edge to the Q, Q to text, text to edge.
pub(crate) const STRIP_EDGE_PX: f32 = 10.0;
pub(crate) const HOME_PADDING_LEFT_PX: f32 = 9.0;
pub(crate) const HOME_LOGO_GAP_PX: f32 = 2.0;
pub(crate) const HOME_PADDING_RIGHT_PX: f32 = 14.0;
/// The Q alone, centred in its own height with the labelled form's margin.
pub(crate) const HOME_MIN_WIDTH_PX: f32 = HOME_PADDING_LEFT_PX * 2.0 + HOME_Q.y;

pub use quantick_ui_model::chrome_tab_strip::{Action as TabAction, Chip as TabChip};

/// Draw the strip and report the one action it produced.
///
/// `closable` is false for the last tab: closing it would leave the window
/// with no market and nothing to draw, so the affordance is disabled and says
/// why rather than vanishing.
#[derive(Default)]
pub(crate) struct StripDrawn {
    pub(crate) bounds: Option<egui::Rect>,
    pub(crate) drag_started: Option<u64>,
    pub(crate) reveal: Option<usize>,
    pub(crate) close: Vec<egui::Rect>,
    pub(crate) allow_close_last: bool,
    pub(crate) home: Option<egui::Rect>,
    pub(crate) tabs: Vec<(usize, egui::Rect)>,
    /// Each tab's id, its sheet and × as drawn, the stage its face wore and
    /// the workspace colour it painted in its corner.
    pub(crate) tab_ids: Vec<(u64, egui::Rect, Squeeze, Option<[u8; 3]>)>,
    pub(crate) add: Option<egui::Rect>,
    pub(crate) overflow: Option<egui::Rect>,
    /// Each tab's face, measured once while its words hold.
    pub(crate) faces: face_layout::FaceCache,
}

pub(crate) fn draw(
    ui: &mut egui::Ui,
    chips: &[TabChip],
    active: usize,
    surface: &StripSurface,
    (drawn, root): (&mut StripDrawn, &Palette),
) -> Option<TabAction> {
    let palette = theme::get(ui.ctx());
    drawn.bounds = Some(ui.max_rect().intersect(ui.clip_rect()));
    drawn.drag_started = None;
    drawn.close.clear();
    drawn.tabs.clear();
    drawn.tab_ids.clear();
    drawn.add = None;
    drawn.overflow = None;
    let compact = ui.available_width() < 240.0;
    ui.spacing_mut().item_spacing.x = if compact { 2.0 } else { 4.0 };
    ui.spacing_mut().button_padding = egui::vec2(if compact { 2.0 } else { 8.0 }, 4.0);
    ui.spacing_mut().interact_size.y = CHIP_HEIGHT;
    let controls_width = [STRIP_CONTROLS_WIDTH_PX, 56.0][usize::from(compact)];
    let label = home_label(ui);
    let after_q = label.iter().map(|galley| galley.size().x).sum::<f32>() + HOME_LOGO_GAP_PX;
    let labelled = HOME_PADDING_LEFT_PX + HOME_Q.x + after_q + HOME_PADDING_RIGHT_PX;
    let (gap, scale) = (ui.spacing().item_spacing.x, ui.ctx().pixels_per_point());
    // Measured in the face's own font, the one the scene paints it in.
    let face_font = |pt: f32| root.font_at(scene::FACE_FONT, pt / face_scale(root));
    let width = |text: &str, pt: f32| laid(ui, text, face_font(pt)).size().x;
    let room = ui.available_width() - controls_width - gap;
    let active_chip = surface.active_chip(active);
    // A compact strip has no room for the margins: the Q alone in a square tab.
    let bare = [HOME_MIN_WIDTH_PX, CHIP_HEIGHT][usize::from(compact)];
    let rooms = (room, room - labelled, gap);
    let (squeeze, faces) =
        squeezed_faces(chips, active_chip, rooms, scale, &mut drawn.faces, width);
    let natural: Vec<f32> = faces.iter().map(|(f, t)| f.width + t.reserve()).collect();
    let floor = [CHIP_MIN_WIDTH_PX, CHIP_COMPACT_MIN_WIDTH_PX][usize::from(compact)];
    let home = (labelled, bare);
    let strip = StripRoom {
        room,
        home,
        gap,
        floor,
    };
    let fit = fit_tabs(&natural, strip, drawn.reveal.unwrap_or(active));
    let shown = fit.home_labelled.then_some((label, labelled));
    let mut action = draw_home_tab(ui, &palette, surface.is_home(), shown, bare, drawn)
        .then_some(TabAction::Home);
    let closable = chips.len() > 1 || drawn.allow_close_last;
    for (index, chip_width) in fit.visible.clone().zip(fit.widths) {
        let (chip, (face, target)) = (&chips[index], &faces[index]);
        ui.push_id(("market_tab", chip.id), |ui| {
            let selected = active_chip == Some(index);
            let surface = ui.painter().add(egui::Shape::Noop);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().button_padding = egui::Vec2::ZERO; // × exactly its target
            let (body, response) = ui.allocate_exact_size(
                egui::vec2((chip_width - target.width()).max(0.0), CHIP_HEIGHT),
                egui::Sense::click_and_drag(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    selected,
                    &chip.label,
                )
            });
            let (symbol, venue) = chip_parts(&chip.label);
            let hover = tab_hover(&chip.workspace, symbol, venue, chip.feed);
            let response = response.on_hover_text(hover);
            if response.clicked() && !selected {
                action = Some(TabAction::Activate(index));
            }
            if response.drag_started() {
                drawn.drag_started = Some(chip.id);
            }
            let bounds = response.rect.intersect(ui.clip_rect());
            if bounds.is_positive() {
                drawn.tabs.push((index, bounds));
            }
            // A stable close target, so hover never shifts adjacent controls.
            {
                let close_target = egui::Rect::from_min_size(
                    ui.next_widget_position(),
                    egui::vec2(target.width(), CHIP_HEIGHT),
                );
                let close_hot = ui.rect_contains_pointer(close_target);
                let slot = target.slot(selected, response.hovered() || close_hot);
                let hot = close_hot && closable && slot == CloseSlot::Close;
                if hot {
                    let disc = scene::close_hover(close_target.center().into());
                    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[disc], root);
                }
                let glyph = egui::RichText::new(target.glyph()).size(CLOSE_GLYPH_PX);
                let close = ui
                    .add_enabled_ui(closable, |ui| {
                        ui.add_visible(
                            slot == CloseSlot::Close,
                            egui::Button::new(glyph.color(*root.get(tab_ink(hot))))
                                .frame(false)
                                .min_size(egui::vec2(target.width(), CHIP_HEIGHT)),
                        )
                    })
                    .inner;
                let close = if closable {
                    close.on_hover_text("Close tab (Ctrl+W)")
                } else {
                    close.on_disabled_hover_text(
                        "The last tab stays open — a window with no market has nothing to show",
                    )
                };
                drawn.close.push(close.rect);
                let sheet = response.rect.union(close.rect);
                let chip_bounds = sheet.intersect(ui.clip_rect());
                if chip_bounds.is_positive() {
                    let told = (chip.id, chip_bounds, squeeze.for_tab(selected), chip.corner);
                    drawn.tab_ids.push(told);
                }
                let hovered = response.hovered() || close.hovered();
                let pointer = (hovered, response.has_focus() || close.has_focus());
                let lit =
                    paint_tab_surface(ui, root, surface, (sheet, chip.corner), selected, pointer);
                // Lit whenever its sheet is (body, × or focus); a shown × covers its end.
                let face_rect = [sheet, body][usize::from(slot == CloseSlot::Close)];
                paint_chip_face(ui, root, (chip, face), face_rect, (lit, selected));
                if close.clicked() {
                    action = Some(TabAction::Close(index));
                }
            }
        });
    }
    if fit.visible.len() < chips.len() {
        let overflow = ui.push_id("market_overflow", |ui| {
            let dots = egui::Button::new(egui::RichText::new("...").size(17.0)).frame(false);
            egui::menu::menu_custom_button(ui, dots, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for (index, chip) in chips.iter().enumerate() {
                            let mut text = egui::RichText::new(&chip.label);
                            if chip.feed == TabFeed::Replay {
                                text = text.color(root.replay_ink());
                            }
                            if ui
                                .push_id(chip.id, |ui| {
                                    ui.selectable_label(active_chip == Some(index), text)
                                })
                                .inner
                                .clicked()
                            {
                                action = Some(TabAction::Activate(index));
                                ui.close_menu();
                            }
                        }
                    });
            })
        });
        let bounds = overflow.inner.response.rect.intersect(ui.clip_rect());
        drawn.overflow = bounds.is_positive().then_some(bounds);
    }
    let add = ui
        .push_id("market_new", |ui| {
            ui.add_sized(
                [if compact { 24.0 } else { ADD_WIDTH_PX }, CHIP_HEIGHT],
                egui::Button::new(egui::RichText::new("+").size(ADD_GLYPH_PX)).frame(false),
            )
            .on_hover_text("Open another market (Ctrl+T)")
        })
        .inner;
    let bounds = add.rect.intersect(ui.clip_rect());
    drawn.add = bounds.is_positive().then_some(bounds);
    if add.clicked() {
        action = Some(TabAction::New);
    }
    action
}

/// The theme's scale of the face's role: the scene divides fixed sizes by it.
fn face_scale(palette: &Palette) -> f32 {
    palette.resolved.typography.scale(scene::FACE_FONT)
}

/// One line of text in `font`.
fn laid(ui: &egui::Ui, text: &str, font: egui::FontId) -> Arc<egui::Galley> {
    ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, egui::Color32::PLACEHOLDER))
}

/// The tab's face inside `body` ([`scene::face`]), in the strip's palette.
fn paint_chip_face(
    ui: &egui::Ui,
    palette: &Palette,
    (chip, face): (&TabChip, &FaceLayout),
    body: egui::Rect,
    lit_open: (bool, bool),
) {
    let painter = ui.painter().with_clip_rect(body.intersect(ui.clip_rect()));
    let runs = scene::face((chip, face), boxed(body), lit_open, face_scale(palette));
    for run in &runs {
        let clip = |[l, t, r, b]: [f32; 4]| egui::Rect::from_min_max((l, t).into(), (r, b).into());
        let painter = run
            .clip
            .map_or_else(|| painter.clone(), |at| painter.with_clip_rect(clip(at)));
        scene_painter::paint(&painter, egui::Pos2::ZERO, &run.prims, palette);
    }
}

/// An egui box as a scene's `[left, top, right, bottom]`.
fn boxed(rect: egui::Rect) -> [f32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
}

type HomeLabel = [std::sync::Arc<egui::Galley>; 2];

/// After the Q, in Hack at −0.02 em: "uan" in primary ink, "tick" in the brand.
fn home_label(ui: &egui::Ui) -> HomeLabel {
    let font = egui::FontId::monospace(HOME_TEXT_PX);
    let mut format = egui::TextFormat::simple(font, egui::Color32::PLACEHOLDER);
    format.extra_letter_spacing = -0.02 * HOME_TEXT_PX;
    let job = |part: &str| egui::text::LayoutJob::single_section(part.into(), format.clone());
    ui.fonts(|f| ["uan", "tick"].map(|part| f.layout_job(job(part))))
}

/// The first tab: the Q and "uantick" centred on one line, or the Q alone and
/// centred in `bare` points when `label` is `None`. No tab shape: a soft glow
/// sits behind the Q ([`home_glow_strength`]). Returns whether it was pressed.
fn draw_home_tab(
    ui: &mut egui::Ui,
    palette: &Palette,
    active: bool,
    label: Option<(HomeLabel, f32)>,
    bare: f32,
    drawn: &mut StripDrawn,
) -> bool {
    let width = label.as_ref().map_or(bare, |(_, width)| *width);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, CHIP_HEIGHT), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, ui.is_enabled(), active, "Home")
    });
    let response = response.on_hover_text("Home · Ctrl+1");
    let bounds = rect.intersect(ui.clip_rect());
    drawn.home = bounds.is_positive().then_some(bounds);
    if response.has_focus() {
        let ring = scene::focus_ring(boxed(rect));
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[ring], palette);
    }
    let q_x = match label {
        Some(_) => rect.left() + HOME_PADDING_LEFT_PX + HOME_Q.x / 2.0,
        None => rect.center().x,
    };
    let q = egui::Rect::from_center_size(egui::pos2(q_x, rect.center().y), HOME_Q);
    let q = ui.painter().round_rect_to_pixels(q); // One grid for the Q and its text.
    if let Some(strength) = home_glow_strength(active, response.hovered()) {
        let glow = premultiplied(*palette.get(Token::HomeGlow));
        let glow = scene::home_glow(q.center().into(), glow, strength);
        // Under the Q, clipped from the window's corner: `with_clip_rect` only narrows.
        let mut painter = ui.painter().clone();
        painter.set_clip_rect(ui.clip_rect().with_min_x(0.0).with_min_y(0.0));
        scene_painter::paint(&painter, egui::Pos2::ZERO, &[glow], palette);
    }
    crate::surfaces::home::paint_logo(ui, q, crate::surfaces::home::Logo::Q);
    if let Some(([uan, tick], _)) = label {
        let mut x = q.right() + HOME_LOGO_GAP_PX;
        // The wordmark never dims: lit or not, "uan" stays in primary ink.
        for (galley, color) in [(uan, palette.text_primary()), (tick, palette.brand())] {
            // CSS centres the 15 px line box: the font's unrounded metrics.
            let glyph = galley.rows[0].glyphs[0];
            let y = q.center().y + glyph.font_ascent - glyph.font_height / 2.0 - glyph.pos.y;
            let at = egui::pos2(x, y);
            x += galley.size().x;
            ui.painter().galley(at, galley, color);
        }
    }
    response.clicked()
}

/// A market tab's sheet ([`scene::sheet`]) in its reserved `slot`, under its
/// × and face, from `bounds` to the strip's floor, and its focus ring.
/// Returns whether the tab is lit.
fn paint_tab_surface(
    ui: &egui::Ui,
    palette: &Palette,
    slot: egui::layers::ShapeIdx,
    (bounds, corner): (egui::Rect, Option<[u8; 3]>),
    selected: bool,
    (hovered, focused): (bool, bool),
) -> bool {
    let rect = boxed(bounds.with_max_y(ui.max_rect().bottom()));
    let sheet = scene::sheet(rect, selected, corner);
    scene_painter::set(ui.painter(), slot, &sheet, palette);
    if focused {
        let ring = [scene::focus_ring(rect)];
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &ring, palette);
    }
    selected || hovered || focused
}
