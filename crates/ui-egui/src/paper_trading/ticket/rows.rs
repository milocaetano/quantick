//! The rows under BUY and SELL that open on a press, each showing its current
//! value while shut. A shut row draws none of its fields.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_session::paper::SharedChange;
use quantick_workspace::dock::{TicketSection, TicketSections};

use super::super::{PaperTrading, TradingTabAction, cmd, shape};
use crate::paper_chrome::{display_decimal, pnl_mode_switch};
use crate::risk_sizing::{RiskBasis, RiskBlock, draw_risk_block};
use crate::theme;

impl PaperTrading {
    /// The three rows. Answers a press on a row, or the folder picker.
    pub(super) fn draw_rows(
        &mut self,
        ui: &mut egui::Ui,
        open: TicketSections,
    ) -> Option<TradingTabAction> {
        let mut action = None;
        for section in TicketSection::ALL {
            let shown = open.is_open(section);
            let (title, value, warn) = match section {
                TicketSection::Risk => (section.title(), self.risk_value(), false),
                TicketSection::ChartClicks => {
                    let (value, warn) = self.chart_clicks_value();
                    (section.title(), value, warn)
                }
                TicketSection::DisplayFiles => (section.title(), self.display_value(), false),
            };
            if shape::section_row(ui, title, (&value, warn), shown) {
                action = Some(TradingTabAction::Section(section));
            }
            if !shown {
                continue;
            }
            match section {
                TicketSection::Risk => self.draw_risk_section(ui),
                TicketSection::ChartClicks => self.draw_chart_clicks_section(ui),
                TicketSection::DisplayFiles => action = self.draw_display_section(ui).or(action),
            }
        }
        shape::rule(ui);
        action
    }

    fn risk_value(&self) -> String {
        let settings = self.paper.account().risk_settings();
        match settings.basis {
            RiskBasis::Off => "Off".to_owned(),
            RiskBasis::Amount => {
                // No stamp yet: the amount is in the instrument's money.
                let money = self.paper.account().symbol_money();
                let code = (settings.amount_currency.as_ref())
                    .or_else(|| money.map(|money| &money.currency));
                let code = code.map_or("", |currency| currency.code());
                format!("{} {code}", display_decimal(settings.amount))
            }
            RiskBasis::PercentOfCapital => {
                format!("{}% of capital", display_decimal(settings.percent))
            }
        }
    }

    /// What the held keys do, or that they cannot.
    fn chart_clicks_value(&self) -> (String, bool) {
        let cmd = &self.paper.desk.cmd_trading;
        if !cmd.enabled {
            ("Off".to_owned(), false)
        } else if cmd.buy == cmd.sell {
            ("Keys clash".to_owned(), true)
        } else {
            let (buy, sell) = (cmd.buy.label(), cmd.sell.label());
            (format!("{buy} buys · {sell} sells"), false)
        }
    }

    fn display_value(&self) -> String {
        let account = self.paper.account();
        let current = account.pnl_primary();
        account
            .pnl_modes()
            .into_iter()
            .find(|(primary, _)| *primary == current)
            .map_or_else(String::new, |(_, label)| label)
    }

    /// The whole risk surface lives in its own module.
    fn draw_risk_section(&mut self, ui: &mut egui::Ui) {
        let mut draft = self.paper.account().risk_draft();
        let changed = draw_risk_block(
            ui,
            RiskBlock {
                symbol: &draft.symbol,
                settings: &mut draft.settings,
                capital: &mut draft.capital,
                book: &mut draft.book,
                seeded: draft.seeded.take(),
                amount_text: &mut self.paper.desk.ticket.risk_amount_text,
                percent_text: &mut self.paper.desk.ticket.risk_percent_text,
                capital_text: &mut self.paper.desk.ticket.capital_text,
                money: &mut self.paper.desk.ticket.money,
            },
        );
        self.paper.account_mut().apply_risk_draft(draft);
        if changed {
            self.paper.share_later(SharedChange::RiskSettings);
        }
    }

    fn draw_chart_clicks_section(&mut self, ui: &mut egui::Ui) {
        let (desk, account) = self.paper.desk_and_account();
        if cmd::draw_cmd_trading_settings(ui, &mut desk.cmd_trading, &mut desk.ruler, account) {
            self.paper.share_later(SharedChange::CmdTrading);
        }
    }

    /// The P&L switch and where trades are saved.
    fn draw_display_section(&mut self, ui: &mut egui::Ui) -> Option<TradingTabAction> {
        let palette = theme::get(ui.ctx());
        let mut action = None;
        let picked = ui.horizontal(|ui| {
            let account = self.paper.account();
            pnl_mode_switch(ui, account.pnl_primary(), account.pnl_modes())
        });
        if let Some(primary) = picked.inner {
            self.paper.account_mut().set_pnl_primary(primary);
            self.paper.share_later(SharedChange::RiskSettings);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button(icons::FOLDER_OPEN)
                .on_hover_text(
                    "choose where trades are saved — applies to every tab and is \
                     remembered across restarts",
                )
                .clicked()
            {
                action = Some(TradingTabAction::PickTradesDir);
            }
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(format!(
                            "trades saved to: {}",
                            self.paper.account().trades_dir().display()
                        ))
                        .color(palette.text_muted()),
                    )
                    .fill(palette.control())
                    .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                    .corner_radius(egui::CornerRadius::same(shape::RADIUS))
                    .wrap_mode(egui::TextWrapMode::Wrap),
                )
                .on_hover_text(format!(
                    "click to open the folder — {}\nthe folder button beside this picks a \
                     new one; [paper] trades_dir in quantick.toml sets the base and \
                     QUANTICK_TRADES_DIR overrides it for one run. Anything writing the \
                     quantick-trades format here (a future bot included) shows up in the \
                     ledger, the report and the export.",
                    std::path::absolute(self.paper.account().trades_dir())
                        .unwrap_or_else(|_| self.paper.account().trades_dir().to_path_buf())
                        .display()
                ))
                .clicked()
            {
                quantick_platform::folders::reveal(self.paper.account().trades_dir());
            }
        });
        action
    }
}
