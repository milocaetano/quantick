//! Order strategies: the saved bracket presets and their editor.
//!
//! A strategy is a name and two offsets the ticket can arm, so the trader
//! does not retype the same stop and target every session. The widgets are
//! here; what a new strategy or a new row is, and what an armed strategy
//! *does* to an order, is `quantick_paper`'s - the editor's window state is
//! the desk's [`StrategyEditor`], and the list is the account's.

use eframe::egui;
use quantick_paper::desk::StrategyEditor;
use quantick_paper::order_strategies::{
    MAX_ROWS, MAX_RUNG_TICKS, NEW_RUNG_TICKS, OrderStrategy, StrategyEdit,
};
use quantick_shell_runtime::paper_account::PaperAccount as Account;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::STRATEGY_NONE;
use crate::paper_chrome::caption;
use crate::theme;

/// The ticket's strategy row: which named ladder the next order rests
/// with, and the way into the editor that shapes them.
///
/// Returns true when the selection changed, so the app can remember it.
pub(super) fn draw_strategy_row(
    ui: &mut egui::Ui,
    account: &mut Account,
    editor: &mut StrategyEditor,
) -> bool {
    let palette = theme::get(ui.ctx());
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("Strategy").color(palette.text_muted()))
            .on_hover_text(
                "a named exit ladder: the order rests with its parts already drawn on \
                 the chart. <None> rests a bare order you bracket by hand",
            );
        let selected = account.selected_order_strategy().map_or_else(
            || STRATEGY_NONE.to_owned(),
            |strategy| strategy.name.clone(),
        );
        let mut choice = account.selected_strategy();
        egui::ComboBox::from_id_salt("paper_order_strategy")
            .width(140.0)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, None, STRATEGY_NONE);
                for (index, strategy) in account.order_strategies().iter().enumerate() {
                    ui.selectable_value(&mut choice, Some(index), &strategy.name);
                }
            });
        if choice != account.selected_strategy() {
            account.select_strategy(choice);
            changed = true;
        }
        if ui
            .small_button("Edit…")
            .on_hover_text("build and change the named exit ladders")
            .clicked()
        {
            editor.open_on(
                account.selected_strategy(),
                account.order_strategies().len(),
            );
        }
    });
    // The selected ladder, said in words: a trader must be able to read
    // what the next click will place without aiming it first.
    if let Some(strategy) = account.selected_order_strategy() {
        ui.label(egui::RichText::new(strategy.summary()).color(palette.text_support()));
        // An armed ladder that cannot resolve draws nothing on the
        // chart, and a trader holding the modifier over a silent chart
        // has no way to know why. The reason belongs here, beside the
        // thing that is armed, in the colour the rest of this surface
        // uses for "this will not do what you think".
        if let Err(error) = strategy.validate() {
            ui.label(
                egui::RichText::new(format!("not armed - {}", error.advice()))
                    .color(palette.amber()),
            );
        }
    }
    // The editor itself is drawn from the app's own frame, not from
    // here: it is a window, and a window that lives inside a dock tab
    // disappears the moment the trader looks at another panel.
    changed
}

/// The strategy editor: the list on the left, the open one's rows on the
/// right, and one line saying why it cannot be used when it cannot.
///
/// A window rather than a panel, because building a ladder is a job the
/// trader finishes and closes - it is not part of reading the chart.
///
/// Returns true when anything changed, so the app can persist it.
pub(super) fn draw_strategy_editor(
    ctx: &egui::Context,
    account: &mut Account,
    editor: &mut StrategyEditor,
) -> bool {
    let palette = theme::get(ctx);
    if !editor.open {
        return false;
    }
    editor.settle_editing(
        account.selected_strategy(),
        account.order_strategies().len(),
    );
    let mut changed = false;
    let mut open = true;
    let id = egui::Id::unique("Exit strategies");
    crate::popup::centred(egui::Window::new("Exit strategies"), id, ctx)
        .open(&mut open)
        .resizable(true)
        .default_width(crate::popup::window_width(ctx, 520.0))
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(150.0);
                    ui.label(caption(&palette, "STRATEGIES"));
                    for index in 0..account.order_strategies().len() {
                        let selected = editor.editing == Some(index);
                        let name = account.order_strategies()[index].name.clone();
                        if ui.selectable_label(selected, name).clicked() {
                            editor.editing = Some(index);
                        }
                    }
                    ui.add_space(4.0);
                    if ui
                        .small_button("+ New")
                        .on_hover_text("start a ladder from one whole-position rung")
                        .clicked()
                    {
                        let fresh = OrderStrategy::starter(account.order_strategies().len());
                        account.add_order_strategy(fresh);
                        editor.added(account.order_strategies().len());
                    }
                    // The list can shrink under an open editor.
                    let open_one = editor.editing.and_then(|index| {
                        let strategy = account.order_strategies().get(index)?;
                        Some((index, strategy.name.clone()))
                    });
                    if let Some((index, name)) = open_one {
                        let asking = egui::Id::unique(("strategy_delete", index));
                        if ui
                            .small_button("Delete")
                            .on_hover_text("remove this strategy")
                            .clicked()
                        {
                            crate::widgets::ask_delete(ui, asking, &name);
                        }
                        if crate::widgets::asked_delete(ui, asking, &name) {
                            // The account keeps the selection on the strategy
                            // it named, not on the slot that shifts under it.
                            account.remove_order_strategy(index);
                            editor.removed(index, account.order_strategies().len());
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    // Structural edits and typed ones alike: held until
                    // the window closes, so one word is one save.
                    editor.dirty |= draw_strategy_rows(ui, account, editor.editing);
                });
            });
        });
    if !open {
        // Closing is the save point: whatever was typed is what the
        // trader meant, and it reaches disk once.
        changed |= editor.close();
    }
    changed
}

/// The open strategy's name and rungs; every change is a [`StrategyEdit`].
fn draw_strategy_rows(ui: &mut egui::Ui, account: &mut Account, editing: Option<usize>) -> bool {
    let palette = theme::get(ui.ctx());
    let Some(index) = editing else {
        ui.label(
            egui::RichText::new("No strategy yet - New starts one.").color(palette.text_support()),
        );
        return false;
    };
    let Some(strategy) = account.order_strategy_mut(index) else {
        return false;
    };
    let mut edits = Vec::new();
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new("Name").color(palette.text_muted()));
        let mut name = strategy.name.clone();
        if ui
            .add(egui::TextEdit::singleline(&mut name).desired_width(200.0))
            .changed()
        {
            edits.push(StrategyEdit::Rename(name));
        }
    });
    ui.add_space(4.0);
    egui::Grid::new("strategy_rungs")
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for label in ["Qty %", "Gain (ticks)", "Loss (ticks)", ""] {
                ui.label(label);
            }
            ui.end_row();
            for (row, rung) in strategy.rows.iter().enumerate() {
                let mut share = rung.share_percent.to_f64().unwrap_or_default();
                let drag = egui::DragValue::new(&mut share)
                    .speed(1.0)
                    .range(0.0..=100.0);
                if ui.add(drag.suffix("%")).changed() {
                    let percent = Decimal::from_f64_retain(share).unwrap_or_default();
                    edits.push(StrategyEdit::SetShare { row, percent });
                }
                let (mut gain, mut loss) = (rung.gain_ticks, rung.loss_ticks);
                if ticks_field(ui, &mut gain, "how far the target sits")
                    | ticks_field(ui, &mut loss, "how far the stop sits")
                {
                    edits.push(StrategyEdit::SetTicks { row, gain, loss });
                }
                if ui
                    .small_button("−")
                    .on_hover_text("remove this row")
                    .clicked()
                {
                    edits.push(StrategyEdit::RemoveRow(row));
                }
                ui.end_row();
            }
        });
    if strategy.rows.len() < MAX_ROWS
        && ui
            .small_button("+ Row")
            .on_hover_text("split the exit one more time")
            .clicked()
    {
        edits.push(StrategyEdit::AddRow);
    }
    // A refused edit is one the widgets' own ranges already prevent.
    let changed = edits.into_iter().fold(false, |changed, edit| {
        strategy.apply(edit).is_ok() | changed
    });
    // The verdict, in one line, beside the fields that caused it.
    match strategy.validate() {
        Ok(()) => {
            ui.label(
                egui::RichText::new("ready - the shares add up").color(palette.text_support()),
            );
        }
        Err(error) => {
            ui.label(egui::RichText::new(error.advice()).color(palette.amber()));
        }
    }
    changed
}

/// One optional tick distance, with a box that empties to "no leg here".
fn ticks_field(ui: &mut egui::Ui, ticks: &mut Option<u32>, hover: &str) -> bool {
    ui.horizontal(|ui| {
        let mut on = ticks.is_some();
        let toggled = ui.checkbox(&mut on, "").on_hover_text(hover).changed();
        if toggled {
            *ticks = on.then_some(NEW_RUNG_TICKS);
        }
        let mut value = ticks.unwrap_or(0);
        let drag = egui::DragValue::new(&mut value)
            .speed(1.0)
            .range(1..=MAX_RUNG_TICKS);
        let typed = ui.add_enabled(ticks.is_some(), drag).changed() && ticks.is_some();
        if typed {
            *ticks = Some(value);
        }
        toggled || typed
    })
    .inner
}

#[cfg(test)]
mod tests;
