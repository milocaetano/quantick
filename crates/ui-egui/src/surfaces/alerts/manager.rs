use super::*;
use egui_phosphor::regular as icons;
use quantick_alerts::{AlertCommand, AlertId, AlertStatus, AlertView, MAX_HISTORY};
use quantick_ui_model::alerts::Removal;

pub(super) fn draw_manager(
    ui: &mut egui::Ui,
    state: &State,
    book: &AlertBook,
    context: Option<&Context>,
    intents: &mut Vec<Intent>,
) {
    ui.horizontal_wrapped(|ui| {
        let mut history = state.history();
        ui.selectable_value(&mut history, false, format!("{} Alerts", icons::BELL));
        ui.selectable_value(&mut history, true, "History");
        if history != state.history() {
            intents.push(Intent::ShowHistory(history));
        }
        if ui
            .add_enabled(
                context.is_some(),
                egui::Button::new(format!("{} + Create", icons::BELL)),
            )
            .on_hover_text("Create an alert for the focused chart")
            .clicked()
            && let Some(context) = context
        {
            intents.push(Intent::Create {
                context: Box::new(context.clone()),
                target: None,
            });
        }
    });
    ui.horizontal(|ui| {
        ui.label("Search");
        let mut search = state.search().to_owned();
        let edit = egui::TextEdit::singleline(&mut search).desired_width(ui.available_width());
        if ui.add(edit).changed() {
            intents.push(Intent::Search(search));
        }
    });
    let mut newest_first = state.newest_first();
    if ui.checkbox(&mut newest_first, "Newest first").changed() {
        intents.push(Intent::NewestFirst(newest_first));
    }
    if !state.history() {
        ui.horizontal_wrapped(|ui| {
            let mut current = state.current_asset();
            ui.selectable_value(&mut current, false, "All assets");
            let chip = ui.selectable_value(&mut current, true, "Current asset");
            if let Some(context) = context {
                chip.on_hover_text(&context.market.symbol);
            }
            if current != state.current_asset() {
                intents.push(Intent::CurrentAsset(current));
            }
        });
    }
    ui.separator();
    let body_height = (ui.ctx().content_rect().height() - 180.0).max(40.0);
    egui::ScrollArea::vertical()
        .id_salt("alert_manager_body")
        .max_height(body_height)
        .show(ui, |ui| {
            if state.history() {
                draw_history(ui, state, book);
            } else {
                draw_rows(ui, state, book, context, intents);
            }
            if let Some(message) = state.error() {
                error(ui, message);
            }
            super::editor::follow_focus(ui);
        });
}
fn draw_rows(
    ui: &mut egui::Ui,
    state: &State,
    book: &AlertBook,
    context: Option<&Context>,
    intents: &mut Vec<Intent>,
) {
    let Ok(views) = book.views() else {
        error(ui, "Alert definitions are unavailable.");
        return;
    };
    let total = views.len();
    let all = named(&views);
    let views = state.listed(views, context.map(|c| c.market.symbol.as_str()));
    if total > 0 {
        draw_bulk_removal(ui, state, named(&views), all, intents);
    }
    if views.is_empty() {
        ui.label(match total {
            0 => "No alerts. Create one for a price or drawing.",
            _ if state.current_asset() => "No alerts for the current asset match.",
            _ => "No alerts match the search.",
        });
    }
    for view in views {
        ui.push_id(view.spec.id.0, |ui| {
            ui.group(|ui| {
                ui.strong(&view.spec.name);
                super::editor::market_label(ui, &view.spec.market);
                ui.label(super::editor::summary(&view.spec, context));
                ui.label(view.status.label());
                let removal = Removal::Row(view.spec.id, view.revision);
                if state.removal() == Some(&removal) {
                    confirm(ui, "Delete this alert? History is kept.", intents);
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    if let Some(command) =
                        status_action(ui, view.status, view.spec.id, view.revision)
                    {
                        intents.push(Intent::Command(Box::new(command)));
                    }
                    if action(ui, icons::PENCIL_SIMPLE, "Edit").clicked() {
                        intents.push(Intent::EditExisting {
                            spec: Box::new(view.spec.clone()),
                            revision: view.revision,
                            context: context.cloned().map(Box::new),
                        });
                    }
                    if action(ui, icons::TRASH, "Delete").clicked() {
                        intents.push(Intent::AskRemoval(removal.clone()));
                    }
                });
            });
        });
    }
}
fn named(views: &[AlertView]) -> Vec<(AlertId, u64)> {
    (views.iter())
        .map(|view| (view.spec.id, view.revision))
        .collect()
}
/// Remove listed and Remove all, each asked inline before it runs. A question
/// whose alerts have changed since it was asked is no longer shown.
fn draw_bulk_removal(
    ui: &mut egui::Ui,
    state: &State,
    listed: Vec<(AlertId, u64)>,
    all: Vec<(AlertId, u64)>,
    intents: &mut Vec<Intent>,
) {
    let (count, total) = (listed.len(), all.len());
    let (listed, all) = (Removal::Listed(listed), Removal::All(all));
    if state.removal() == Some(&listed) && count > 0 {
        let question = format!("Delete {count} listed alerts? History is kept.");
        confirm(ui, &question, intents);
    } else if state.removal() == Some(&all) {
        let question = format!("Delete all {total} alerts? History is kept.");
        confirm(ui, &question, intents);
    } else {
        ui.horizontal_wrapped(|ui| {
            let remove = egui::Button::new(format!("{} Remove listed", icons::TRASH));
            if ui.add_enabled(count > 0, remove).clicked() {
                intents.push(Intent::AskRemoval(listed));
            }
            if action(ui, icons::TRASH, "Remove all").clicked() {
                intents.push(Intent::AskRemoval(all));
            }
        });
    }
}
fn confirm(ui: &mut egui::Ui, question: &str, intents: &mut Vec<Intent>) {
    match crate::widgets::confirm_row(ui, question, "Delete", "") {
        Some(true) => intents.push(Intent::ConfirmRemoval),
        Some(false) => intents.push(Intent::KeepRemoval),
        None => {}
    }
}
fn draw_history(ui: &mut egui::Ui, state: &State, book: &AlertBook) {
    let Ok(mut events) = book.history(0, MAX_HISTORY) else {
        error(ui, "Alert history is unavailable.");
        return;
    };
    let needle = state.search().to_lowercase();
    events.retain(|event| event.spec.name.to_lowercase().contains(&needle));
    if state.newest_first() {
        events.reverse();
    }
    if events.is_empty() {
        ui.label("No alert events yet.");
    }
    for event in events {
        ui.push_id(event.sequence, |ui| {
            ui.group(|ui| {
                ui.strong(&event.spec.name);
                super::editor::market_label(ui, &event.spec.market);
                ui.label(format!(
                    "{} · {} · Price {}",
                    event.spec.market.symbol, event.spec.market.aggregation, event.price
                ));
                ui.label(format!(
                    "Received {} UTC · {:?}",
                    quantick_engine::civil::fmt_offset_minute(
                        event.utc_ms,
                        quantick_engine::civil::TzOffset::new(0)
                    ),
                    event.delivery
                ));
                ui.label(&event.spec.message);
                ui.label(format!(
                    "Definition revision {} · Event {}",
                    event.definition_revision, event.sequence
                ));
            });
        });
    }
}
pub(super) fn status_action(
    ui: &mut egui::Ui,
    status: AlertStatus,
    id: AlertId,
    expected_revision: u64,
) -> Option<AlertCommand> {
    let (icon, label, command) = match status {
        AlertStatus::Paused => (
            icons::PLAY,
            "Resume",
            AlertCommand::Resume {
                id,
                expected_revision,
            },
        ),
        AlertStatus::Completed => (
            icons::PLAY,
            "Rearm",
            AlertCommand::Rearm {
                id,
                expected_revision,
            },
        ),
        AlertStatus::Expired => {
            ui.add_enabled(false, egui::Button::new("Expired"))
                .on_disabled_hover_text("Edit the expiration before monitoring again.");
            return None;
        }
        _ => (
            icons::PAUSE,
            "Pause",
            AlertCommand::Pause {
                id,
                expected_revision,
            },
        ),
    };
    action(ui, icon, label).clicked().then_some(command)
}
