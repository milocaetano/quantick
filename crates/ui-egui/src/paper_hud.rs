//! The persistent position HUD (`docs/ux/ux-audit-2026-08.md` §2): the
//! chart's own answer to "am I in a trade, and which one?".
//!
//! Pinned to the top-left of the pane that owns order entry, visible exactly
//! while a position is open: side, size, average entry, open points, and the
//! two exit affordances (close, reverse). When the entry price sits outside
//! the visible price window a directional caret says which way it left —
//! panning away from the position must never hide that it exists.
//!
//! The pane caches where the HUD anchors (`ChartPane::paper_hud_anchor`);
//! the draw itself happens in `tab.rs`, where the paper host is mutably
//! reachable outside the pane chrome's shared borrow.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_engine::Side;
use rust_decimal::prelude::ToPrimitive;

use crate::chart::PriceScale;
use crate::paper_chrome::{financial_text, fmt_decimal, points_color};
use crate::paper_trading::PaperTrading;
use crate::theme;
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
    let Some(summary) = paper.position_summary() else {
        return;
    };
    let side_color = match summary.side {
        Side::Buy => palette.buy(),
        Side::Sell => palette.sell(),
    };
    let entry_y = scale.y(summary.avg_price.to_f64().unwrap_or_default());
    let drift = entry_drift(entry_y, chart_rect.top(), chart_rect.bottom());
    egui::Area::new(egui::Id::new("paper_position_hud"))
        .fixed_pos(chart_rect.left_top() + egui::vec2(HUD_MARGIN_PX, HUD_MARGIN_PX))
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            // A sunken card with a hairline border; the position's side is
            // said once, loudly, by the rail on the left edge and the solid
            // side tag — the chip language of the price gutter.
            let card = egui::Frame::none()
                .fill(palette.inset())
                .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                .rounding(egui::Rounding::same(4.0))
                .inner_margin(egui::Margin {
                    left: 12.0,
                    right: 10.0,
                    top: 7.0,
                    bottom: 7.0,
                })
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        egui::Frame::none()
                            .fill(side_color)
                            .rounding(egui::Rounding::same(2.0))
                            .inner_margin(egui::Margin::symmetric(5.0, 1.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(
                                        paper.account.position_chip().unwrap_or_default(),
                                    )
                                    .color(crate::paper_chrome::trade_action_ink(
                                        &palette, side_color,
                                    ))
                                    .strong()
                                    .small(),
                                );
                            });
                        ui.label(
                            egui::RichText::new(format!("@ {}", fmt_decimal(summary.avg_price)))
                                .monospace()
                                .color(palette.text_primary()),
                        );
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
                    if let Some(caret) = caret_text(&summary, drift) {
                        let glyph = if drift == EntryDrift::Above {
                            icons::CARET_UP
                        } else {
                            icons::CARET_DOWN
                        };
                        ui.label(
                            egui::RichText::new(format!("{glyph} {caret}"))
                                .small()
                                .color(palette.text_support()),
                        );
                    }
                    let allowed = paper.position_actions();
                    let reverse = format!("{} Reverse", icons::ARROWS_LEFT_RIGHT);
                    ui.horizontal(|ui| {
                        let quiet = |label: &str| {
                            egui::Button::new(
                                egui::RichText::new(label)
                                    .color(palette.text_primary())
                                    .small(),
                            )
                            .fill(palette.control())
                            .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                            .rounding(egui::Rounding::same(3.0))
                        };
                        if ui
                            .add_enabled(allowed.exits, quiet("× Close"))
                            .on_hover_text(close_hover(&summary))
                            .clicked()
                        {
                            paper.send(TradeCommand::Close);
                        }
                        if ui
                            .add_enabled(allowed.reverse_ready(), quiet(&reverse))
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
            let rect = card.response.rect;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    rect.min + egui::vec2(1.0, 1.0),
                    egui::pos2(rect.min.x + 4.0, rect.max.y - 1.0),
                ),
                egui::Rounding {
                    nw: 3.0,
                    sw: 3.0,
                    ne: 0.0,
                    se: 0.0,
                },
                side_color,
            );
        });
}

#[cfg(test)]
mod tests;
