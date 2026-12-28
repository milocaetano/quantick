//! Paints the strip that says what a lock script said of the chart's last
//! orders. Its words and place are `quantick_ui_model::lock_strip`'s.

use eframe::egui;
use quantick_appearance::Token;
use quantick_chart::geometry::PixelRect;
use quantick_engine::civil::TzOffset;
use quantick_paper::plugin_api::notices::Level;
use quantick_ui_model::discipline::Tone;
use quantick_ui_model::lock_strip::{LockStrip, place};

use crate::scene_painter::pixel_rect;
use crate::shell::Tab;
use crate::theme;

const AREA: &str = "lock_strip";
/// The position card's area (`paper_hud.rs`).
pub(crate) const CARD_AREA: &str = "paper_position_hud";
/// The unreadable-rules banner's area (`discipline_window.rs`).
pub(crate) const BANNER_AREA: &str = "lock-unreadable";
/// The most lines of a long sentence.
const MAX_ROWS: usize = 4;
const RAIL_PX: f32 = 4.0;

/// Draw the strip of `tab`, whose panes fill `canvas`. Call it once everything
/// it keeps clear of was drawn this frame.
pub(crate) fn draw(ctx: &egui::Context, canvas: egui::Rect, tab: &Tab, tz: TzOffset) {
    let Some(strip) = LockStrip::read(tab.paper.lock_notices(), tz) else {
        return;
    };
    let anchor = tab.focused_pane().paper_hud_anchor();
    let pane = anchor.map_or_else(|| pixel_rect(canvas), |(pane, _)| pane);
    let card = (tab.paper.account().position_chip()).and_then(|_| shown(ctx, CARD_AREA));
    let above = [BANNER_AREA, crate::surfaces::agent_popup::ID];
    let above: Vec<_> = (above.into_iter())
        .filter_map(|area| shown(ctx, area))
        .collect();
    let [left, top, width] = place(pane, card, &above);
    let palette = theme::get(ctx);
    let rail = match strip.level {
        Level::Info => palette.border(),
        Level::Warn => *palette.get(Token::Warn),
        Level::Block => {
            let dark = ctx.global_style().visuals.dark_mode;
            let [r, g, b] = Tone::Locked.rgb(dark).unwrap_or_default();
            egui::Color32::from_rgb(r, g, b)
        }
    };
    egui::Area::new(egui::Id::unique(AREA))
        .fixed_pos(egui::pos2(left, top))
        .order(egui::Order::Middle)
        // Only words: the chart under them stays usable.
        .interactable(false)
        .show(ctx, |ui| {
            let frame = egui::Frame::NONE
                .fill(palette.tag_bg())
                .stroke(egui::Stroke::new(1.0_f32, rail))
                .corner_radius(4.0_f32)
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 10,
                    top: 7,
                    bottom: 7,
                });
            let card = crate::panel_chrome::stroke_inside(frame).show(ui, |ui| {
                ui.set_width((width - 24.0).max(0.0));
                ui.label(
                    egui::RichText::new(&strip.from)
                        .small()
                        .color(palette.text_support()),
                );
                let font = egui::TextStyle::Body.resolve(ui.style());
                let (words, room) = (strip.text, ui.available_width());
                let mut job =
                    egui::text::LayoutJob::simple(words, font, palette.text_primary(), room);
                job.wrap.max_rows = MAX_ROWS;
                ui.label(job);
            });
            let mut left_edge = card.response.rect;
            left_edge.set_width(RAIL_PX);
            ui.painter().rect_filled(left_edge, 2.0_f32, rail);
        });
}

/// Where the area `id` stands on screen, while it is shown.
fn shown(ctx: &egui::Context, id: &'static str) -> Option<PixelRect> {
    let id = egui::Id::unique(id);
    ctx.memory(|memory| {
        let areas = memory.areas();
        let layer = egui::LayerId::new(egui::Order::Middle, id);
        areas.is_visible(&layer).then(|| memory.area_rect(id))?
    })
    .map(pixel_rect)
}
