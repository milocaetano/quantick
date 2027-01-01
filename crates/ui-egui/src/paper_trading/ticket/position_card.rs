//! The position card: the ticket's first block, a view that decides nothing.
//!
//! [`PositionCard`] paints a snapshot of the position and the ticket's offsets;
//! every press comes back as a [`TradeCommand`] the ticket sends once the card
//! is drawn. The card never reaches the account itself, so what it shows and
//! what a press does are two separate readings a test can hold apart.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::Position;
use quantick_session::paper::TradeCommand;
use rust_decimal::Decimal;

use super::super::shape;
use crate::paper_chrome::{
    display_decimal, financial_text, points_color, position_word, trade_action_ink,
};
use crate::theme;
use quantick_paper::{desk::ticket::offset_price, format::Prices};

/// What the card paints from: the position, if any, and what its rows need.
pub(super) struct PositionCard<'a> {
    /// The HUD's own chip: `SIM LONG 2`, empty while flat, or that it is not known.
    pub chip: String,
    pub position: Option<&'a Position>,
    pub prices: Prices,
    pub mark: Option<Decimal>,
    /// The session's realized points, shown on the flat row.
    pub realized: Decimal,
    /// The same total and the open profit as the account words them.
    pub realized_text: String,
    pub open_text: Option<String>,
    /// The stop and the target, each with what the position reads there.
    pub brackets: [Option<(Decimal, String)>; 2],
    /// Where an exit plan's stops and targets rest as orders of their own,
    /// which leaves the position no level of its own.
    pub resting: [String; 2],
    pub has_working_orders: bool,
    /// The ticket's stop and target offsets, when they parse.
    pub stop_offset: Option<Decimal>,
    pub profit_offset: Option<Decimal>,
    /// Which action buttons a press may take, as the account decides it.
    pub actions: quantick_paper::desk::PositionActions,
    /// The session's closed trades.
    pub trades: usize,
    /// Set by a press on Report.
    pub report: &'a mut bool,
}

impl PositionCard<'_> {
    /// One card: no position and the day's result while flat, with a Flatten while the position is not known, the full card while one
    /// is open — identity, brackets with their P&L, the R:R read, the actions.
    ///
    /// A bracket edit is returned before the action rows are drawn, exactly
    /// as it was applied before them when the card wrote the account itself;
    /// only one button can be clicked in a frame, so the last one wins.
    pub(super) fn show(mut self, ui: &mut egui::Ui) -> Option<TradeCommand> {
        let palette = theme::get(ui.ctx());
        shape::card(&palette)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.contents(ui)
            })
            .inner
    }

    fn contents(&mut self, ui: &mut egui::Ui) -> Option<TradeCommand> {
        let Some(position) = self.position else {
            return self.flat_row(ui);
        };
        let open = self.mark.map(|mark| position.open_points(mark));
        identity_row(ui, self, position, open);
        let mut command = self.brackets(ui, position);
        reward_to_risk(ui, position);
        if let Some(action) = actions(ui, self, position) {
            command = Some(action);
        }
        shape::rule(ui);
        self.day_row(ui);
        command
    }

    /// The day under an open position, its result at the card's right edge:
    /// one line, or on a narrow dock result and Report under the count.
    fn day_row(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let mono = palette.mono_font(14.0);
        let body = egui::TextStyle::Button.resolve(ui.style());
        let gaps = 2.0 * ui.spacing().item_spacing.x;
        let need =
            text_width(ui, &self.realized_text, mono) + text_width(ui, "Report", body) + gaps;
        let beside = ui
            .horizontal(|ui| {
                self.today(ui);
                let fits = need <= ui.available_width();
                if fits {
                    at_right(ui, |ui| {
                        self.realized_result(ui);
                        self.report_link(ui);
                    });
                }
                fits
            })
            .inner;
        if !beside {
            ui.horizontal(|ui| at_right(ui, |ui| self.realized_result(ui)));
            ui.horizontal(|ui| at_right(ui, |ui| self.report_link(ui)));
        }
    }

    fn today(&self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let word = if self.trades == 1 { "trade" } else { "trades" };
        let text = format!("Today · {} {word}", self.trades);
        ui.label(egui::RichText::new(text).color(palette.text_muted()));
    }

    /// The day's result, said once.
    fn realized_result(&self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        ui.label(financial_text(
            &palette,
            &self.realized_text,
            palette.mono_font(14.0),
            points_color(&palette, self.realized),
        ))
        .on_hover_text("this session's realized result");
    }

    fn report_link(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let text = egui::RichText::new("Report").color(palette.accent());
        let link = ui.add(egui::Button::new(text).frame(false));
        if link
            .on_hover_text("performance metrics computed from the saved history")
            .clicked()
        {
            *self.report = true;
        }
    }

    fn flat_row(&mut self, ui: &mut egui::Ui) -> Option<TradeCommand> {
        let palette = theme::get(ui.ctx());
        let (word, ink) = match self.chip.as_str() {
            "" => ("No position", palette.text_primary()),
            unknown => (unknown, palette.warn()),
        };
        // Beside the word while it fits on one line, under it on a narrow dock.
        let need = text_width(ui, &self.realized_text, palette.mono_font(14.0));
        let beside = ui
            .horizontal(|ui| {
                let word = egui::RichText::new(word).color(ink);
                ui.label(shape::bold(ui, word));
                let fits = need <= ui.available_width() - ui.spacing().item_spacing.x;
                if fits {
                    at_right(ui, |ui| self.realized_result(ui));
                }
                fits
            })
            .inner;
        if !beside {
            self.realized_result(ui);
        }
        ui.horizontal_wrapped(|ui| {
            self.today(ui);
            at_right(ui, |ui| self.report_link(ui));
        });
        if !self.chip.is_empty() && ui.button("Flatten all").clicked() {
            return Some(TradeCommand::Flatten);
        }
        let cancel = self.has_working_orders
            && ui
                .button("Cancel all orders")
                .on_hover_text("remove every working order without trading (Shift+X)")
                .clicked();
        cancel.then_some(TradeCommand::CancelAll)
    }

    /// Brackets: the level, what it pays, ✕ to clear — or the way to set
    /// the missing leg right here, from the ticket's offset.
    fn brackets(&self, ui: &mut egui::Ui, position: &Position) -> Option<TradeCommand> {
        let mut bracket_change = None;
        ui.vertical(|ui| {
            let legs = [
                BracketLeg {
                    stop: true,
                    word: "SL",
                    level: self.brackets[0].clone(),
                    offset: self.stop_offset,
                    resting: self.resting[0].clone(),
                    clear_hover: "remove the protective stop",
                },
                BracketLeg {
                    stop: false,
                    word: "TP",
                    level: self.brackets[1].clone(),
                    offset: self.profit_offset,
                    resting: self.resting[1].clone(),
                    clear_hover: "remove the profit target",
                },
            ];
            for leg in legs {
                if let Some(change) = leg.show(ui, position, self.prices) {
                    bracket_change = Some(change);
                }
            }
        });
        bracket_change
    }
}

/// `content` against the right edge of the row, the first item outermost.
fn at_right(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), content);
}

/// How wide `text` paints on one line.
fn text_width(ui: &egui::Ui, text: &str, font: egui::FontId) -> f32 {
    let ink = egui::Color32::PLACEHOLDER;
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, ink);
    galley.size().x
}

/// One bracket row of the grid: the stop or the target.
struct BracketLeg {
    /// The stop leg, not the target.
    stop: bool,
    word: &'static str,
    level: Option<(Decimal, String)>,
    offset: Option<Decimal>,
    /// The prices of this leg's own working orders.
    resting: String,
    clear_hover: &'static str,
}

impl BracketLeg {
    fn show(&self, ui: &mut egui::Ui, position: &Position, prices: Prices) -> Option<TradeCommand> {
        let palette = theme::get(ui.ctx());
        let mut change = None;
        let leg_ink = if self.stop {
            palette.sell()
        } else {
            palette.buy()
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(self.word).color(palette.text_muted()));
            match (&self.level, self.offset) {
                (Some((level, _)), _) => {
                    let text = prices.order(*level);
                    ui.label(egui::RichText::new(text).monospace().color(
                        if palette.resolved.dark {
                            leg_ink
                        } else {
                            palette.text_primary()
                        },
                    ));
                    if ui
                        .small_button("×")
                        .on_hover_text(self.clear_hover)
                        .clicked()
                    {
                        change = Some(self.with_level(None));
                    }
                }
                (None, _) if !self.resting.is_empty() => {
                    ui.label(
                        egui::RichText::new(&self.resting)
                            .monospace()
                            .color(palette.text_primary()),
                    );
                    let word = egui::RichText::new("in working orders");
                    ui.label(word.color(palette.text_support()));
                }
                (None, Some(offset)) => {
                    if ui
                        .small_button(format!("Set {} pts", display_decimal(offset)))
                        .on_hover_text(
                            "place this leg the ticket's offset away from the average entry",
                        )
                        .clicked()
                    {
                        change =
                            Some(self.with_level(Some(offset_price(position, offset, self.stop))));
                    }
                }
                (None, None) => {
                    ui.label(
                        egui::RichText::new("drag from the entry line")
                            .color(palette.text_support()),
                    );
                }
            }
        });
        if let Some((level, text)) = &self.level {
            ui.label(financial_text(
                &palette,
                text,
                palette.mono_font(12.0),
                if palette.resolved.dark {
                    leg_ink
                } else {
                    points_color(&palette, position.open_points(*level))
                },
            ));
        }
        change
    }

    /// This leg at `level`, named alone: the session keeps the other leg,
    /// or refuses under a ladder.
    fn with_level(&self, level: Option<Decimal>) -> TradeCommand {
        TradeCommand::protect_leg(self.stop, level)
    }
}

/// Identity: the HUD's own chip, so the two surfaces read as one.
fn identity_row(
    ui: &mut egui::Ui,
    card: &PositionCard<'_>,
    position: &Position,
    open: Option<Decimal>,
) {
    let palette = theme::get(ui.ctx());
    let color = palette.side_color(position.side);
    ui.horizontal_wrapped(|ui| {
        egui::Frame::NONE
            .fill(color)
            .corner_radius(egui::CornerRadius::same(2))
            .inner_margin(egui::Margin::symmetric(5, 1))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(&card.chip)
                        .color(trade_action_ink(&palette, color))
                        .strong()
                        .small(),
                );
            });
        ui.label(
            egui::RichText::new(format!("@ {}", card.prices.average(position.avg_price)))
                .monospace()
                .color(palette.text_primary()),
        );
    });
    if let Some((open, text)) = open.zip(card.open_text.as_deref()) {
        ui.label(financial_text(
            &palette,
            text,
            palette.mono_font(12.0),
            points_color(&palette, open),
        ))
        .on_hover_text("open profit at the last print");
    }
}

/// The R:R read, while both legs are set and the stop is not at entry.
fn reward_to_risk(ui: &mut egui::Ui, position: &Position) {
    let palette = theme::get(ui.ctx());
    let (Some(stop), Some(target)) = (position.stop_loss, position.take_profit) else {
        return;
    };
    let risk = position.avg_price.saturating_sub(stop).abs();
    let reward = target.saturating_sub(position.avg_price).abs();
    if risk > Decimal::ZERO {
        ui.label(
            egui::RichText::new(format!("R:R {}", display_decimal(reward / risk)))
                .monospace()
                .color(palette.text_muted()),
        )
        .on_hover_text("reward divided by risk, in points, at the current levels");
    }
}

/// Actions, two per row at equal width; consequential ones stay text-first,
/// never a bare glyph.
fn actions(
    ui: &mut egui::Ui,
    card: &PositionCard<'_>,
    position: &Position,
) -> Option<TradeCommand> {
    let (palette, may) = (theme::get(ui.ctx()), &card.actions);
    ui.add_space(4.0);
    let half = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    let word = position_word(position.side);
    let qty = display_decimal(position.quantity);
    let mut command = None;
    let reverse = format!("{} Reverse", icons::ARROWS_LEFT_RIGHT);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(may.exits, quiet_action(&palette, "× Close", half))
            .on_hover_text(format!("exit the {word} {qty} at the next print (market)"))
            .clicked()
        {
            command = Some(TradeCommand::Close);
        }
        if ui
            .add_enabled(may.reverse_ready(), quiet_action(&palette, &reverse, half))
            .on_hover_text(format!(
                "close the {word} {qty} and open the opposite side at the same size \
                 (Shift+R)"
            ))
            .on_disabled_hover_text(may.reverse_hover())
            .clicked()
        {
            command = Some(TradeCommand::Reverse);
        }
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                may.breakeven.is_some(),
                quiet_action(&palette, "Breakeven", half),
            )
            .on_hover_text(
                "move the stop to the average entry - with no fees simulated, \
                 break-even is the entry exactly",
            )
            .on_disabled_hover_text(quantick_paper::desk::BREAKEVEN_NOT_IN_PROFIT)
            .clicked()
        {
            command = Some(TradeCommand::breakeven());
        }
        if ui
            .add_enabled(may.exits, quiet_action(&palette, "Close 50%", half))
            .on_hover_text(
                "close half the open quantity at the next print; the rest keeps \
                 its average entry and brackets",
            )
            .clicked()
        {
            command = (may.close_half).map(|quantity| TradeCommand::ClosePartial { quantity });
        }
    });
    let full = ui.available_width();
    // In a row of its own, which centres the words as in the rows above.
    let flatten =
        ui.horizontal(|ui| ui.add_enabled(may.exits, quiet_action(&palette, "Flatten all", full)));
    if flatten
        .inner
        .on_hover_text("close the position and cancel every working order (Shift+F)")
        .clicked()
    {
        command = Some(TradeCommand::Flatten);
    }
    command
}

/// A quiet action button — the HUD's control grammar, sized to share a
/// row evenly.
fn quiet_action<'a>(
    palette: &crate::theme::Palette,
    label: &'a str,
    width: f32,
) -> egui::Button<'a> {
    crate::paper_chrome::quiet_button(palette, label).min_size(egui::vec2(width, 22.0))
}

#[cfg(test)]
mod tests;
