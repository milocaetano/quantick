//! The trades ledger: every closed trade the journal folder holds.
//!
//! The tab beside the report, and the scoping that decides which sessions
//! feed it. The report answers "how did the account do?"; the ledger answers
//! "which trades, in what order, from which file?", so the two read the same
//! journal for different questions and keep their state apart.

use super::LedgerScope;
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::report::ledger_rows::{LedgerPage, RowNest, ledger_rows, nesting, saved_items};
use quantick_paper::report::ledger_state::{LedgerEdit, PositionRef};
use quantick_paper::report::readout::LedgerScopeTotals;
use quantick_paper::report::sessions::{JournaledTrade, SessionKey, TradeRef, live_keys};
use quantick_ui_model::paper_report::{Intent, LedgerIntent, RowInput};

use super::rows::{
    Exit, GroupView, Item, LedgerRow, TradeMeta, draw_day_header, draw_exit_row, draw_group_header,
    draw_ledger_row, draw_more_row, draw_open_row, framed,
};
use super::sessions::{draw_hidden_live, draw_inline, draw_session_head, report_buttons};
use super::{
    LEDGER_ROW_HEIGHT_PX, LEDGER_SCOPE_COMBO_PX, LedgerAction, LedgerTotals, Paint, ReportEnv,
    TOTALS_STRIP_PX,
};
use crate::paper_chrome::{caption, financial_text_on, points_color_on};
use crate::theme;
use quantick_appearance::panel_chrome::FOOTER;
use quantick_appearance::paper::{CARD_GAP_PX, ledger_frame};
use quantick_engine::civil::TzOffset;
use quantick_paper::report::scope::ReportRequest;

impl Paint<'_, '_> {
    /// The Trades dock tab: broker and simulator round trips — the
    /// open position pinned on top, this session under it, the saved
    /// history under that, each day split by session where it holds
    /// several, and a totals strip that never scrolls away.
    pub(crate) fn draw_trades_tab(
        &mut self,
        ui: &mut egui::Ui,
        tz: TzOffset,
        env: &ReportEnv<'_>,
        live: &[std::path::PathBuf],
    ) {
        let palette = theme::get(ui.ctx());
        self.ledger(LedgerIntent::EnsureLoaded);
        self.ledger(LedgerIntent::Timezone(tz));

        crate::panel_chrome::filter_bar(ui, |ui| {
            self.draw_scope_row(ui, env);
            // The source and date filters fold behind what they read.
            let summary = self.sessions().view.filter.summary();
            egui::CollapsingHeader::new(egui::RichText::new(summary).small())
                .id_salt("paper_ledger_filters")
                .show(ui, |ui| self.draw_filter_row(ui, tz));
        });
        if let Some(receipt) = self.project_ledger(env.live_closes(), tz, env.pnl) {
            self.update(Intent::InstallLedger(receipt));
        }
        ui.horizontal(|ui| {
            ui.label(caption(&palette, "TRADE"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.draw_unit_menu(ui, env);
            });
        });
        ui.separator();

        // The open position rides above the scroll — panning through
        // history must never hide the trade you are in.
        if let Some(open) = &env.open {
            ui.label(caption(&palette, "OPEN"));
            draw_open_row(ui, open, env.pnl.of(env.symbol), env.symbol);
        }

        let saved_len = self
            .history_cache()
            .as_ref()
            .map_or(0, |cache| cache.rows.len());
        if env.session_trades.is_empty() && saved_len == 0 {
            if env.open.is_none() {
                self.draw_empty_state(ui, env);
            }
            self.draw_ledger_disclosure(ui);
            return;
        }

        let cache = self.history_cache().as_ref();
        let Some(cut) = self.sessions().cut.as_ref() else {
            return;
        };
        // Each close's session and file trade were recorded as it was
        // written; only the set of files still being written is read here.
        let live_keys = live_keys(env.dir, live);
        // This session's trades go through the same filter the saved rows
        // were cut with, a handful per frame.
        let (live, hidden_live) = self.sessions().live_trades(
            env.session_trades,
            env.session_trade_at,
            env.session_trade_sources,
            cache,
            tz,
        );
        let pnl = env.pnl.of(env.symbol);
        let live: Vec<Item<'_>> = live
            .into_iter()
            .filter_map(|exits| Item::live(exits, env.symbol, pnl))
            .collect();
        // Only the revealed pages are turned into rows; the rest stay
        // loaded and counted, which is what the control below them says.
        let page = LedgerPage::of(cut.kept.len(), self.ledger_pages());
        let saved = saved_items(cache, &cut.kept, page.shown, env.pnl);

        // Rows are cut newest first, so day headers open each day as the
        // list walks back in time.
        let view = GroupView {
            collapsed_days: self.collapsed_days(),
            collapsed_sessions: &self.sessions().view.folded,
            expanded: &self.sessions().view.expanded,
            focused: self.sessions().focused.as_ref(),
            editing: self.sessions().edit.as_ref().map(LedgerEdit::session),
            labels: &cut.labels,
            live: &live_keys,
            tz,
        };
        let (rows, inline_placed) = ledger_rows(
            &live,
            hidden_live,
            &saved,
            cut.kept.len(),
            page.remaining,
            &view,
        );

        let scope = if self.sessions().view.filter.is_default() {
            let own = env.session_trades;
            LedgerScopeTotals::Whole {
                symbol: env.symbol,
                own,
                at: env.session_trade_at,
            }
        } else {
            let live = live
                .iter()
                .flat_map(|item| &item.exits)
                .map(|exit| (exit.meta.pnl, exit.meta.session, exit.trade));
            LedgerScopeTotals::Cut {
                kept: &cut.kept,
                live: live.collect(),
            }
        };
        let rows_in = cache.map(|cache| cache.rows.as_slice());
        let totals = (self.saved_totals().clone()).in_scope(env.pnl, rows_in, scope);
        let shown = live.len() + cut.kept.len();
        // Positions, as the rows count them.
        let all = live.len() + hidden_live + cut.saved;
        let rows_listed = live.len() + saved.len();
        let list_height = (ui.available_height() - palette.layout(TOTALS_STRIP_PX) * 3.0)
            .max(palette.layout(LEDGER_ROW_HEIGHT_PX));
        if rows.is_empty() {
            ui.label(
                egui::RichText::new("Nothing matches the filter.")
                    .color(palette.text_muted())
                    .small(),
            );
        }
        let target = self.sessions().tag_target(self.live_pick(env), cache);
        let delete_key = self.sessions().key_press(false, &live_keys, cache);
        // Small native input buffers; authoritative edit and focus request remain in the model.
        let mut edit = self.sessions().edit.clone();
        let mut focus_edit = self.sessions().focus_edit;
        let presses = RowList {
            layout_key: self.ledger_layout_key(env, tz, rows.len()),
            rows: &rows,
            selected: self.selected_trade(),
            selected_saved: self.sessions().selected_saved.as_ref(),
            expanded: &self.sessions().view.expanded,
            chart: env.symbol,
            tz,
            deletes: delete_key.is_some(),
            edit: &mut edit,
            focus_edit: &mut focus_edit,
        }
        .show(ui, list_height);
        let focus_tags = presses.tag || (presses.hovered && presses.hash);
        let keyed = if presses.f2 {
            self.sessions().key_press(true, &live_keys, cache)
        } else if presses.delete {
            delete_key
        } else {
            None
        };
        self.ledger(LedgerIntent::Rows(Box::new(RowInput {
            keyed,
            edit,
            focus_edit,
            inline_placed,
            ..presses.input
        })));

        ui.separator();
        self.draw_tag_strip(ui, target, focus_tags);
        self.draw_filter_status(ui, shown, all);
        crate::panel_chrome::panel_footer(ui, |ui| {
            draw_totals_strip(ui, env.pnl.worded(&totals.net), &totals, page, rows_listed);
        });
        self.draw_ledger_disclosure(ui);
    }

    /// The result column's heading, which is also the unit its figures read
    /// in: a small menu (`session.pnl_display.set`).
    fn draw_unit_menu(&mut self, ui: &mut egui::Ui, env: &ReportEnv<'_>) {
        let current = env.pnl.primary(env.symbol);
        let modes = env.pnl.modes(env.symbol);
        let label = modes
            .iter()
            .find(|(primary, _)| *primary == current)
            .map_or("P&L", |(_, label)| label.as_str());
        let heading = egui::RichText::new(format!("{label} {}", icons::CARET_DOWN)).small();
        let mut picked = None;
        ui.menu_button(heading, |ui| {
            for (primary, label) in &modes {
                if ui
                    .selectable_label(*primary == current, label)
                    .on_hover_text(primary.explain())
                    .clicked()
                {
                    picked = (*primary != current).then_some(*primary);
                    ui.close();
                }
            }
        })
        .response
        .on_hover_text(current.explain());
        if let Some(primary) = picked {
            self.update(Intent::PnlPrimary(primary));
        }
    }

    /// The row list's layout identity: anything that moves a row changes it.
    fn ledger_layout_key(&self, env: &ReportEnv<'_>, tz: TzOffset, rows: usize) -> egui::Id {
        egui::Id::unique((
            self.ledger_layout_revision(),
            env.symbol,
            env.dir,
            env.session_journal_paths,
            env.session_trades.len(),
            rows,
            self.ledger_pages(),
            format!(
                "{:?}{:?}{:?}{:?}{:?}",
                self.sessions().view,
                self.collapsed_days(),
                self.ledger_layout_revision(),
                tz,
                self.sessions()
                    .edit
                    .as_ref()
                    .map(|edit| (std::mem::discriminant(edit), edit.session()))
            ),
        ))
    }

    /// The selected live trade's journal entry — `Some(None)` for one no
    /// file holds — or `None` when no live trade is selected.
    fn live_pick<'e>(&self, env: &ReportEnv<'e>) -> Option<Option<&'e JournaledTrade>> {
        let index = self.selected_trade()?;
        Some(env.session_trade_at.get(index).and_then(Option::as_ref))
    }

    /// Scope row: which instrument's saved history the ledger lists, the
    /// re-read button and the fold-every-day switch.
    fn draw_scope_row(&mut self, ui: &mut egui::Ui, env: &ReportEnv<'_>) {
        let palette = theme::get(ui.ctx());
        let mut reload = false;
        let mut picked: Option<LedgerScope> = None;
        ui.horizontal(|ui| {
            let chart = env.symbol.to_owned();
            egui::ComboBox::from_id_salt("paper_ledger_scope")
                .width(LEDGER_SCOPE_COMBO_PX)
                .selected_text(
                    egui::RichText::new(self.ledger_scope().label(&chart))
                        .font(palette.mono_font(11.0)),
                )
                .show_ui(ui, |ui| {
                    let mut option = |ui: &mut egui::Ui, scope: LedgerScope| {
                        let on = self.ledger_scope() == &scope;
                        if ui.selectable_label(on, scope.label(&chart)).clicked() && !on {
                            picked = Some(scope);
                        }
                    };
                    option(ui, LedgerScope::Chart);
                    option(ui, LedgerScope::All);
                    if !self.ledger_symbols().is_empty() {
                        ui.separator();
                    }
                    for symbol in self.ledger_symbols().to_vec() {
                        option(ui, LedgerScope::Symbol(symbol));
                    }
                })
                .response
                .on_hover_text(
                    "which instrument's saved history this list shows - the chart's, one you \
                     name, or all of them mixed into one timeline",
                );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(icons::ARROWS_CLOCKWISE)
                    .on_hover_text("re-read the history folder")
                    .clicked()
                {
                    reload = true;
                }
                // Folding every earlier day at once: the list becomes one
                // line per day, which is how a week is read rather than
                // scrolled.
                let folded = self.all_days_collapsed(env.live_closes());
                let (icon, hover) = if folded {
                    (icons::ARROWS_OUT_LINE_VERTICAL, "open every day back up")
                } else {
                    (
                        icons::ARROWS_IN_LINE_VERTICAL,
                        "fold every day shut - each keeps its date, count and net",
                    )
                };
                if ui.small_button(icon).on_hover_text(hover).clicked() {
                    let receipt = self.project_day_folds(folded, env.live_closes());
                    self.ledger(LedgerIntent::FoldDays(receipt));
                }
            });
        });
        if let Some(scope) = picked {
            self.ledger(LedgerIntent::Scope(scope));
            reload = true;
        }
        if reload {
            self.ledger(LedgerIntent::Rescope);
        }
    }

    /// Nothing closed and nothing open: say so, and offer the ticket.
    fn draw_empty_state(&mut self, ui: &mut egui::Ui, env: &ReportEnv<'_>) {
        let palette = theme::get(ui.ctx());
        ui.add_space(12.0);
        let headline = match self.ledger_scope().folder(env.symbol) {
            Some(symbol) if !symbol.is_empty() => {
                format!("No trades for {symbol}.")
            }
            _ => "No trades in this view yet.".to_owned(),
        };
        ui.label(egui::RichText::new(headline).color(palette.text_primary()));
        ui.label(
            egui::RichText::new(
                "Close a position and it lands here - this session and every saved one.",
            )
            .color(palette.text_support()),
        );
        ui.add_space(4.0);
        let open_ticket = ui
            .button("Open the ticket")
            .on_hover_text("switch to the Trading tab and place an order")
            .clicked();
        if open_ticket {
            self.ledger(LedgerIntent::OpenTicket);
        }
    }

    /// The honesty line under the ledger: unreadable files and skipped rows
    /// are counted, never silently dropped.
    fn draw_ledger_disclosure(&self, ui: &mut egui::Ui) {
        if let Some(history) = self.history_cache() {
            super::draw_history_warning(ui, history);
        }
    }
}

/// The ledger's scrolling list as a view: the rows already cut, and the
/// readings a row needs to paint itself. It reports what was pressed as
/// [`RowPresses`] and changes nothing but the inline edit's own text.
struct RowList<'a, 'r> {
    layout_key: egui::Id,
    rows: &'a [LedgerRow<'r>],
    selected: Option<usize>,
    selected_saved: Option<&'a (SessionKey, TradeRef)>,
    /// Trades opened to their exits.
    expanded: &'a std::collections::BTreeSet<PositionRef>,
    /// The chart's instrument: this session's rows are on it, and a row
    /// names its own only where it is another.
    chart: &'a str,
    tz: TzOffset,
    /// Del over the list would start a delete, so the list takes the key.
    deletes: bool,
    edit: &'a mut Option<LedgerEdit>,
    /// The edit just started: its inline row takes the keyboard, once.
    focus_edit: &'a mut bool,
}

/// What the ledger's rows were pressed for in one frame.
#[derive(Default)]
struct RowPresses {
    /// What the rows asked the model for; the frame adds the rest.
    input: RowInput,
    /// A trade's menu asked for the tag strip.
    tag: bool,
    /// The pointer is over the list, so its keys are the ledger's.
    hovered: bool,
    f2: bool,
    delete: bool,
    hash: bool,
}

impl RowList<'_, '_> {
    fn show(mut self, ui: &mut egui::Ui, list_height: f32) -> RowPresses {
        let mut presses = RowPresses::default();
        let nests = nesting(self.rows);
        let output = egui::ScrollArea::vertical()
            .id_salt("paper_trades_ledger")
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .auto_shrink([false, false])
            .max_height(list_height)
            .show_viewport(ui, |ui, viewport| {
                let palette = theme::get(ui.ctx());
                let key = self.layout_key.with((
                    ui.available_width().to_bits(),
                    ui.ctx().pixels_per_point().to_bits(),
                    format!(
                        "{:?}{:?}{:?}",
                        palette.mono_font(11.0),
                        ui.style().text_styles,
                        ui.spacing().item_spacing
                    ),
                ));
                // Rows meet edge to edge, so a card's border runs unbroken;
                // [`Self::row`] spaces the rows outside the cards.
                ui.spacing_mut().item_spacing.y = 0.0;
                let cache_id = ui.scope_id().with("measured_ledger_rows");
                let cached =
                    ui.data(|data| data.get_temp::<(egui::Id, std::sync::Arc<Vec<f32>>)>(cache_id));
                if let Some((_, offsets)) = cached.filter(|(held_key, _)| *held_key == key) {
                    let total = offsets.last().copied().unwrap_or_default();
                    ui.set_height((total - ui.spacing().item_spacing.y).max(0.0));
                    let start = offsets
                        .partition_point(|y| *y <= viewport.min.y)
                        .saturating_sub(1)
                        .min(self.rows.len());
                    let end = offsets
                        .partition_point(|y| *y <= viewport.max.y)
                        .min(self.rows.len());
                    let top = ui.max_rect().top();
                    let rect = egui::Rect::from_x_y_ranges(
                        ui.max_rect().x_range(),
                        top + offsets[start]..=top + offsets[end],
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                        for (index, nest) in nests.iter().enumerate().take(end).skip(start) {
                            ui.push_id(index, |ui| self.row(ui, index, *nest, &mut presses));
                        }
                    });
                } else {
                    // Measure once per content/layout revision. Warm frames walk
                    // only the visible range, even after revealing many pages.
                    let offsets = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(ui.max_rect()), |ui| {
                            let top = ui.cursor().top();
                            let mut offsets = Vec::with_capacity(self.rows.len() + 1);
                            offsets.push(0.0);
                            for (index, nest) in nests.iter().enumerate() {
                                ui.push_id(index, |ui| {
                                    self.row(ui, index, *nest, &mut presses);
                                });
                                offsets.push(ui.cursor().top() - top);
                            }
                            offsets
                        })
                        .inner;
                    ui.data_mut(|data| {
                        data.insert_temp(cache_id, (key, std::sync::Arc::new(offsets)))
                    });
                }
            });
        // Keys belong to the ledger only while the pointer is over it and
        // nothing is being typed: a trading hotkey is never taken. The
        // chart's Del and Backspace stand down while the pointer is on the
        // dock (`Dock::holds_pointer`); Esc is the inline row's only while
        // its field or button holds the keyboard.
        presses.hovered =
            ui.rect_contains_pointer(output.inner_rect) && !ui.ctx().egui_wants_keyboard_input();
        if presses.hovered {
            ui.input_mut(|input| {
                presses.f2 = input.consume_key(egui::Modifiers::NONE, egui::Key::F2);
                presses.delete =
                    self.deletes && input.consume_key(egui::Modifiers::NONE, egui::Key::Delete);
                presses.hash = input
                    .events
                    .iter()
                    .any(|event| matches!(event, egui::Event::Text(text) if text == "#"));
            });
        }
        presses
    }

    /// One row inside the day card and session box `nest` places it in;
    /// a spaced one takes a card's gap under the last card, else the style's.
    fn row(&mut self, ui: &mut egui::Ui, index: usize, nest: RowNest, presses: &mut RowPresses) {
        #[cfg(test)]
        layout_cache_tests::record(ui);
        let dark = theme::get(ui.ctx()).resolved.dark;
        framed(ui, &ledger_frame(dark, nest.day, nest.session), |ui| {
            self.row_body(ui, index, presses)
        });
        let gap = ui.ctx().global_style().spacing.item_spacing.y;
        if nest.spaced {
            ui.add_space(if nest.day.is_some() { CARD_GAP_PX } else { gap });
        }
    }

    fn row_body(&mut self, ui: &mut egui::Ui, index: usize, presses: &mut RowPresses) {
        let rows = self.rows;
        match &rows[index] {
            LedgerRow::Header(label, count) => draw_group_header(ui, label, *count),
            LedgerRow::Day(date, count, net, folded, origins) => {
                let header = draw_day_header(ui, *date, *count, net, *folded);
                if header.clicked() {
                    presses.input.fold = Some((*date, !*folded));
                }
                let days = ReportRequest::days(*date, origins);
                if !origins.is_empty() {
                    crate::menus::context_menu(&header, |ui| {
                        report_buttons(ui, days, &mut presses.input.session)
                    });
                }
            }
            LedgerRow::SessionHead(head) => {
                if let Some(press) = draw_session_head(ui, head) {
                    presses.input.session = Some(press);
                }
            }
            LedgerRow::Inline => {
                if let Some(edit) = self.edit.as_mut()
                    && let Some(press) = draw_inline(ui, edit, self.focus_edit)
                {
                    presses.input.session = Some(press);
                }
            }
            LedgerRow::HiddenLive(hidden) => draw_hidden_live(ui, *hidden),
            LedgerRow::Trade(item) => self.trade_row(ui, item, presses),
            LedgerRow::Exit(item, exit) => self.exit_row(ui, item, exit, presses),
            LedgerRow::More(remaining) => {
                presses.input.reveal_more |= draw_more_row(ui, *remaining);
            }
        }
    }

    /// Whether `exit` is the trade picked, live or saved.
    fn is_picked(&self, exit: &Exit<'_>) -> bool {
        match exit.live {
            Some(index) => self.selected == Some(index),
            None => (exit.meta.session.zip(self.selected_saved))
                .is_some_and(|(key, (at, trade))| key == at && exit.meta.trade_ref == *trade),
        }
    }

    fn trade_row(&mut self, ui: &mut egui::Ui, item: &Item<'_>, presses: &mut RowPresses) {
        let is_selected = item.exits.iter().any(|exit| self.is_picked(exit));
        let grouped = item.exits.len() > 1;
        let expanded = grouped && self.expanded.contains(&item.position());
        let response = draw_ledger_row(ui, item, self.chart, is_selected, expanded, self.tz);
        let pick = item.pick();
        if response.navigate {
            let (opened, closed) = (item.total.opened_ms, item.total.closed_ms);
            presses.input.navigate = Some(LedgerAction::Navigate(opened, closed));
        } else if response.clicked {
            // A grouped row's selection follows its exit list; a single
            // one toggles.
            if grouped {
                presses.input.expand = Some((item.position(), !expanded));
            }
            let want = if grouped { !expanded } else { !is_selected };
            self.select(item, pick, want, presses);
        }
        if let Some(row) = response.response {
            self.trade_menu(&row, pick.meta, &item.tags, presses, || TradePick::of(pick));
        }
    }

    fn exit_row(
        &mut self,
        ui: &mut egui::Ui,
        item: &Item<'_>,
        exit: &Exit<'_>,
        presses: &mut RowPresses,
    ) {
        let is_selected = self.is_picked(exit);
        let row = draw_exit_row(ui, exit, is_selected, self.tz);
        if row.clicked() {
            self.select(item, exit, !is_selected, presses);
        }
        self.trade_menu(&row, exit.meta, exit.meta.tags, presses, || {
            TradePick::of(exit)
        });
    }

    /// Pick `exit` of `item`, or clear the pick.
    fn select(&self, item: &Item<'_>, exit: &Exit<'_>, want: bool, presses: &mut RowPresses) {
        if let Some(index) = exit.live {
            presses.input.select = Some(want.then_some(index));
            presses.input.navigate = want.then_some(LedgerAction::centre(&item.total));
        } else {
            let pick = exit
                .meta
                .session
                .map(|key| (key.clone(), exit.meta.trade_ref));
            // Another market's row never moves this chart.
            let here = want && pick.is_some() && item.symbol == self.chart;
            presses.input.select_saved = Some(pick.filter(|_| want));
            presses.input.navigate = here.then_some(LedgerAction::centre(&item.total));
        }
    }

    /// A trade's context menu: its tag reports, and tag it. Rename and delete belong to the
    /// session row, never to one of its trades.
    fn trade_menu(
        &self,
        row: &egui::Response,
        meta: TradeMeta<'_>,
        tags: &[String],
        presses: &mut RowPresses,
        pick: impl Fn() -> TradePick,
    ) {
        let Some(session) = meta.session else {
            return;
        };
        crate::menus::context_menu(row, |ui| {
            let tags = ReportRequest::tags(session, tags);
            report_buttons(ui, tags, &mut presses.input.session);
            if ui.button("Tag…").clicked() {
                match pick() {
                    TradePick::Live(index) => presses.input.select = Some(Some(index)),
                    TradePick::Saved(saved) => presses.input.select_saved = Some(saved),
                }
                presses.tag = true;
                ui.close();
            }
        });
    }
}

/// Which trade a menu's Tag… selects.
enum TradePick {
    Live(usize),
    Saved(Option<(SessionKey, TradeRef)>),
}

impl TradePick {
    fn of(exit: &Exit<'_>) -> Self {
        exit.live.map_or_else(
            || Self::Saved((exit.meta.session).map(|key| (key.clone(), exit.meta.trade_ref))),
            Self::Live,
        )
    }
}

/// The strip under the list: trades and win rate over everything in scope
/// in the footer plate's ink, the net's words too, its figures in its signed inks.
pub(super) fn draw_totals_strip(
    ui: &mut egui::Ui,
    net: (String, rust_decimal::Decimal),
    totals: &LedgerTotals,
    page: LedgerPage,
    rows_listed: usize,
) {
    let palette = theme::get(ui.ctx());
    let summary = totals.summary(page.remaining > 0, rows_listed);
    ui.label(egui::RichText::new(summary).monospace());
    let color = points_color_on(&palette, FOOTER.fill, net.1);
    let words = (net.0.as_str(), palette.mono_font(12.0), color);
    ui.label(financial_text_on(&palette, FOOTER, words));
}

#[cfg(test)]
mod layout_cache_tests;
