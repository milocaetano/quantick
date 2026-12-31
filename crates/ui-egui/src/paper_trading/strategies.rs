//! Exit plans: the ticket's selector with its card, and the plan editor.
//!
//! The widgets are here; what a plan is and what it does to an order is
//! `quantick_paper`'s - the editor's window state is the desk's
//! [`StrategyEditor`], and the list is the account's.

use eframe::egui;
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::StrategyEditor;
use quantick_paper::desk::ticket::Ticket;
use quantick_paper::order_strategies::{
    ExitLeg, MAX_ROWS, OrderStrategy, StrategyEdit, contracts, outcome_lines, points_text,
};
use quantick_shell_runtime::paper_account::PaperAccount as Account;
use rust_decimal::Decimal;

use crate::theme;

/// Said instead of points while nothing has said what the tick is.
const NO_TICK: &str = "points show after the first print";

/// The ticket's "Exit plan" row, then the typed offsets (Manual) or the
/// card of what the selected plan will do.
///
/// Returns true when the selection changed, so the app can remember it.
pub(super) fn draw_exit_row(
    ui: &mut egui::Ui,
    account: &mut Account,
    ticket: &mut Ticket,
    editor: &mut StrategyEditor,
) -> bool {
    let palette = theme::get(ui.ctx());
    let tick = account.points_tick();
    let current = account.exit_choice();
    let mut choice = current;
    let mut edit = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Exit plan").color(palette.text_muted()))
            .on_hover_text("the stop and target the next entry rests with");
        egui::ComboBox::from_id_salt("paper_order_strategy")
            .width((ui.available_width() - 8.0).max(120.0))
            .selected_text(account.exit_name())
            .show_ui(ui, |ui| {
                for (exit, name, hint) in account.exit_choices() {
                    let weak = egui::RichText::new(hint).small().weak();
                    let entry = egui::Button::selectable(current == exit, name).right_text(weak);
                    if ui.add(entry).clicked() {
                        choice = exit;
                    }
                }
                ui.separator();
                let link = egui::RichText::new("Edit plans…").color(palette.accent());
                edit |= ui.selectable_label(false, link).clicked();
            });
    });
    if choice != current {
        account.choose_exit(choice);
    }
    if edit {
        editor.open_on(
            account.selected_strategy(),
            account.order_strategies().len(),
        );
    }
    match account.exit_choice() {
        ExitChoice::Manual => manual_offsets(ui, ticket, tick),
        ExitChoice::None => {}
        ExitChoice::Plan(_) => plan_card(ui, account, ticket.quantity_preview()),
    }
    // The editor is a window, drawn from the app's frame: inside a dock tab it
    // would vanish when the trader looks at another panel.
    choice != current
}

/// The typed stop and target, kept on the tick grid once the box is left.
fn manual_offsets(ui: &mut egui::Ui, ticket: &mut Ticket, tick: Option<Decimal>) {
    let palette = theme::get(ui.ctx());
    let mut left = false;
    ui.horizontal_wrapped(|ui| {
        for (label, hover, text) in [
            (
                "Stop",
                "points on the losing side of the entry; empty places no stop",
                &mut ticket.stop_offset_text,
            ),
            (
                "Target",
                "points on the winning side of the entry; empty places no target",
                &mut ticket.profit_offset_text,
            ),
        ] {
            ui.label(egui::RichText::new(label).color(palette.text_muted()))
                .on_hover_text(hover);
            left |= ui
                .add(egui::TextEdit::singleline(text).desired_width(52.0))
                .lost_focus();
        }
        ui.label(
            egui::RichText::new("pts")
                .color(palette.text_faint())
                .small(),
        );
    });
    if left && let Some(tick) = tick {
        ticket.snap_offsets(tick);
    }
}

fn card(palette: &theme::Palette, stroke: egui::Color32) -> egui::Frame {
    egui::Frame::NONE
        .fill(palette.control())
        .stroke(egui::Stroke::new(1.0_f32, stroke))
        .corner_radius(egui::CornerRadius::same(5))
        .inner_margin(egui::Margin::symmetric(10, 8))
}

fn problem_card(ui: &mut egui::Ui, problem: &str, fix: &str) {
    let palette = theme::get(ui.ctx());
    card(&palette, palette.text_primary()).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(egui::RichText::new(problem).strong());
        ui.label(fix);
    });
}

/// Each exit of the selected plan at the ticket's quantity, read-only.
fn plan_card(ui: &mut egui::Ui, account: &Account, quantity: Option<Decimal>) {
    let palette = theme::get(ui.ctx());
    let Some(plan) = account.selected_order_strategy() else {
        return;
    };
    let legs = match account.plan_preview(plan, quantity.unwrap_or(Decimal::ONE)) {
        Ok(legs) => legs,
        Err(error) => return problem_card(ui, &error.problem(), &error.fix()),
    };
    if account.points_tick().is_none() {
        ui.label(egui::RichText::new(NO_TICK).color(palette.text_support()));
        return;
    }
    card(&palette, palette.border()).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let column = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
        egui::Grid::new("paper_exit_card")
            .min_col_width(column)
            .show(ui, |ui| {
                for leg in &legs {
                    let who = leg.who(legs.len());
                    ui.label(egui::RichText::new(who).color(palette.text_muted()));
                    distance(ui, "Stop", "No stop", leg.stop);
                    distance(ui, "Target", "No target", leg.target);
                    ui.end_row();
                }
            });
    });
}

fn distance(ui: &mut egui::Ui, word: &str, none: &str, points: Option<Decimal>) {
    ui.horizontal(|ui| match points {
        Some(points) => {
            ui.label(word);
            ui.label(egui::RichText::new(format!("{points} pts")).monospace());
        }
        None => {
            ui.label(egui::RichText::new(none).weak());
        }
    });
}

/// One height for every boxed field of the editor.
const FIELD_HEIGHT: f32 = 24.0;

/// An editor row: a box and its border.
const ROW_HEIGHT: f32 = FIELD_HEIGHT + 6.0;

/// One editor line of a fixed height, everything in it centred on that line.
fn line(ui: &mut egui::Ui, height: f32, inside: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(ui.available_width(), height);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_height(height);
        inside(ui);
    });
}

/// One column of a [`line`]: a rectangle of the line's own height, so what
/// one column holds never moves the next.
fn cell<R>(
    ui: &mut egui::Ui,
    width: f32,
    layout: egui::Layout,
    inside: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let size = egui::vec2(width, ui.max_rect().height());
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    inside(&mut ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout)))
}

// A cell of words is centred on the line; a box starts at its top and fills it.
const WORDS: egui::Layout = egui::Layout::left_to_right(egui::Align::Center);
const BOX: egui::Layout = egui::Layout::top_down(egui::Align::Min);

/// The columns' widths: "Exit n", the share, a distance.
const LABEL: f32 = 44.0;
const SHARE: f32 = 92.0;
const WIDE: f32 = 98.0;

/// The editor's box: one height and padding, its content centred.
fn field<R>(ui: &mut egui::Ui, inside: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let palette = theme::get(ui.ctx());
    card(&palette, palette.border())
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(FIELD_HEIGHT);
                // A text box is its text's height, so the row centres it.
                ui.spacing_mut().interact_size.y = 0.0;
                inside(ui)
            })
            .inner
        })
        .inner
}

/// The text box inside a [`field`].
fn boxed(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
}

/// The editor window's width, in points.
const EDITOR_WIDTH: f32 = 560.0;
/// The plan list's width.
const LIST_WIDTH: f32 = 130.0;

/// The "Exit plans" window: the plan list at the left, the open plan's name
/// and exits at the right, and what it does at `quantity` below them.
///
/// Returns true when anything changed, so the app can persist it.
pub(super) fn draw_strategy_editor(
    ctx: &egui::Context,
    account: &mut Account,
    editor: &mut StrategyEditor,
    quantity: Option<Decimal>,
) -> bool {
    if !editor.open {
        return false;
    }
    editor.settle_editing(
        account.selected_strategy(),
        account.order_strategies().len(),
    );
    let mut open = true;
    let mut done = false;
    let id = egui::Id::unique("Exit plans");
    crate::popup::centred(egui::Window::new("Exit plans"), id, ctx)
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_width(crate::popup::window_width(ctx, EDITOR_WIDTH));
            let row = ui.horizontal_top(|ui| {
                ui.vertical(|ui| plan_list(ui, account, editor));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    // Held until the window closes, so one word is one save.
                    editor.dirty |= draw_strategy_rows(ui, account, editor.editing, quantity);
                });
            });
            let rows = row.response.rect;
            let rule = ui.visuals().widgets.noninteractive.bg_stroke;
            (ui.painter()).vline(rows.left() + LIST_WIDTH + 8.0, rows.y_range(), rule);
            ui.separator();
            done = editor_footer(ui, account, editor);
        });
    // Closing is the save point: what was typed reaches disk once.
    (!open || done) && editor.close()
}

fn plan_list(ui: &mut egui::Ui, account: &mut Account, editor: &mut StrategyEditor) {
    let palette = theme::get(ui.ctx());
    ui.set_width(LIST_WIDTH);
    ui.set_min_height(300.0);
    ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
        for (index, plan) in account.order_strategies().iter().enumerate() {
            let selected = editor.editing == Some(index);
            if ui.selectable_label(selected, &plan.name).clicked() {
                editor.editing = Some(index);
            }
        }
        if link(ui, "+ New plan", palette.accent()) {
            let fresh = OrderStrategy::starter(account.order_strategies().len());
            account.add_order_strategy(fresh);
            editor.added(account.order_strategies().len());
        }
    });
}

fn link(ui: &mut egui::Ui, label: &str, ink: egui::Color32) -> bool {
    ui.add(egui::Button::new(egui::RichText::new(label).color(ink)).frame(false))
        .clicked()
}

/// "Delete plan" and "Done"; answers whether Done was pressed.
fn editor_footer(ui: &mut egui::Ui, account: &mut Account, editor: &mut StrategyEditor) -> bool {
    let palette = theme::get(ui.ctx());
    let mut done = false;
    let mut asking = None;
    line(ui, ROW_HEIGHT, |ui| {
        if let Some(index) = editor.editing {
            let name = account.order_strategies()[index].name.clone();
            let id = egui::Id::unique(("strategy_delete", index));
            if link(ui, "Delete plan", palette.text_muted()) {
                crate::widgets::ask_delete(ui, id, &name);
            }
            asking = Some((id, index, name));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ink = egui::RichText::new("Done")
                .color(palette.chip_ink())
                .strong();
            let button = egui::Button::new(ink)
                .fill(palette.accent())
                .min_size(egui::vec2(90.0, 28.0));
            done = ui.add(button).clicked();
        });
    });
    if let Some((id, index, name)) = asking
        && crate::widgets::asked_delete(ui, id, &name)
    {
        // The account keeps the selection on the plan it named, not on
        // the slot that shifts under it.
        account.remove_order_strategy(index);
        editor.removed(index, account.order_strategies().len());
    }
    done
}

/// One boxed number with its unit. Keeps the typed text while the box has the
/// focus and shows the stored value otherwise; returns the text when typed.
fn number_box(
    ui: &mut egui::Ui,
    id: egui::Id,
    stored: String,
    unit: &str,
    empty: &str,
) -> Option<String> {
    let held = ui.memory(|memory| memory.has_focus(id));
    let mut text = held
        .then(|| ui.data(|data| data.get_temp::<String>(id)))
        .flatten()
        .unwrap_or(stored);
    let response = field(ui, |ui| {
        let edit = boxed(&mut text)
            .id(id)
            .font(egui::TextStyle::Monospace)
            .hint_text(empty)
            .desired_width(if unit.is_empty() { 80.0 } else { 58.0 });
        let response = ui.add(edit);
        ui.label(egui::RichText::new(unit).small().weak());
        response
    });
    let typed = response.changed().then(|| text.clone());
    ui.data_mut(|data| data.insert_temp(id, text));
    typed
}

/// The open plan's name, exits and outcome; every change is a [`StrategyEdit`].
fn draw_strategy_rows(
    ui: &mut egui::Ui,
    account: &mut Account,
    editing: Option<usize>,
    quantity: Option<Decimal>,
) -> bool {
    let palette = theme::get(ui.ctx());
    let Some(index) = editing else {
        ui.label(
            egui::RichText::new("No plan yet - New plan starts one.").color(palette.text_support()),
        );
        return false;
    };
    let tick = account.points_tick();
    let symbol = account.symbol().to_owned();
    let Some(plan) = account.order_strategy_mut(index) else {
        return false;
    };
    let mut edits = Vec::new();
    line(ui, ROW_HEIGHT, |ui| {
        cell(ui, LABEL, WORDS, |ui| {
            ui.label(egui::RichText::new("Name").color(palette.text_muted()));
        });
        let mut name = plan.name.clone();
        let typed = cell(ui, ui.available_width(), BOX, |ui| {
            field(ui, |ui| {
                ui.add(boxed(&mut name).desired_width(f32::INFINITY))
            })
        });
        if typed.changed() {
            edits.push(StrategyEdit::Rename(name));
        }
    });
    ui.add_space(6.0);
    line(ui, 14.0, |ui| {
        for (label, width) in [
            ("", LABEL),
            ("Close", SHARE),
            ("Stop", WIDE),
            ("Target", WIDE),
        ] {
            cell(ui, width, WORDS, |ui| {
                ui.label(egui::RichText::new(label).small().weak());
            });
        }
    });
    for (row, rung) in plan.rows.iter().enumerate() {
        let id = |column: &str| egui::Id::unique(("exit_box", index, row, column));
        line(ui, ROW_HEIGHT, |ui| {
            cell(ui, LABEL, WORDS, |ui| ui.label(format!("Exit {}", row + 1)));
            let share = rung.share_percent.normalize().to_string();
            let typed = cell(ui, SHARE, BOX, |ui| {
                number_box(ui, id("close"), share, "%", "")
            });
            if let Some(text) = typed {
                edits.extend(StrategyEdit::share_typed(row, &text));
            }
            let [stop, target] = [
                ("stop", "No stop", rung.loss_ticks),
                ("target", "No target", rung.gain_ticks),
            ]
            .map(|(column, empty, ticks)| {
                let shown = tick.zip(ticks).map(|(tick, t)| points_text(t, tick));
                cell(ui, WIDE, BOX, |ui| {
                    if tick.is_none() {
                        ui.disable();
                    }
                    number_box(ui, id(column), shown.unwrap_or_default(), "pts", empty)
                })
            });
            let typed = |tick| StrategyEdit::levels_typed(row, rung, stop, target, tick);
            edits.extend(tick.and_then(typed));
            if link(ui, "×", palette.text_muted()) {
                edits.push(StrategyEdit::RemoveRow(row));
            }
        });
    }
    if plan.rows.len() < MAX_ROWS && link(ui, "+ Add exit", palette.accent()) {
        edits.push(StrategyEdit::AddRow);
    }
    // A refused edit is a share past 100 or a distance past the cap.
    let changed = edits
        .into_iter()
        .fold(false, |changed, edit| plan.apply(edit).is_ok() | changed);
    ui.add_space(12.0);
    let plan = plan.clone();
    outcome_card(ui, account, &plan, &symbol, quantity);
    changed
}

/// What the plan does at the ticket's quantity, or what is wrong with it.
fn outcome_card(
    ui: &mut egui::Ui,
    account: &Account,
    plan: &OrderStrategy,
    symbol: &str,
    quantity: Option<Decimal>,
) {
    let palette = theme::get(ui.ctx());
    let quantity = quantity.unwrap_or(Decimal::ONE);
    let legs: Vec<ExitLeg> = match account.plan_preview(plan, quantity) {
        Ok(legs) => legs,
        Err(error) => return problem_card(ui, &error.problem(), &error.fix()),
    };
    card(&palette, palette.border()).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        let head = format!("With {} on {symbol}", contracts(quantity));
        ui.label(egui::RichText::new(head).small().weak());
        if account.points_tick().is_none() {
            ui.label(NO_TICK);
            return;
        }
        for (words, figure) in outcome_lines(&legs) {
            ui.horizontal(|ui| {
                ui.label(words);
                ui.label(egui::RichText::new(figure).monospace().strong());
            });
        }
    });
}

#[cfg(test)]
mod tests;
