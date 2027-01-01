//! The trading ticket: the panel beside the chart.
//!
//! Everything the trader reads and presses that is not on the chart itself -
//! the position card, the order form, the resting-order list, the session
//! summary and the two dock tabs. None of it decides anything: every button
//! resolves its text here and then calls [`super::PaperTrading`]'s account,
//! which is where the money path lives.

use eframe::egui;
use quantick_engine::Side;
use quantick_paper::account::ExitChoice;
use quantick_paper::{EntryKind, OrderRole};
use quantick_session::paper::{SharedChange, TradeCommand};
use quantick_workspace::dock::TicketSections;
use rust_decimal::Decimal;

use quantick_paper::desk::ticket::context_entries;
use quantick_paper::format::order_row_text;
use quantick_paper::route::KillNotice;

use super::{ArmedPlacement, PaperTrading, TradingTabAction, shape, side_word_upper, strategies};
use crate::paper_chrome::caption;
use crate::paper_report::LedgerAction;
use crate::theme;
use quantick_engine::civil::TzOffset;

mod entry_pair;
mod position_card;
mod rows;

use entry_pair::{EntryPress, entry_pair};
use position_card::PositionCard;

impl PaperTrading {
    // ------------------------------------------------------------------
    // Chart layer
    // ------------------------------------------------------------------

    /// The chart context menu's resting-order section, anchored at the
    /// clicked price. Invalid types stay visible but disabled, wearing the
    /// sim core's own rejection text — the same curriculum the toasts teach.
    /// Market entry remains in the trading ticket and its hotkeys.
    pub fn context_trade_actions(&mut self, ui: &mut egui::Ui, raw_price: f64) {
        let palette = theme::get(ui.ctx());
        ui.label(
            egui::RichText::new("trade")
                .font(palette.body_font(11.0))
                .color(palette.text_muted()),
        );
        let Some(mark) = self.paper.account().venue().mark_price() else {
            ui.label(
                egui::RichText::new("no print yet - there is no market to trade against")
                    .color(palette.text_muted()),
            );
            return;
        };
        let quantity = self.paper.desk.ticket.quantity_preview();
        let price = self.paper.account().snap(raw_price);
        for entry in context_entries(quantity, price, mark, self.paper.account().prices()) {
            let response = ui
                .add_enabled(entry.refusal.is_none(), egui::Button::new(entry.label))
                .on_disabled_hover_text(entry.refusal.unwrap_or_default());
            if response.clicked() {
                self.place_resting(entry.side, entry.kind, raw_price);
                ui.close();
            }
        }
    }

    // ------------------------------------------------------------------
    // Dock tab
    // ------------------------------------------------------------------

    /// The Trading dock tab: position, ticket, the rows that open, working
    /// orders. See `docs/ux/paper-trading.md` §3.
    pub fn draw_trading_tab(
        &mut self,
        ui: &mut egui::Ui,
        kill: Option<&KillNotice>,
        open: TicketSections,
    ) -> Option<TradingTabAction> {
        self.paper.desk.gesture.hovered_order = None;
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.add_space(4.0);
        self.draw_position_card(ui);
        ui.add_space(4.0);
        let clear = self.draw_order_entry(ui, kill);
        ui.add_space(4.0);
        let asked = self.draw_rows(ui, open);
        self.draw_pending_orders(ui);
        clear.map(TradingTabAction::Route).or(asked)
    }

    /// The position block, drawn by [`PositionCard`] from a snapshot; its
    /// press is applied here, before the order form reads the account.
    fn draw_position_card(&mut self, ui: &mut egui::Ui) {
        let venue = self.paper.account().venue();
        let position = venue.position().cloned();
        // Hidden boxes suggest nothing.
        let manual = self.paper.account().exit_choice() == ExitChoice::Manual;
        let (stop_offset, profit_offset) = if manual {
            self.paper.desk.ticket.offsets()
        } else {
            (None, None)
        };
        let prices = self.paper.account().prices();
        let resting = [OrderRole::StopLoss, OrderRole::TakeProfit].map(|role| {
            let legs = venue.working_orders().iter().filter(|o| o.role == role);
            let at = legs.filter_map(|order| order.price);
            let words: Vec<_> = at.map(|price| prices.order(price)).collect();
            words.join(" · ")
        });
        let mut report = false;
        let card = PositionCard {
            chip: self.paper.account().position_chip().unwrap_or_default(),
            position: position.as_ref(),
            prices,
            mark: venue.mark_price(),
            realized: self.paper.account().realized_pnl_tint(),
            realized_text: self.paper.account().realized_pnl_headline(),
            open_text: self.paper.account().open_pnl_text(),
            brackets: self.paper.account().bracket_pnl(),
            has_working_orders: !venue.working_orders().is_empty(),
            resting,
            stop_offset,
            profit_offset,
            actions: self.paper.position_actions(),
            trades: self.paper.account().session_position_count(),
            report: &mut report,
        };
        if let Some(command) = card.show(ui) {
            self.paper.send(command);
        }
        if report {
            let (report, env) = self.paper.account_mut().report_parts();
            report.open(&env);
        }
    }

    /// The order form, down to BUY and SELL. Answers the press that clears
    /// the kill switch.
    fn draw_order_entry(
        &mut self,
        ui: &mut egui::Ui,
        kill: Option<&KillNotice>,
    ) -> Option<quantick_paper::route::RoutePress> {
        let palette = theme::get(ui.ctx());
        // What the risk per trade makes of the entry the ticket is holding.
        // Read once for the whole form: the quantity field, the support line
        // and the entry pair must all be talking about the same aim.
        //
        // Side::Buy stands for both. Every stop this reads is symmetric in
        // distance - the ruler walks both legs the same number of points,
        // and a typed offset is a distance rather than a price - so the risk
        // is the side-independent half of the answer.
        let account = self.paper.account();
        let risk_reference = account.venue().mark_price().unwrap_or_default();
        let risk_state = self.risk_state(Side::Buy, risk_reference);
        let derived_quantity = risk_state.derived_quantity();
        let risk_blocks = risk_state.blocks_entry(account.lock_mode());
        self.paper.desk.ticket.follow_derived(derived_quantity);
        self.draw_order_fields(ui);
        self.draw_quantity_row(ui, derived_quantity.is_none());
        // The discreet line: what the number means, or why there is none.
        // Supporting body text keeps the size explanation readable.
        let sentence = risk_state.sentence();
        if !sentence.is_empty() {
            let colour = if risk_blocks {
                palette.warn()
            } else {
                palette.text_support()
            };
            ui.label(egui::RichText::new(&sentence).color(colour));
        }
        let (desk, account) = self.paper.desk_and_account();
        if strategies::draw_exit_row(ui, account, &mut desk.ticket, &mut desk.strategy_editor) {
            self.paper.share_later(SharedChange::OrderStrategies);
        }
        ui.add_space(4.0);

        // Held as the toolbar's are; under a lock the armed side still disarms.
        let bar = self.paper.ticket_bar();
        let armed = self.paper.desk.armed.filter(|_| bar.blocked.is_some());
        let blocks = [Side::Buy, Side::Sell]
            .map(|side| (bar.entry_block(side)).filter(|_| armed.is_none_or(|a| a.side != side)));
        match entry_pair(ui, self, blocks) {
            None => {}
            Some(EntryPress::Disarm) => self.paper.desk.armed = None,
            Some(EntryPress::Fire(side)) => self.market(side),
            Some(EntryPress::Arm(side)) => {
                self.paper.desk.armed = Some(ArmedPlacement {
                    side,
                    kind: self.paper.desk.ticket.order_type,
                });
            }
        }
        // Why a side is off is said here, not only in a hover - unless the
        // exit plan's card already says it.
        let account = self.paper.account();
        let quantity = self.paper.desk.ticket.quantity_preview();
        let carded = account.selected_order_strategy().and_then(|plan| {
            let shown = account.plan_preview(plan, quantity.unwrap_or(Decimal::ONE));
            shown.err().map(|error| account.plan_sentence(error))
        });
        let [buy, sell] = blocks;
        for reason in [buy, sell.filter(|reason| Some(*reason) != buy)]
            .into_iter()
            .flatten()
            .filter(|reason| *reason != sentence && Some(*reason) != carded.as_deref())
        {
            ui.label(egui::RichText::new(reason).color(palette.warn()));
        }
        // Below the pair, so BUY and SELL stay where they were.
        if let Some(kill) = kill {
            return super::account_route::draw_kill(ui, kill);
        }
        let desk = &self.paper.desk;
        if desk.armed.is_some() || desk.ticket.order_type != EntryKind::Market {
            let hint = egui::RichText::new(desk.entry_hint());
            ui.label(hint.color(palette.text_support()));
        }
        None
    }

    /// Quantity: free decimal text (empty must keep meaning "fix me") in one
    /// field with its steppers; Shift steps by ten. Derived and read-only
    /// while the risk per trade is deciding it (`typed` false).
    fn draw_quantity_row(&mut self, ui: &mut egui::Ui, typed: bool) {
        let palette = theme::get(ui.ctx());
        let step = if ui.input(|input| input.modifiers.shift) {
            Decimal::TEN
        } else {
            Decimal::ONE
        };
        let hint = self.paper.account().quantity_step_hint(step);
        shape::field_row(ui, "Quantity", None, |ui| {
            let field = egui::Frame::NONE
                .fill(palette.control())
                .stroke(egui::Stroke::new(1.0_f32, palette.border()))
                .corner_radius(egui::CornerRadius::same(shape::RADIUS));
            ui.add_enabled_ui(typed, |ui| {
                field.show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let stepper = |label| {
                        egui::Button::new(label)
                            .frame(false)
                            .min_size(egui::vec2(28.0, shape::FIELD_HEIGHT - 2.0))
                    };
                    let less = ui.add(stepper("−"));
                    if less
                        .on_hover_text(format!("{hint} less (Shift: ten steps)"))
                        .clicked()
                    {
                        self.step_quantity(-step);
                    }
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.paper.desk.ticket.qty_text)
                            .font(egui::TextStyle::Monospace)
                            .frame(egui::Frame::NONE)
                            .align(egui::Align2::CENTER_CENTER)
                            .min_size(egui::vec2(0.0, shape::FIELD_HEIGHT - 2.0))
                            .desired_width((ui.available_width() - 34.0).max(40.0)),
                    );
                    ui.separator();
                    let more = ui.add(stepper("+"));
                    if more
                        .on_hover_text(format!("{hint} more (Shift: ten steps)"))
                        .clicked()
                    {
                        self.step_quantity(step);
                    }
                });
            })
            .response
            .on_disabled_hover_text(
                "the size is derived from your risk per trade - switch the mode off to type one",
            );
        });
    }

    /// The order's shape: one segment per type. Picking Limit or Stop is a
    /// promise of an accent line on the chart, so the picked one wears it.
    fn draw_order_fields(&mut self, ui: &mut egui::Ui) {
        let kinds = [EntryKind::Market, EntryKind::Limit, EntryKind::Stop];
        let order_type = self.paper.desk.ticket.order_type;
        let choices = [
            (
                "Market",
                "how the entry meets the market. Market orders fill at the next print.",
            ),
            (
                "Limit",
                "how the entry meets the market. A limit rests at the price you click.",
            ),
            (
                "Stop",
                "how the entry meets the market. A stop rests at the price you click.",
            ),
        ];
        let choices =
            std::array::from_fn(|at| (choices[at].0, kinds[at] == order_type, choices[at].1));
        if let Some(at) = shape::segments(ui, choices)
            && kinds[at] != order_type
        {
            self.paper.desk.ticket.order_type = kinds[at];
            self.paper.desk.armed = None;
        }
    }

    fn draw_pending_orders(&mut self, ui: &mut egui::Ui) {
        let palette = theme::get(ui.ctx());
        let mut in_flight = Vec::new();
        let venue = self.paper.account().venue();
        venue.in_flight_entries(&mut in_flight);
        let queued_entries = in_flight.len();
        let queued_closes = self.paper.account().closes_in_flight();
        let orders: Vec<_> = self.paper.account().working_orders().to_vec();
        if orders.is_empty() && queued_entries == 0 && queued_closes == 0 {
            return;
        }
        ui.add_space(4.0);
        ui.label(caption(
            &palette,
            &format!("WORKING ORDERS · {}", orders.len()),
        ));
        if queued_entries > 0 {
            ui.label(
                egui::RichText::new(format!(
                    "{queued_entries} market order(s) await the next print"
                ))
                .color(palette.text_muted()),
            );
        }
        if queued_closes > 0 {
            ui.label(egui::RichText::new("closing at the next print…").color(palette.text_muted()));
        }
        let prices = self.paper.account().prices();
        for order in orders {
            let response = ui.horizontal_wrapped(|ui| {
                // A short accent dash, echoing the dashed chart line.
                let (dash, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                let prims = quantick_appearance::paper::order_legend_dash(
                    crate::scene_painter::boxed(dash),
                );
                crate::scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
                ui.label(
                    egui::RichText::new(format!("#{}", order.id.0))
                        .color(palette.text_faint())
                        .small(),
                );
                ui.label(
                    egui::RichText::new(side_word_upper(order.side))
                        .monospace()
                        .color(palette.side_color(order.side)),
                );
                ui.label(
                    egui::RichText::new(order_row_text(&order, prices))
                        .monospace()
                        .color(palette.text_primary()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text("cancel this order")
                        .clicked()
                    {
                        self.paper.send(TradeCommand::Cancel { id: order.id });
                    }
                });
            });
            // One hover, two surfaces: the row lifts its chart line.
            if response.response.hovered() {
                self.paper.desk.gesture.hovered_order = Some(order.id);
            }
        }
    }

    // ------------------------------------------------------------------
    // Report and ledger
    //
    // The window, the calendar and the trades tab live in `paper_report`.
    // What stays here is the seam: this host owns the journal folder, the
    // symbol and the venue, so it gathers those into a `ReportEnv` and
    // hands them over. Every wrapper below is one line for that reason and
    // not because a layer was added for its own sake - the control plane
    // and the harness hooks call these names, and a name the operator
    // already knows must not move because the code behind it did.
    // ------------------------------------------------------------------

    /// The exit plan editor window, drawn from the app's own frame - a
    /// window that lives inside a dock tab disappears the moment the trader
    /// looks at another panel. A change is queued as a shared setting.
    pub(crate) fn draw_strategy_editor(&mut self, ctx: &egui::Context) {
        let (desk, account) = self.paper.desk_and_account();
        let quantity = desk.ticket.quantity_preview();
        if strategies::draw_strategy_editor(ctx, account, &mut desk.strategy_editor, quantity) {
            self.paper.share_later(SharedChange::OrderStrategies);
        }
    }

    /// The trades ledger tab. Returns what the ledger asked of the host.
    pub fn draw_trades_tab(
        &mut self,
        ui: &mut egui::Ui,
        tz: TzOffset,
        live: &[std::path::PathBuf],
    ) -> Option<LedgerAction> {
        let (report, env) = self.paper.account_mut().report_parts();
        let asked = self
            .report_window
            .draw_trades_tab(report, ui, tz, &env, live);
        self.take_pnl_pick(asked.pnl_pick);
        asked.ledger
    }

    fn take_pnl_pick(&mut self, pick: Option<quantick_paper::pnl::PnlPick>) {
        if let Some(pick) = pick {
            self.paper.account_mut().pick_pnl(pick);
            self.paper.desk.note_pnl_pick();
        }
    }

    /// The performance report window, computed from what is on disk.
    pub fn draw_report_window(&mut self, ctx: &egui::Context, tz: TzOffset) {
        let (report, env) = self.paper.account_mut().report_parts();
        let asked = self.report_window.draw_window(report, ctx, tz, &env);
        // The report can decide a folder picker should open; opening one is
        // this host's job, because the import copies into *its* journal.
        if asked.start_import {
            self.paper.account_mut().start_import();
        }
        // And it can refuse a typed period. That message goes to the one
        // outbox every paper acknowledgement uses - dropping it here would
        // swallow a refusal the trader earned, which is what "a typed 2x
        // must never do nothing quietly" was written against.
        if let Some(message) = asked.toast {
            self.show_toast(message);
        }
        self.take_pnl_pick(asked.pnl_pick);
    }
}

#[cfg(test)]
impl PaperTrading {
    /// The report's state and its environment, together.
    ///
    /// Test-only, and a delegation: the parts are the account's now.
    pub(crate) fn report_parts(
        &mut self,
    ) -> (
        &mut crate::paper_report::ReportState,
        crate::paper_report::ReportEnv<'_>,
    ) {
        self.paper.account_mut().report_parts()
    }
}
