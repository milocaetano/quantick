//! Paints a pane's chrome: the bars control and indicators button every pane
//! carries, the flow pane's band (the mark, a rule and the Trail and Tape keys on
//! the left; the status, the help and the gear on the right), its two side headers, and the
//! capsule docked in a header. What they say and what a press asks for are
//! `quantick_chart`'s call; this file holds the shapes and the pointer.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::{FontRole, scene::TextMeasure};
use quantick_chart::flow_band::{
    DOCKED_CAPSULE_HEIGHT_PX, DOCKED_SLOT_HEIGHT_PX, FRAME_PX, SIDE_GAP_PX, SIDE_PAD_RIGHT_PX,
    SideWidths, WINDOW_SELECTOR_HINT, docked_capsule_corner, docked_slot_origin, side_fit,
};
use quantick_chart::pane_header::layer_glyph::{self, GLYPH_BOX};
use quantick_chart::pane_header::{
    CAPSULE_HEIGHT_PX, Capsule, CapsuleItem, CapsuleSide, FlowHeaderState, GEAR_END_PX,
    GEAR_KEY_PX, GLYPH_SLOT_PX, GROUP_GAP_PX, HeaderControl, HeaderIntent, HeaderWidths,
    INDICATORS_LABEL, LayerToggle, PaneHeader, SEGMENT_GAP_PX, SEGMENT_GLYPH_PX, SEGMENT_HEIGHT_PX,
    SIZE_DRAG_HINT, SLOT_GAP_PX, SideSegment, flow_controls_px, flow_fit, mark_px, more_keys_px,
    sample_fraction, sample_value_text, section_layer, segment_px, side_word, side_words_px,
};
use quantick_engine::bar_selection::{BarInputAvailability, BarSelection};
use quantick_orderflow::LaneSide;
use quantick_ui_model::pane_header::{Intent, State, scene as header_scene};
use quantick_workspace::orderflow_panel::{PanelControl, PanelSection};
use smallvec::SmallVec;

use crate::chart_layers::shortcuts;
use crate::loading;
use crate::scene_painter::{self, FontMeasure, boxed, premultiplied};
use crate::theme;

#[cfg(test)]
pub(crate) use quantick_ui_model::pane_header::scene::{DOT_GLOW_HOVERED, KEY_PRESSED_OPACITY};

/// Padding inside the strip: clears the pane's edge and keeps the controls off
/// the rule below.
pub const CONTENT_PADDING: egui::Vec2 = egui::vec2(10.0, 2.0);
/// The spin inside the bars control during a recut.
const REBUILD_SPINNER_PX: f32 = 10.0;
/// The indicators button height.
const INDICATORS_HEIGHT: f32 = 22.0;
/// Status words opacity in the flow band's ink.
const STATUS_OPACITY: f32 = 0.75;
/// How wide a key's tooltip wraps its description.
const TIP_WIDTH_PX: f32 = 300.0;

/// What the header painted this frame, in reading order: the scene reads it,
/// so it lists a control only while a hand can reach it.
pub type PaintedControls = SmallVec<[(HeaderControl, egui::Rect); LayerToggle::ALL.len() + 8]>;

/// The rule closing the strip against the chart below it.
pub fn paint_rule(ui: &egui::Ui, strip: egui::Rect) {
    let palette = theme::get(ui.ctx());
    let prim = header_scene::rule(boxed(strip));
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
}

/// How wide the indicators button is, before it is laid out, with its word or
/// without it.
pub fn indicators_width(ui: &egui::Ui, words: bool) -> f32 {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    header_scene::indicators_width(words, &measure)
}

/// The indicators button with its left edge at `left`, centred on the strip;
/// answers whether it was clicked.
pub fn indicators_button(
    ui: &egui::Ui,
    left: f32,
    strip: egui::Rect,
    salt: u64,
    words: bool,
) -> bool {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    let size = egui::vec2(
        header_scene::indicators_width(words, &measure),
        palette.layout(INDICATORS_HEIGHT),
    );
    let center = egui::pos2(left + size.x / 2.0, strip.center().y);
    let rect = egui::Rect::from_center_size(center, size);
    let id = ui.scope_id().with(("pane_indicators", salt));
    let response = ui.interact(rect, id, egui::Sense::click());
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(indicators_id(salt), rect));
    let painter = ui.painter().with_clip_rect(strip.intersect(ui.clip_rect()));
    let prims = header_scene::indicators_button(boxed(rect), response.hovered(), words, &measure);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
    let clicked = response.clicked();
    if !words {
        response.on_hover_text(INDICATORS_LABEL);
    }
    clicked
}

/// The flow pane's band; answers what a press on it asked for.
pub fn draw_marked(
    ui: &mut egui::Ui,
    strip: egui::Rect,
    model: &State,
    salt: u64,
    painted: &mut PaintedControls,
) -> Option<Intent> {
    let header = model.header.as_ref()?;
    let row = model.snapshot.as_ref()?;
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    painted.clear();
    let backdrop = header_scene::flow_band_backdrop(boxed(strip));
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &backdrop, &palette);
    let inner = strip.shrink2(CONTENT_PADDING);
    let inner = inner.with_max_x(inner.right() - quantick_workspace::canvas::PANE_MENU_BUTTON_PX);
    let inner = inner.with_min_x((inner.left() + FRAME_PX).min(inner.right()));
    let keys = header_scene::band_keys(row.keys, &palette.resolved);
    let key_count = keys.clone().count();
    let more_px = more_keys_px(key_count);
    let bare_controls_px = row.flow.map_or(0.0, |_| flow_controls_px(key_count));
    let word_widths = [LaneSide::Trail, LaneSide::Tape].map(|side| {
        let word = row
            .flow
            .as_ref()
            .map_or(side_word(side), |state| SideSegment::of(side, state).word());
        measure.measure(word, FontRole::Body, header_scene::SEGMENT_WORD_SIZE)[0]
    });
    let side_words = row.flow.map_or(0.0, |_| side_words_px(word_widths));
    let mark = header
        .mark
        .map(|mark| (mark, header_scene::mark_size(mark, &measure)));
    let slot = row.slot.as_ref().map(|(text, job)| loading::Slot {
        job: *job,
        text: text.as_str(),
        glyph: loading::JOB_GLYPH,
    });
    let (chip_with_words, chip_dots) = row
        .chip
        .as_ref()
        .map_or((0.0, 0.0), |dots| loading::chip_widths(ui, dots));
    let slot_px = slot.as_ref().map_or(0.0, |s| loading::slot_width(ui, s));
    let mark_text_px = mark.map_or(0.0, |(_, size)| size[0]);
    let fit = flow_fit(&HeaderWidths {
        strip: inner.width(),
        mark: mark_px(mark_text_px),
        controls: bare_controls_px,
        side_words,
        slot: slot_px,
        chip_with_words,
        chip_dots,
        market_held: row.flow.is_some_and(|state| state.market_held),
    });
    let chip_px = match (fit.chip, fit.chip_words) {
        (true, true) => chip_with_words + GROUP_GAP_PX,
        (true, false) => chip_dots + GROUP_GAP_PX,
        _ => 0.0,
    };
    let mut left = inner.left();
    if let Some((mark_word, size)) = mark.filter(|_| fit.mark) {
        let prims = header_scene::mark_prims(left, inner.center().y, mark_word, size);
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        left += mark_px(size[0]) + GROUP_GAP_PX;
    }
    let chip_right = inner.right() - row.flow.map_or(0.0, |_| GEAR_END_PX + more_px);
    if let Some(dots) = row.chip.as_ref().filter(|_| fit.chip) {
        let ink = palette.flow_ink();
        loading::draw_chip(ui, chip_right, strip, dots, fit.chip_words, ink);
    }
    if let Some(slot) = slot.as_ref().filter(|_| fit.slot) {
        let ink = palette.flow_ink().gamma_multiply(STATUS_OPACITY);
        loading::draw_slot(ui, chip_right - chip_px, strip, slot, Some(ink));
    }
    let mut intent = None;
    if row.flow.is_some()
        && let Some(segments) = model.segments
    {
        let band = clipped_child(ui, inner, strip, ("pane_header_band", salt));
        let words = fit.side_words.then_some(word_widths);
        let room = inner.with_min_x(left);
        side_control(&band, room, salt, segments, words, painted, &mut intent);
        let height = palette.layout(SEGMENT_HEIGHT_PX);
        let mut key_left = inner.right() - more_px - GEAR_KEY_PX;
        for key in keys {
            let rect = key_rect(key_left, GEAR_KEY_PX, inner, height);
            key_left = rect.right() + SEGMENT_GAP_PX;
            bare_key(&band, rect, salt, key, painted, &mut intent);
        }
    }
    intent
}

/// The pane's bars control and what it reads; the row's first header carries it.
pub struct BarsPart<'a> {
    pub header: &'a PaneHeader,
    pub selection: &'a mut BarSelection,
    pub inputs: BarInputAvailability,
    /// The bars are being rebuilt: the bars control says so, and nothing else.
    pub rebuilding: bool,
}

/// What one side header draws; an absent part is `None`.
pub struct SideHeader<'a> {
    pub which: CapsuleSide,
    pub salt: u64,
    pub pad_left: f32,
    pub plate: bool,
    /// What the plate's tooltip says, worked out only while it is hovered.
    pub clock: &'a dyn Fn() -> String,
    pub bars: Option<BarsPart<'a>>,
    pub window: Option<&'a FlowHeaderState>,
    pub capsule: Option<Capsule>,
}

/// One side header, left to right: plate, the pane's bars and indicators (the
/// trail's) or the window selector (the tape's), and the capsule docked at the far
/// end, each while it fits. Answers whether the indicators button was clicked.
pub fn draw_side_header(
    ui: &mut egui::Ui,
    side: egui::Rect,
    header: SideHeader<'_>,
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
    model: &State,
) -> bool {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    let salt = header.salt;
    let plate_text = header
        .plate
        .then(|| header_scene::plate_text_size(header.which, &measure));
    let plate_w = plate_text.map_or(0.0, |[w, _]| w + 2.0 * header_scene::PLATE_PADDING[0]);
    let words = model
        .window_label
        .as_deref()
        .filter(|_| header.window.is_some());
    let dark = palette.resolved.dark;
    let window_w = words.map_or(0.0, |words| {
        let [w, _] = header_scene::caret_size(words, icons::CARET_DOWN, dark, &measure);
        w + 2.0 * header_scene::WINDOW_PADDING_X
    });
    let has_bars = header.bars.is_some();
    // A flow side's indicators button is its icon alone; its name is the hover's.
    let worded = header.which == CapsuleSide::Time;
    let indicators = |words| f32::from(u8::from(has_bars)) * indicators_width(ui, words && worded);
    let fit = side_fit(&SideWidths {
        side: side.width(),
        pad_left: header.pad_left,
        plate: plate_w,
        bars: header.bars.as_ref().map_or(0.0, |bars| {
            let [w, _] =
                header_scene::caret_size(&bars.header.bars_text, icons::CARET_DOWN, dark, &measure);
            w + 2.0 * ui.spacing().button_padding.x
        }),
        indicators_with_words: indicators(true),
        indicators_icon: indicators(false),
        window: window_w,
        capsule: header.capsule.map_or(0.0, |capsule| capsule.width_px()),
    });
    let mut left = side.left() + header.pad_left;
    if let Some(plate_size) = plate_text.filter(|_| fit.plate) {
        let response = side_plate(ui, left, side, salt, plate_size, header.which);
        response.on_hover_ui(|ui| _ = ui.label((header.clock)()));
        left += plate_w + SIDE_GAP_PX;
    }
    let capsule = header.capsule.filter(|_| fit.capsule);
    let window = words.filter(|_| fit.window);
    let end =
        side.right() - SIDE_PAD_RIGHT_PX - capsule.map_or(0.0, |c| c.width_px() + SIDE_GAP_PX);
    let mut clicked = false;
    if let Some(bars) = header.bars {
        let words = fit.indicators_words && worded;
        let button_px = indicators(words);
        let limit = (end - button_px).max(left);
        let room = egui::Rect::from_x_y_ranges(left..=limit, side.y_range());
        let mut content = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("pane_header", salt))
                .max_rect(room)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        content.set_clip_rect(room.intersect(ui.clip_rect()));
        content.spacing_mut().item_spacing.x = 0.0;
        bars_control(
            &mut content,
            bars.header,
            salt,
            bars.selection,
            bars.inputs,
            bars.rebuilding,
        );
        let button_left = (content.cursor().left() + SIDE_GAP_PX).min(limit);
        clicked = indicators_button(ui, button_left, side, salt, words);
    }
    if let Some(words) = window {
        let size = egui::vec2(window_w, palette.layout(INDICATORS_HEIGHT));
        let center = egui::pos2(left + size.x / 2.0, side.center().y);
        let rect = egui::Rect::from_center_size(center, size);
        window_selector(ui, rect, salt, model, words, painted, intent);
    }
    if let Some(capsule) = capsule {
        draw_docked_capsule(
            ui,
            &capsule,
            side,
            (header.which, salt),
            painted,
            intent,
            model,
        );
    }
    clicked
}

/// The plate at `left`, centred on the side; hover only, so it takes no press.
fn side_plate(
    ui: &egui::Ui,
    left: f32,
    side: egui::Rect,
    salt: u64,
    text_size: [f32; 2],
    which: CapsuleSide,
) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let pad = header_scene::PLATE_PADDING;
    let size = egui::vec2(text_size[0] + 2.0 * pad[0], text_size[1] + 2.0 * pad[1]);
    let center = egui::pos2(left + size.x / 2.0, side.center().y);
    let rect = egui::Rect::from_center_size(center, size);
    let prims = header_scene::side_plate(boxed(rect), which);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    let id = ui.scope_id().with(("flow_side_plate", salt, which as u8));
    ui.interact(rect, id, egui::Sense::hover())
}

/// The window as words with a caret; a click opens the list the tape's menu offers.
fn window_selector(
    ui: &egui::Ui,
    rect: egui::Rect,
    salt: u64,
    state: &State,
    words: &str,
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
) {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    let id = ui.scope_id().with(("flow_tape_window", salt));
    let response = ui.interact(rect, id, egui::Sense::click());
    let popup = egui::Id::unique(("flow_tape_window_list", salt));
    let prims = header_scene::window_selector(
        boxed(rect),
        response.hovered(),
        words,
        icons::CARET_DOWN,
        palette.resolved.dark,
        &measure,
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    record(ui, HeaderControl::TapeWindow, rect, painted);
    let response = response.on_hover_text(WINDOW_SELECTOR_HINT);
    if response.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup);
    }
    // egui holds one popup open at a time: note it was drawn while it is this one.
    if egui::Popup::is_id_open(ui.ctx(), popup) {
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx()
            .data_mut(|data| data.insert_temp(seen_id(), (popup, pass)));
    }
    crate::popup::below_widget(ui, popup, &response, |ui| {
        ui.set_min_width(rect.width().max(120.0));
        for (index, option) in state.window_options.iter().enumerate() {
            if ui
                .selectable_label(option.selected, &option.label)
                .clicked()
            {
                *intent = Some(Intent::WindowPick(index));
                egui::Popup::close_all(ui.ctx());
            }
        }
    });
}

/// Where a window selector whose list is open notes that list and the pass it drew in.
fn seen_id() -> egui::Id {
    egui::Id::unique("flow_tape_window_seen")
}

/// Close the window list when its selector was not drawn this pass, whatever hid
/// it: a closed side, a collapsed or hidden flow pane, another tab. egui would hold
/// it open, and every "a popup is open" check with it. Call after the selector's
/// chance to draw.
pub fn close_unseen_window_list(ctx: &egui::Context) {
    let seen = ctx.data(|data| data.get_temp::<(egui::Id, u64)>(seen_id()));
    let pass = ctx.cumulative_pass_nr();
    if let Some((popup, _)) = seen.filter(|(_, at)| *at != pass) {
        egui::Popup::close_id(ctx, popup);
    }
}

/// A capsule at a header's far end, `header` spanning the header: fixed in the
/// row, so it neither fades nor lifts. The chart's divider keeps its own grab band
/// clear of it. Its icons stand bare on the header, with no case behind them.
/// Answers where it stands; `None` in a header too short to hold it.
pub fn draw_docked_capsule(
    ui: &mut egui::Ui,
    capsule: &Capsule,
    header: egui::Rect,
    (which, salt): (CapsuleSide, u64),
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
    model: &State,
) -> Option<egui::Rect> {
    let width = capsule.width_px();
    let corner = docked_capsule_corner(header.right(), header.top(), header.bottom(), width)?;
    let rect = egui::Rect::from_min_size(
        egui::pos2(corner.0, corner.1),
        egui::vec2(width, DOCKED_CAPSULE_HEIGHT_PX),
    );
    let ui = clipped_child(ui, rect, rect, ("pane_docked_capsule", salt, which as u8));
    let origin = docked_slot_origin(corner);
    capsule_slots(&ui, capsule, origin, salt, painted, intent, model);
    Some(rect)
}

/// A bare key at the flow band's right end, drawn and named by the scene: a
/// click sends its press, and a right click on the gear lists the sections.
fn bare_key(
    ui: &egui::Ui,
    rect: egui::Rect,
    salt: u64,
    (key, on): (&header_scene::BandKey, bool),
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
) {
    let palette = theme::get(ui.ctx());
    let id = ui.scope_id().with(("pane_band_key", key.name, salt));
    let response = ui.interact(rect, id, egui::Sense::click());
    let pressed = key.sunk(on) || response.is_pointer_button_down_on();
    let font_scale = palette.body_font(SEGMENT_GLYPH_PX).size / SEGMENT_GLYPH_PX;
    let prims = key.prims(on, boxed(rect), pressed, response.hovered(), font_scale);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    record(ui, HeaderControl::Settings(key.control), rect, painted);
    if response.clicked() {
        *intent = Some(Intent::Request(key.click(on)));
    }
    let gear = key.control == PanelControl::Gear;
    let shortcut = gear.then_some(shortcuts::ORDERFLOW_SETTINGS_SHORTCUT);
    let response = response.on_hover_ui(|ui| {
        ui.label(with_key(ui.ctx(), key.name, shortcut));
    });
    if gear {
        crate::menus::context_menu(&response, |ui| {
            for section in PanelSection::ALL {
                if ui.button(section.title()).clicked() {
                    *intent = Some(Intent::Request(HeaderIntent::OpenLayerSettings(
                        section_layer(section),
                    )));
                    ui.close();
                }
            }
        });
    }
}

/// A child ui over `rect` whose paint stays inside `clip`, so what it draws is
/// told from the chart below by its clip.
fn clipped_child(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    clip: egui::Rect,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> egui::Ui {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(salt).max_rect(rect));
    child.set_clip_rect(clip.intersect(ui.clip_rect()));
    child
}

/// The tape's seam ([`quantick_chart::market_fold::seam_scene`]), clipped to its side.
pub fn draw_tape_seam(
    ui: &egui::Ui,
    side: egui::Rect,
    x: f32,
    link: Option<quantick_chart::connection_state::Link>,
    lines: [Option<&str>; 2],
) {
    let palette = theme::get(ui.ctx());
    let bounds = [side.left(), side.top(), side.right(), side.bottom()];
    let measure = FontMeasure(ui.ctx(), &palette);
    let prims = quantick_chart::market_fold::seam_scene(x, bounds, link, lines, &measure);
    let painter = ui.painter().with_clip_rect(side);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
}

/// A capsule's slots, left to right from `origin`.
fn capsule_slots(
    ui: &egui::Ui,
    capsule: &Capsule,
    origin: (f32, f32),
    salt: u64,
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
    model: &State,
) {
    use quantick_chart::pane_header::{SAMPLE_SLOT_PX, SampleDot};
    let (mut x, y) = origin;
    for item in capsule.items() {
        let size = egui::vec2(GLYPH_SLOT_PX, DOCKED_SLOT_HEIGHT_PX);
        let slot = egui::Rect::from_min_size(egui::pos2(x, y), size);
        layer_glyph(ui, slot, salt, item, painted, (intent, model));
        x = slot.right() + SLOT_GAP_PX;
        let Some(dot) = item.dot else { continue };
        let size = egui::vec2(SAMPLE_SLOT_PX, DOCKED_SLOT_HEIGHT_PX);
        let slot = egui::Rect::from_min_size(egui::pos2(x, y), size);
        match dot {
            SampleDot::At(which, scale) => {
                sample(ui, slot, salt, (which, scale), painted, (intent, model));
            }
            SampleDot::Off => {
                let prim = header_scene::sample_off([slot.center().x, slot.center().y]);
                let palette = theme::get(ui.ctx());
                scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
            }
        }
        x = slot.right() + SLOT_GAP_PX;
    }
}

/// One sample bubble at its current size: drag up to grow, double click for
/// `1x`, the value on show only while dragging.
fn sample(
    ui: &egui::Ui,
    rect: egui::Rect,
    salt: u64,
    (which, scale): (quantick_chart::pane_header::BubbleSample, f32),
    painted: &mut PaintedControls,
    (intent, model): (&mut Option<Intent>, &State),
) {
    use quantick_chart::pane_header::SAMPLE_RESET_SCALE;
    let palette = theme::get(ui.ctx());
    let id = ui
        .scope_id()
        .with(("pane_header_sample", salt, which as u8));
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    let mut shown = scale;
    let mut up_px = 0.0;
    if response.dragged() {
        up_px = ui.input(|input| {
            let pointer = &input.pointer;
            let ends = pointer.press_origin().zip(pointer.latest_pos());
            ends.map_or(0.0, |(from, now)| from.y - now.y)
        });
        shown = model.sample_scale(which, scale, up_px, (response.drag_started(), false));
        paint_value(ui, id, rect, shown);
    }
    if response.double_clicked() {
        shown = SAMPLE_RESET_SCALE;
    }
    if response.drag_started()
        || response.dragged()
        || response.double_clicked()
        || response.drag_stopped()
    {
        *intent = Some(Intent::SampleGesture {
            sample: which,
            scale,
            started: response.drag_started(),
            dragged: response.dragged(),
            up_px,
            reset: response.double_clicked(),
            catch: false,
            ended: response.drag_stopped(),
        });
    }
    let prim = header_scene::sample_dot([rect.center().x, rect.center().y], shown);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
    record(ui, HeaderControl::Sample(which), rect, painted);
    response.on_hover_text(which.name());
}

/// The size's value, floating just below its glyph so nothing shifts.
fn paint_value(ui: &egui::Ui, id: egui::Id, rect: egui::Rect, scale: f32) {
    let palette = theme::get(ui.ctx());
    let painter = ui
        .ctx()
        .layer_painter(egui::LayerId::new(egui::Order::Tooltip, id));
    let measure = FontMeasure(ui.ctx(), &palette);
    let text = sample_value_text(scale);
    let prims = header_scene::sample_value(
        boxed(rect),
        palette.layout(CAPSULE_HEIGHT_PX),
        &text,
        &measure,
    );
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
}

/// One layer's borderless toggle in `rect`: its shape, lit, or outlined and
/// slashed. Left click switches, right click opens what configures it: looking
/// is not enabling. A bubbles glyph with a size also takes a drag: up grows the
/// bubbles, the value on show only while dragging.
pub fn layer_glyph(
    ui: &egui::Ui,
    rect: egui::Rect,
    salt: u64,
    CapsuleItem { glyph, sample, .. }: CapsuleItem,
    painted: &mut PaintedControls,
    (intent, model): (&mut Option<Intent>, &State),
) {
    let palette = theme::get(ui.ctx());
    let id = ui
        .scope_id()
        .with(("pane_layer_glyph", salt, glyph.toggle as u8));
    let sense = sample.map_or_else(egui::Sense::click, |_| egui::Sense::click_and_drag());
    let response = ui.interact(rect, id, sense);
    if response.clicked() || response.secondary_clicked() {
        *intent = Some(Intent::Layer {
            glyph,
            secondary: response.secondary_clicked(),
        });
    }
    let mut size = sample.map(|(_, scale)| scale);
    let dragged = response.dragged_by(egui::PointerButton::Primary);
    if let Some((which, scale)) = sample
        && (dragged || response.drag_stopped())
    {
        let up_px = ui.input(|input| {
            let pointer = &input.pointer;
            let ends = pointer.press_origin().zip(pointer.latest_pos());
            ends.map_or(0.0, |(from, now)| from.y - now.y)
        });
        let started = response.drag_started();
        if dragged {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            let shown = model.sample_scale(which, scale, up_px, (started, true));
            paint_value(ui, id, rect, shown);
            size = Some(shown);
        }
        *intent = Some(Intent::SampleGesture {
            sample: which,
            scale,
            started,
            dragged,
            up_px,
            reset: false,
            catch: true,
            ended: response.drag_stopped(),
        });
    }
    if response.hovered() {
        let prim = header_scene::layer_hover(boxed(rect));
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &[prim], &palette);
    }
    let corner = rect.center() - egui::Vec2::splat(GLYPH_BOX / 2.0);
    let prims = layer_glyph::prims(glyph.toggle, glyph.ink(), size.map(sample_fraction));
    scene_painter::paint(ui.painter(), corner, &prims, &palette);
    record(ui, HeaderControl::Layer(glyph.toggle), rect, painted);
    response.on_hover_ui(|ui| {
        let key = shortcuts::binding(glyph.toggle.layer());
        ui.label(with_key(ui.ctx(), glyph.toggle.name(), key));
        if sample.is_some() {
            ui.weak(SIZE_DRAG_HINT);
        }
    });
}

/// A key `width` wide from `left`, centred on `line`'s height.
fn key_rect(left: f32, width: f32, line: egui::Rect, height: f32) -> egui::Rect {
    let min = egui::pos2(left, line.center().y - height / 2.0);
    egui::Rect::from_min_size(min, egui::vec2(width, height))
}

/// The Trail and Tape keys from `room`'s left edge, a few points apart, in no
/// frame and with no body. `words` holds their widths while the line has room.
fn side_control(
    ui: &egui::Ui,
    room: egui::Rect,
    salt: u64,
    segments: [SideSegment; 2],
    words: Option<[f32; 2]>,
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
) {
    let palette = theme::get(ui.ctx());
    let mut left = room.left();
    for (at, segment) in segments.into_iter().enumerate() {
        let rect = key_rect(
            left,
            segment_px(words.map(|words| words[at])),
            room,
            palette.layout(SEGMENT_HEIGHT_PX),
        );
        side_segment(ui, rect, salt, segment, words.is_some(), painted, intent);
        left = rect.right() + SEGMENT_GAP_PX;
    }
}

/// One key on the band: a dot and its word, with no body. A lit dot glows. A
/// refusing key takes the click and does nothing; its tooltip says why.
fn side_segment(
    ui: &egui::Ui,
    rect: egui::Rect,
    salt: u64,
    segment: SideSegment,
    words: bool,
    painted: &mut PaintedControls,
    intent: &mut Option<Intent>,
) {
    let palette = theme::get(ui.ctx());
    let id = ui.scope_id().with(("side", salt, segment.side as u8));
    let response = ui.interact(rect, id, egui::Sense::click());
    if response.clicked() {
        *intent = Some(Intent::Side(segment.side));
    }
    let (hovered, pressed) = (response.hovered(), response.is_pointer_button_down_on());
    let dim = if pressed {
        header_scene::KEY_PRESSED_OPACITY
    } else {
        1.0
    };
    let warn_ink = premultiplied(theme::bookmap(ui.ctx()).warn().gamma_multiply(dim)).into();
    let prims = header_scene::side_segment(boxed(rect), segment, words, hovered, pressed, warn_ink);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    record(ui, HeaderControl::Side(segment.side), rect, painted);
    response.on_hover_ui(|ui| side_tip(ui, segment));
}

/// A key's tooltip: its name with the shortcut at the right, what its side
/// shows, then why it refuses, if it does.
fn side_tip(ui: &mut egui::Ui, segment: SideSegment) {
    ui.set_max_width(TIP_WIDTH_PX);
    let key = ui
        .ctx()
        .format_shortcut(&shortcuts::side_shortcut(segment.side));
    ui.horizontal(|ui| {
        ui.strong(segment.word());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.weak(key)
        });
    });
    ui.label(segment.description());
    if let Some(note) = segment.note() {
        ui.label(note);
    }
}

pub(crate) fn record(
    ui: &egui::Ui,
    control: HeaderControl,
    rect: egui::Rect,
    painted: &mut PaintedControls,
) {
    // A control the strip clipped, even in part, is not listed: a hand or a
    // script aiming at the middle of its rect could miss it.
    if ui.is_visible() && ui.clip_rect().contains_rect(rect) {
        painted.push((control, rect));
    }
}

fn with_key(ctx: &egui::Context, name: &str, key: Option<egui::KeyboardShortcut>) -> String {
    key.map_or_else(
        || name.to_owned(),
        |key| format!("{name} ({})", ctx.format_shortcut(&key)),
    )
}

/// The bars as words with a faint caret; a click opens this pane's bars menu.
pub fn bars_control(
    ui: &mut egui::Ui,
    header: &PaneHeader,
    salt: u64,
    selection: &mut BarSelection,
    inputs: BarInputAvailability,
    rebuilding: bool,
) {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    let dark = palette.resolved.dark;
    let [w, h] = header_scene::caret_size(&header.bars_text, icons::CARET_DOWN, dark, &measure);
    let padding = ui.spacing().button_padding;
    let (rect, control) = ui.allocate_exact_size(
        egui::vec2(w + 2.0 * padding.x, h + 2.0 * padding.y),
        egui::Sense::click(),
    );
    let prims = header_scene::bars_control(
        boxed(rect),
        [padding.x, padding.y],
        control.hovered(),
        rebuilding,
        &header.bars_text,
        icons::CARET_DOWN,
        dark,
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    if rebuilding {
        // The one place a recut spins: the control the hand just changed, its
        // words dimmed under the spin.
        ui.put(
            egui::Rect::from_center_size(
                egui::pos2(rect.right() - REBUILD_SPINNER_PX / 2.0, rect.center().y),
                egui::Vec2::splat(REBUILD_SPINNER_PX),
            ),
            egui::Spinner::new()
                .size(REBUILD_SPINNER_PX)
                .color(palette.loading_meta()),
        );
    }
    let control = control.on_hover_text("Change this chart's bars");
    let popup = menu_id(salt);
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(popup, control.rect));
    if control.clicked() {
        egui::Popup::toggle_id(ui.ctx(), popup);
    }
    crate::popup::below_widget(ui, popup, &control, |ui| {
        ui.set_min_width(control.rect.width().max(120.0));
        crate::toolbar::bar_parameters::draw_kinds(ui, selection, inputs);
        ui.separator();
        ui.horizontal(|ui| crate::toolbar::bar_parameters::draw(ui, selection, inputs));
    });
}

/// The popup id of the bars menu of the pane keyed by `salt`.
pub(crate) fn menu_id(salt: u64) -> egui::Id {
    egui::Id::unique(("pane_bars_menu", salt))
}

/// Where the tests read back the indicators button of the pane keyed by `salt`.
#[cfg(test)]
pub(crate) fn indicators_id(salt: u64) -> egui::Id {
    egui::Id::unique(("pane_indicators_rect", salt))
}

/// UI mechanics for the catalog's pane-scoped header model.
#[derive(Default)]
pub(crate) struct View {
    pub salt: u64,
    pub painted: PaintedControls,
}
impl crate::surfaces::View<quantick_ui_model::pane_header::Model> for View {
    fn id(&self) -> &'static str {
        "pane-header"
    }
    fn paint(
        &mut self,
        state: &quantick_ui_model::pane_header::State,
        target: &mut crate::surfaces::ViewContext<'_>,
        _: Option<&crate::surfaces::SurfaceEnv<'_>>,
    ) -> Option<quantick_ui_model::pane_header::Intent> {
        let ui = target.ui.as_deref_mut()?;
        draw_marked(ui, ui.max_rect(), state, self.salt, &mut self.painted)
    }
}
pub(crate) fn effects(
    effects: quantick_ui_model::pane_header::Effects,
) -> crate::surfaces::SurfaceResponse {
    if effects.request.is_none() {
        return crate::surfaces::SurfaceResponse::default();
    }
    crate::surfaces::SurfaceResponse {
        model_effects: vec![crate::surfaces::HostEffect::PaneHeader(effects)],
    }
}

/// Paint the header in `scope` and run what it asked through its model.
pub(crate) fn draw(
    surfaces: &mut crate::surfaces::Surfaces,
    scope: u64,
    target: &mut crate::surfaces::ViewContext<'_>,
) -> quantick_ui_model::pane_header::Effects {
    let (state, view) = surfaces.pane_header.scoped(scope);
    let intent = crate::surfaces::View::paint(view, state, target, None);
    resolve(surfaces, scope, intent)
}

/// Run a header intent through the pane's model, its effects kept typed.
pub(crate) fn resolve(
    surfaces: &mut crate::surfaces::Surfaces,
    scope: u64,
    intent: Option<Intent>,
) -> quantick_ui_model::pane_header::Effects {
    use quantick_ui_model::Model as _;
    let state = surfaces.pane_header.scoped(scope).0;
    intent.map_or_else(Default::default, |intent| {
        quantick_ui_model::pane_header::Model::update(state, intent)
    })
}
