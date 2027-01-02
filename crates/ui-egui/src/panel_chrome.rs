//! Paints the settings panels' block structure as
//! [`quantick_appearance::panel_chrome`] decides it: the ground, the
//! full-bleed plates, a section's block under its band, and the subgroup
//! captions. The order-flow settings panel and the TRADES · SIM dock both
//! call these, so the two cannot drift apart.

use eframe::egui::{self, CornerRadius};
use quantick_appearance::panel_chrome::band_scene::{self, BandState};
use quantick_appearance::panel_chrome::{
    self as chrome, BLOCK_EDGE_PX, BLOCK_PAD_PX, BLOCK_RADIUS_PX, CAPTION_GAP_PX, CAPTION_SIZE,
    CAPTION_TRACKING_PX, PANEL_MARGIN_X_PX, PANEL_MARGIN_Y_PX, PLATE_PAD_X_PX, PLATE_PAD_Y_PX,
    Plate,
};
use quantick_appearance::scene::ScenePrim;

use crate::scene_painter::{self, FontMeasure};
use crate::theme;

/// A panel's own frame: the ground behind its blocks, inside the margin a
/// full-bleed plate reaches back across.
pub(crate) fn ground(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::NONE
        .fill(*theme::get(ctx).get(chrome::GROUND.fill))
        .inner_margin(egui::epaint::MarginF32::symmetric(
            PANEL_MARGIN_X_PX,
            PANEL_MARGIN_Y_PX,
        ))
}

/// A panel frame with egui 0.29's edge: 0.38 books the separator line a pixel
/// outside the frame, where 0.29 painted it over the panel's last pixel. `edge`
/// sets the resize side's outer margin to -1, giving that pixel back.
pub(crate) fn line_inside(
    mut frame: egui::Frame,
    edge: impl FnOnce(&mut egui::Margin),
) -> egui::Frame {
    edge(&mut frame.outer_margin);
    frame
}

/// A stroked frame laid out as egui 0.29's: 0.31 (#5575) counts the stroke
/// inside the frame, so the inner margin gives its width back.
pub(crate) fn stroke_inside(frame: egui::Frame) -> egui::Frame {
    frame.inner_margin(frame.inner_margin - frame.stroke.width.round() as i8)
}

/// What `add` draws on a plate of `surface` reaching `bleed` past the ui's
/// edges, every word on it in the plate's ink.
fn plate<R>(
    ui: &mut egui::Ui,
    surface: Plate,
    [x, top, bottom]: [f32; 3],
    rounding: egui::CornerRadius,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let palette = theme::get(ui.ctx());
    let bleed: egui::Margin = egui::epaint::MarginF32 {
        left: -x,
        right: -x,
        top: -top,
        bottom: -bottom,
    }
    .into();
    egui::Frame::NONE
        .fill(*palette.get(surface.fill))
        .corner_radius(rounding)
        .inner_margin(egui::epaint::MarginF32::symmetric(
            PLATE_PAD_X_PX,
            PLATE_PAD_Y_PX,
        ))
        .outer_margin(bleed)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.visuals_mut().override_text_color = Some(*palette.get(surface.ink));
            add(ui)
        })
        .inner
}

/// The panel's title plate, across its top margin; its buttons wear the
/// plate's ink, framed by it, and the band's fill under the pointer.
pub(crate) fn title_plate<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let reach = [PANEL_MARGIN_X_PX, PANEL_MARGIN_Y_PX, 0.0];
    plate(ui, chrome::TITLE_PLATE, reach, CornerRadius::ZERO, |ui| {
        let palette = theme::get(ui.ctx());
        let ink = *palette.get(chrome::TITLE_PLATE.ink);
        let widgets = &mut ui.visuals_mut().widgets;
        for look in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            look.fg_stroke.color = ink;
            look.bg_stroke = egui::Stroke::new(BLOCK_EDGE_PX, ink);
        }
        widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        widgets.hovered.weak_bg_fill = *palette.get(chrome::BAND.fill);
        add(ui)
    })
}

/// The panel's filter bar, across its sides, with the block edge's rule
/// under it.
pub(crate) fn filter_bar<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let reach = [PANEL_MARGIN_X_PX, 0.0, 0.0];
    let inner = plate(ui, chrome::FILTER_BAR, reach, CornerRadius::ZERO, add);
    let rect = ui.min_rect().expand2(egui::vec2(PANEL_MARGIN_X_PX, 0.0));
    rule(
        ui,
        rect.x_range(),
        ui.min_rect().bottom(),
        chrome::BLOCK_EDGE,
    );
    inner
}

/// The panel's footer plate, across its sides.
pub(crate) fn panel_footer<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let reach = [PANEL_MARGIN_X_PX, 0.0, 0.0];
    plate(ui, chrome::FOOTER, reach, CornerRadius::ZERO, add)
}

/// A footer that closes the panel: [`panel_footer`] reaching down across
/// the bottom margin too.
pub(crate) fn panel_foot<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let reach = [PANEL_MARGIN_X_PX, 0.0, PANEL_MARGIN_Y_PX];
    plate(ui, chrome::FOOTER, reach, CornerRadius::ZERO, add)
}

/// A [`block`]'s fixed head: a [`band`] that never folds.
pub(crate) fn block_head<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let top = BLOCK_RADIUS_PX - BLOCK_EDGE_PX;
    let rounding: egui::CornerRadius = egui::epaint::CornerRadiusF32 {
        nw: top,
        ne: top,
        sw: 0.0,
        se: 0.0,
    }
    .into();
    plate(ui, chrome::BAND, [0.0; 3], rounding, add)
}

/// A block's footer plate: the last thing in a [`band`]'s body, reaching
/// the block's edges and its rounded foot.
pub(crate) fn block_footer<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let foot = BLOCK_RADIUS_PX - BLOCK_EDGE_PX;
    let rounding: egui::CornerRadius = egui::epaint::CornerRadiusF32 {
        nw: 0.0,
        ne: 0.0,
        sw: foot,
        se: foot,
    }
    .into();
    let reach = [BLOCK_PAD_PX, 0.0, BLOCK_PAD_PX];
    plate(ui, chrome::FOOTER, reach, rounding, add)
}

/// A white block inside its edge, holding what `add` draws.
pub(crate) fn block<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let palette = theme::get(ui.ctx());
    crate::panel_chrome::stroke_inside(
        egui::Frame::NONE
            .fill(*palette.get(chrome::BLOCK.fill))
            .stroke(egui::Stroke::new(
                BLOCK_EDGE_PX,
                *palette.get(chrome::BLOCK_EDGE),
            ))
            .corner_radius(BLOCK_RADIUS_PX)
            .inner_margin(BLOCK_EDGE_PX),
    )
    .show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        add(ui)
    })
    .inner
}

/// A section's header band across the top of its [`block`]: the fold
/// triangle and `title` in the band's ink, `state` on its right in the
/// state ink, cut to the room left. The whole band answers the pointer (a
/// pointing hand, the hover fill); the body shows, padded, while `open`.
pub(crate) fn band<R>(
    ui: &mut egui::Ui,
    id: egui::Id,
    (title, state): (&str, &str),
    open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Response, Option<R>) {
    let palette = theme::get(ui.ctx());
    let mut fold =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, open);
    fold.set_open(open);
    let openness = fold.openness(ui.ctx());
    let ctx = ui.ctx().clone();
    let measure = FontMeasure(&ctx, &palette);
    let size = egui::vec2(
        ui.available_width(),
        band_scene::band_height(title, &measure),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let kind = egui::Role::DisclosureTriangle;
    response.widget_info(|| egui::WidgetInfo::labeled(kind, ui.is_enabled(), title));
    if ui.is_rect_visible(rect) {
        let shown = BandState {
            openness,
            hovered: response.hovered(),
            dark: palette.resolved.dark,
            icon_gap: ui.spacing().icon_spacing,
        };
        let bounds = scene_painter::bounds(rect);
        let prims = band_scene::band(bounds, (title, state), shown, &measure);
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
    let shown = fold.show_body_unindented(ui, |ui| {
        egui::Frame::NONE
            .inner_margin(BLOCK_PAD_PX)
            .show(ui, body)
            .inner
    });
    (response, shown.map(|shown| shown.inner))
}

/// A subgroup's caption: its name in capitals over a rule across the body.
pub(crate) fn caption(ui: &mut egui::Ui, name: &str) {
    ui.add_space(CAPTION_GAP_PX);
    let words = caption_words(ui, name);
    let shown = ui.add(egui::Label::new(words).selectable(false));
    rule(
        ui,
        ui.max_rect().x_range(),
        shown.rect.bottom(),
        chrome::CAPTION_RULE,
    );
}

/// A subgroup that still folds, its header worn as a [`caption`]: the fold
/// triangle in the caption's ink, the rule under the header line.
pub(crate) fn folding_caption<R>(
    ui: &mut egui::Ui,
    (name, salt): (&str, &str),
    default_open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    ui.add_space(CAPTION_GAP_PX);
    let shown = egui::CollapsingHeader::new(caption_words(ui, name))
        .id_salt(salt)
        .default_open(default_open)
        .icon(|ui, openness, response| {
            let centre = response.rect.center().into();
            let ink = chrome::CAPTION.ink.into();
            paint(ui, &[band_scene::fold_triangle(centre, openness, ink)]);
        })
        .show(ui, body);
    let header = shown.header_response.rect;
    rule(
        ui,
        ui.max_rect().x_range(),
        header.bottom(),
        chrome::CAPTION_RULE,
    );
    shown.body_returned
}

fn caption_words(ui: &egui::Ui, name: &str) -> egui::RichText {
    egui::RichText::new(chrome::caption_words(name))
        .size(CAPTION_SIZE)
        .extra_letter_spacing(CAPTION_TRACKING_PX)
        .color(*theme::get(ui.ctx()).get(chrome::CAPTION.ink))
}

fn rule(ui: &egui::Ui, across: egui::Rangef, y: f32, token: quantick_appearance::Token) {
    paint(ui, &[band_scene::rule([across.min, across.max], y, token)]);
}

fn paint(ui: &egui::Ui, prims: &[ScenePrim]) {
    let palette = theme::get(ui.ctx());
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, prims, &palette);
}
