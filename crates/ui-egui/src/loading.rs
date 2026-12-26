//! Paints what [`quantick_chart::connection_state`] decides, as the paint
//! lists [`quantick_chart::loading_scene`] lays out: the overlay over empty
//! panes, the header's chip and slot, and the small spinner embedded in
//! windows. This keeps the layer under a menu, the hover, the press and the
//! motion clock. All of it grey; none of it above a menu.

use std::sync::OnceLock;

use eframe::egui;
use quantick_chart::connection_state::{ATTEMPT_DOT_MS, Dot, DotLook, OverlayWords};
pub use quantick_chart::loading::LoadingTask;
pub use quantick_chart::loading_scene::Slot;
use quantick_chart::loading_scene::{self as scene, ChipLook};
use quantick_chart::logo_shatter::{LogoRun, symbol_seed};

use crate::scene_painter::{self, FontMeasure, flow_rect, premultiplied};

/// `menu > tooltip > loading-slot, overlay > chart`; keep the chart below this
/// layer, and suppress chip tooltips while a popup is open ([`dot_hover`]).
/// egui 0.38 dropped the panel-resize order this sat in; its own background
/// layer, created after the chart's, still paints above it.
const LOADING_ORDER: egui::Order = egui::Order::Background;

/// The inline spinner's diameter, in pixels.
const SPINNER_SIZE: f32 = 14.0;

/// The glyph a slot shows while a job runs.
pub const JOB_GLYPH: &str = egui_phosphor::regular::ARROW_CLOCKWISE;

/// One chip pulse, in seconds; how often it asks for a frame while pulsing.
const PULSE_PERIOD_S: f64 = 2.4;
const PULSE_REPAINT: std::time::Duration = std::time::Duration::from_millis(50);
/// How often the shattering logo asks for a frame.
const LOGO_REPAINT: std::time::Duration = std::time::Duration::from_millis(16);
const DOT_REPAINT: std::time::Duration = std::time::Duration::from_millis(ATTEMPT_DOT_MS as u64);

/// A spinner + `label…` pair of widgets in the caller's layout.
pub fn inline(ui: &mut egui::Ui, label: &str) {
    let palette = crate::theme::get(ui.ctx());
    ui.add(
        egui::Spinner::new()
            .size(SPINNER_SIZE)
            .color(palette.loading_meta()),
    );
    ui.label(egui::RichText::new(format!("{label}…")).color(palette.loading_title()));
}

/// Windows client-area animation preference or the harness hook, read once.
#[must_use]
pub fn reduced_motion() -> bool {
    static READ: OnceLock<bool> = OnceLock::new();
    *READ.get_or_init(|| hooked_reduced_motion() || quantick_platform::system_reduced_motion())
}

#[cfg(any(feature = "harness", test))]
fn hooked_reduced_motion() -> bool {
    quantick_feed::hooks::captured::var("QUANTICK_REDUCED_MOTION").as_deref() == Some("1")
}

#[cfg(not(any(feature = "harness", test)))]
fn hooked_reduced_motion() -> bool {
    false
}

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// `=1`: **reduced motion**: the overlay's mark and every pulse stand still, as with Windows
    /// client-area animation off. Read once at startup
    "QUANTICK_REDUCED_MOTION",
    /// `=<seconds>`: one press on **Reconnect**, that long after launch: the attempt state after a
    /// real stall
    "QUANTICK_FEED_PRESS_AT"
];

/// Whether `QUANTICK_FEED_PRESS_AT=<seconds>` is due: the press on Reconnect a
/// capture has no pointer for, once per run.
#[cfg(feature = "harness")]
pub fn reconnect_press_due(now_ms: i64) -> bool {
    static START: OnceLock<i64> = OnceLock::new();
    static PRESSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let start = *START.get_or_init(|| now_ms);
    let due = quantick_feed::hooks::captured::var("QUANTICK_FEED_PRESS_AT")
        .and_then(|seconds| seconds.parse::<i64>().ok())
        .is_some_and(|seconds| now_ms.saturating_sub(start) >= seconds * 1_000);
    due && !PRESSED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// The plate-less logo's alpha and side, decoded once; empty if it fails.
fn logo_alpha() -> &'static (Vec<u8>, usize) {
    static ALPHA: OnceLock<(Vec<u8>, usize)> = OnceLock::new();
    ALPHA
        .get_or_init(|| decode_alpha(include_bytes!("../assets/logo-mark.png")).unwrap_or_default())
}

/// The alpha channel of a square PNG, decoded to RGBA, and its side.
fn decode_alpha(bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    let icon = eframe::icon_data::from_png_bytes(bytes).ok()?;
    if icon.width != icon.height {
        return None;
    }
    let alpha = icon.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[3]);
    Some((alpha.collect(), icon.width as usize))
}

/// The tab's logo run as one scene prim, asking for a frame only when it next changes.
fn logo_prim(
    ctx: &egui::Context,
    rect: egui::Rect,
    symbol: &str,
    now: i64,
    tab: u64,
) -> quantick_appearance::scene::ScenePrim {
    let palette = crate::theme::get(ctx);
    let ((alpha, side), still) = (logo_alpha(), reduced_motion());
    let (pass, size) = (ctx.cumulative_pass_nr(), rect.size().into());
    let (mesh, next) = ctx.data_mut(|data| {
        let run =
            data.get_temp_mut_or_default::<LogoRun>(egui::Id::unique(("connection_logo", tab)));
        let (poses, next) = run.frame(size, symbol_seed(symbol), (alpha, *side), now, pass, still);
        let origin = rect.min.into();
        let mesh = quantick_chart::logo_shatter::mesh(poses, origin, &palette.loading_logo);
        (mesh, next)
    });
    if let Some(next) = next {
        ctx.request_repaint_after(LOGO_REPAINT.max(std::time::Duration::from_secs_f64(next)));
    }
    quantick_appearance::scene::ScenePrim::Mesh(mesh)
}

/// The overlay laid out in the surface palette this frame.
fn lay_out_overlay(
    ctx: &egui::Context,
    rect: egui::Rect,
    symbol: &str,
    words: &OverlayWords,
    control: Option<&str>,
) -> scene::Overlay {
    let palette = crate::theme::get(ctx);
    let measure = FontMeasure(ctx, &palette);
    let (rect, words) = (flow_rect(rect), (symbol, words));
    scene::overlay(rect, words, control, &palette.resolved, &measure)
}

/// A clipped control is omitted; the status bar then offers it instead.
pub fn reconnect_fits(
    ctx: &egui::Context,
    rect: egui::Rect,
    symbol: &str,
    words: &OverlayWords,
    label: &str,
) -> bool {
    lay_out_overlay(ctx, rect, symbol, words, Some(label)).control_fits(flow_rect(rect))
}

/// Paint the words straight on the surface, then the logo, so its flying cells
/// cross over them; only the returned reconnect rect takes input.
pub fn draw_overlay(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    symbol: &str,
    words: &OverlayWords,
    label: &str,
    (now_ms, tab): (i64, u64),
) -> (Option<egui::Rect>, bool) {
    let ctx = ui.ctx().clone();
    let palette = crate::theme::get(&ctx);
    let layer = egui::LayerId::new(LOADING_ORDER, egui::Id::unique("connection_overlay"));
    let painter = ctx.layer_painter(layer).with_clip_rect(rect);
    let fits = words.reconnect && reconnect_fits(&ctx, rect, symbol, words, label);
    let overlay = lay_out_overlay(&ctx, rect, symbol, words, fits.then_some(label));
    let answer = overlay.control.as_ref().map(|control| {
        let hit = egui::Rect::from_min_max(
            egui::pos2(control.hit.left, control.hit.top),
            egui::pos2(control.hit.right, control.hit.bottom),
        );
        let id = ui.scope_id().with("overlay_reconnect");
        let response = ui.interact(hit, id, egui::Sense::click());
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        (hit, response.hovered(), response.clicked())
    });
    let lit = answer.is_some_and(|(_, lit, _)| lit);
    let mut prims = overlay.prims(lit, &palette.resolved);
    prims.push(logo_prim(&ctx, rect, symbol, now_ms, tab));
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
    answer.map_or((None, false), |(hit, _, clicked)| (Some(hit), clicked))
}

/// The width of the chip with its words, and with its dots alone.
pub fn chip_widths(ui: &egui::Ui, dots: &[Dot; 3]) -> (f32, f32) {
    let palette = crate::theme::get(ui.ctx());
    scene::chip_widths(dots, &FontMeasure(ui.ctx(), &palette))
}

/// The chip, with its right edge at `right`, graded off `ink`, the surface's
/// own: on the order-flow band that is the band's light ink. Each dot answers
/// its own hover.
pub fn draw_chip(
    ui: &egui::Ui,
    right: f32,
    strip: egui::Rect,
    dots: &[Dot; 3],
    words: bool,
    ink: egui::Color32,
) {
    let palette = crate::theme::get(ui.ctx());
    // Only an attempt moves, and only it asks for the next frame.
    let pulsing = dots.iter().any(|dot| dot.look == DotLook::Pulsing);
    let look = ChipLook {
        ink: premultiplied(ink),
        words,
        pulse: if pulsing { pulse(ui.ctx()) } else { 1.0 },
    };
    let measure = FontMeasure(ui.ctx(), &palette);
    let (prims, areas) = scene::chip(right, flow_rect(strip), dots, look, &measure);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    for (index, (dot, area)) in dots.iter().zip(areas).enumerate() {
        let area = egui::Rect::from_min_max(
            egui::pos2(area.left, area.top),
            egui::pos2(area.right, area.bottom),
        );
        dot_hover(ui, area, index, dot);
    }
}

/// The dot's hover, standing down under an open menu: egui ranks tooltips above
/// popups, and a word about the feed must not cover the menu the hand is on.
fn dot_hover(ui: &egui::Ui, area: egui::Rect, index: usize, dot: &Dot) {
    let response = ui.interact(
        area,
        ui.scope_id().with(("chip_dot", index)),
        egui::Sense::hover(),
    );
    if !egui::Popup::is_any_open(ui.ctx()) {
        let _ = response.on_hover_ui(|ui| {
            ui.label(dot.hover);
        });
    }
}

/// How lit a pulsing thing is this frame, asking for the next frame only while
/// it moves.
#[must_use]
pub fn pulse(ctx: &egui::Context) -> f32 {
    if reduced_motion() {
        return 1.0;
    }
    ctx.request_repaint_after(PULSE_REPAINT);
    let phase = (ctx.input(|input| input.time) / PULSE_PERIOD_S).fract() as f32;
    0.25 + 0.75 * ((phase * std::f32::consts::TAU).cos() + 1.0) / 2.0
}

/// How wide a slot is.
pub fn slot_width(ui: &egui::Ui, slot: &Slot<'_>) -> f32 {
    let palette = crate::theme::get(ui.ctx());
    scene::slot_width(slot, &FontMeasure(ui.ctx(), &palette))
}

/// The slot, with its right edge at `right`, on its own layer so a menu wins;
/// in `ink`, or the loading meta grey.
pub fn draw_slot(
    ui: &egui::Ui,
    right: f32,
    strip: egui::Rect,
    slot: &Slot<'_>,
    ink: Option<egui::Color32>,
) {
    let palette = crate::theme::get(ui.ctx());
    let ink = ink.unwrap_or(palette.loading_meta());
    let layer = egui::LayerId::new(LOADING_ORDER, ui.scope_id().with("loading_slot"));
    let painter = ui.ctx().layer_painter(layer).with_clip_rect(strip);
    if slot.job && !reduced_motion() {
        ui.ctx().request_repaint_after(DOT_REPAINT);
    }
    let measure = FontMeasure(ui.ctx(), &palette);
    let prims = scene::slot(right, flow_rect(strip), slot, premultiplied(ink), &measure);
    scene_painter::paint(&painter, egui::Pos2::ZERO, &prims, &palette);
}

#[cfg(test)]
mod tests;
