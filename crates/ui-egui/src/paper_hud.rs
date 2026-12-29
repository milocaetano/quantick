//! The persistent position HUD: the
//! chart's own answer to "am I in a trade, and which one?".
//!
//! Pinned to the top-left of the pane that owns order entry, visible exactly
//! while a position is open: side, size, average entry, open points, and the
//! two exit affordances (close, reverse). One that could not be read says so
//! and offers only the ticket's Flatten. When the entry price sits outside
//! the visible price window a directional caret says which way it left —
//! panning away from the position must never hide that it exists.
//!
//! The pane caches where the HUD anchors (`ChartPane::paper_hud_anchor`);
//! the draw itself happens in `tab.rs`, where the paper host is mutably
//! reachable outside the pane chrome's shared borrow.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::Token;
use quantick_engine::Side;
use rust_decimal::prelude::ToPrimitive;

use crate::chart::PriceScale;
use crate::paper_chrome::{financial_text, points_color, quiet_button};
use crate::paper_trading::PaperTrading;
use crate::theme;
use quantick_paper::POSITION_UNKNOWN;
use quantick_paper::format::{EntryDrift, caret_text, close_hover, entry_drift, reverse_hover};
use quantick_session::paper::TradeCommand;

/// Gap between the pane's corner and the HUD card, in pixels.
const HUD_MARGIN_PX: f32 = 8.0;

/// Draw the HUD over `chart_rect`. A no-op while flat.
pub fn draw(
    ctx: &egui::Context,
    chart_rect: egui::Rect,
    paper: &mut PaperTrading,
    scale: &PriceScale,
) {
    let palette = theme::get(ctx);
    let Some(chip) = paper.account().position_chip() else {
        return;
    };
    // `None` with a chip: the position could not be read.
    let summary = paper.position_summary();
    let prices = paper.account().prices();
    let side = match summary.map(|summary| summary.side) {
        Some(Side::Buy) => Token::Buy,
        Some(Side::Sell) => Token::Sell,
        None => Token::Warn,
    };
    let side_color = *palette.get(side);
    egui::Area::new(egui::Id::unique(quantick_ui_model::lock_strip::CARD_AREA))
        .fixed_pos(chart_rect.left_top() + egui::vec2(HUD_MARGIN_PX, HUD_MARGIN_PX))
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            // A sunken card with a hairline border; the position's side is
            // said once, loudly, by the rail on the left edge and the solid
            // side tag — the chip language of the price gutter.
            let card = crate::panel_chrome::stroke_inside(
                egui::Frame::NONE
                    .fill(palette.inset())
                    .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                    .corner_radius(egui::CornerRadius::same(4))
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 10,
                        top: 7,
                        bottom: 7,
                    }),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.0;
                ui.horizontal(|ui| {
                    egui::Frame::NONE
                        .fill(side_color)
                        .corner_radius(egui::CornerRadius::same(2))
                        .inner_margin(egui::Margin::symmetric(5, 1))
                        .show(ui, |ui| {
                            let ink = crate::paper_chrome::trade_action_ink(&palette, side_color);
                            ui.label(egui::RichText::new(chip).color(ink).strong().small());
                        });
                    let Some(summary) = summary else {
                        // Up here, where no Reverse comes under a second click
                        // when the position reads again.
                        let flatten = ui.add(quiet_button(&palette, "Flatten all"));
                        if flatten.on_hover_text(POSITION_UNKNOWN).clicked() {
                            paper.send(TradeCommand::Flatten);
                        }
                        return;
                    };
                    let average = format!("@ {}", prices.average(summary.avg_price));
                    let average = egui::RichText::new(average).monospace();
                    ui.label(average.color(palette.text_primary()));
                    if let Some(open) = summary.open_points {
                        ui.label(financial_text(
                            &palette,
                            &paper.account().pnl_compact(open, summary.quantity),
                            palette.mono_font(12.0),
                            points_color(&palette, open),
                        ))
                        .on_hover_text(
                            "open profit at the last print, in the figure the ticket \
                                 leads with",
                        );
                    }
                });
                let Some(summary) = summary else {
                    return;
                };
                let entry_y = scale.y(summary.avg_price.to_f64().unwrap_or_default());
                let drift = entry_drift(entry_y, chart_rect.top(), chart_rect.bottom());
                if let Some(caret) = caret_text(&summary, drift, prices) {
                    let glyph = if drift == EntryDrift::Above {
                        icons::CARET_UP
                    } else {
                        icons::CARET_DOWN
                    };
                    let caret = egui::RichText::new(format!("{glyph} {caret}")).small();
                    ui.label(caret.color(palette.text_support()));
                }
                let allowed = paper.position_actions();
                let reverse = format!("{} Reverse", icons::ARROWS_LEFT_RIGHT);
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(allowed.exits, quiet_button(&palette, "× Close"))
                        .on_hover_text(close_hover(&summary))
                        .clicked()
                    {
                        paper.send(TradeCommand::Close);
                    }
                    if ui
                        .add_enabled(allowed.reverse_ready(), quiet_button(&palette, &reverse))
                        .on_hover_text(reverse_hover(&summary))
                        .on_disabled_hover_text(allowed.reverse_hover())
                        .clicked()
                    {
                        paper.send(TradeCommand::Reverse);
                    }
                });
            });
            // The side rail: 3 px of the position's colour down the card's
            // left edge, inside the border, rounded with the card.
            let prims = quantick_appearance::paper::hud_side_rail(
                crate::scene_painter::boxed(card.response.rect),
                side,
            );
            crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
        });
}

#[cfg(test)]
mod tests;
