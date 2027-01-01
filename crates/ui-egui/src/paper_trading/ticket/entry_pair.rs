//! The entry pair: the two buttons where the trader commits.
//!
//! A view over the ticket that returns what was pressed as an
//! [`EntryPress`]; the ticket fires, arms or disarms after the row is drawn.

use eframe::egui;
use quantick_engine::Side;
use quantick_paper::EntryKind;

use super::super::{PaperTrading, kind_word, shape, side_word_upper};
use crate::paper_chrome::{display_decimal, points_color, trade_action_ink};
use crate::theme;
use rust_decimal::Decimal;

/// What a press on the entry pair asks of the ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryPress {
    /// A market entry on this side, now.
    Fire(Side),
    /// Arm a resting entry on this side: the next chart click places it.
    Arm(Side),
    /// Cancel the armed entry.
    Disarm,
}

/// One height for the pair, the tallest buttons of the panel.
const HEIGHT: f32 = 44.0;

/// The entry pair, taller than the toolbar's buttons. An armed side
/// inverts — a mode you are in must be visible on the control that put you
/// there. `blocks` is why BUY and SELL are off, when they are.
pub(super) fn entry_pair(
    ui: &mut egui::Ui,
    ticket: &PaperTrading,
    blocks: [Option<&str>; 2],
) -> Option<EntryPress> {
    let half = (ui.available_width() - 6.0) / 2.0;
    let mut press = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (side, block) in [Side::Buy, Side::Sell].into_iter().zip(blocks) {
            if let Some(pressed) = entry_button(ui, ticket, side, block, half) {
                press = Some(pressed);
            }
        }
    });
    press
}

fn entry_button(
    ui: &mut egui::Ui,
    ticket: &PaperTrading,
    side: Side,
    block: Option<&str>,
    width: f32,
) -> Option<EntryPress> {
    let palette = theme::get(ui.ctx());
    let color = palette.side_color(side);
    let armed = ticket.desk.armed;
    let armed_here = armed.is_some_and(|armed| armed.side == side);
    let armed_other = armed.is_some_and(|armed| armed.side != side);
    let enabled = block.is_none() && !armed_other;
    let label = match (ticket.desk.ticket.order_type, armed_here) {
        (_, true) => "Click a price…".to_owned(),
        (EntryKind::Market, _) => ticket.entry_label(side),
        (kind, _) => format!(
            "{} {} {}",
            side_word_upper(side),
            kind_word(kind).to_uppercase(),
            ticket
                .desk
                .ticket
                .quantity_preview()
                .map_or_else(String::new, display_decimal),
        ),
    };
    let words = shape::bold(ui, egui::RichText::new(&label));
    let button = if armed_here {
        egui::Button::new(
            words
                .color(if palette.resolved.dark {
                    color
                } else {
                    points_color(
                        &palette,
                        if side == Side::Buy {
                            Decimal::ONE
                        } else {
                            -Decimal::ONE
                        },
                    )
                })
                .size(15.0),
        )
        .fill(palette.control())
        .stroke(egui::Stroke::new(1.5_f32, color))
    } else {
        egui::Button::new(
            words
                // Light and off: `disabled_action_label` writes the words,
                // so the button's own only hold its size.
                .color(if !enabled && !palette.resolved.dark {
                    egui::Color32::TRANSPARENT
                } else {
                    trade_action_ink(&palette, color)
                })
                .size(15.0),
        )
        .fill(if !enabled && !palette.resolved.dark {
            palette.control()
        } else {
            color
        })
        .stroke(egui::Stroke::NONE)
    }
    .wrap_mode(egui::TextWrapMode::Wrap)
    .corner_radius(egui::CornerRadius::same(shape::RADIUS))
    .min_size(egui::vec2(width, HEIGHT));
    let response = ui
        .add_enabled_ui(enabled, |ui| ui.add_sized([width, HEIGHT], button))
        .inner
        .on_hover_text(ticket.entry_hover(side))
        .on_disabled_hover_text(if armed_other {
            "cancel the armed order first (Esc)"
        } else {
            block.unwrap_or_default()
        });
    if !enabled && !palette.resolved.dark {
        crate::paper_chrome::disabled_action_label(ui, &response, &label, egui::TextWrapMode::Wrap);
    }
    #[cfg(test)]
    if side == Side::Buy {
        ui.data_mut(|data| data.insert_temp(egui::Id::unique("ticket_buy_response"), response.id));
    }
    if !response.clicked() {
        return None;
    }
    Some(match (ticket.desk.ticket.order_type, armed_here) {
        (_, true) => EntryPress::Disarm,
        (EntryKind::Market, _) => EntryPress::Fire(side),
        (EntryKind::Limit | EntryKind::Stop, _) => EntryPress::Arm(side),
    })
}

#[cfg(test)]
mod tests;
