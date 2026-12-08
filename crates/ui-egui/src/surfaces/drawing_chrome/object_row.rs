//! One row of the drawn-objects window, painted from the projection the
//! chart's right-click "objects" submenu reads too, so the two read and act
//! alike.
//!
//! A click only becomes an [`ObjectAction`] naming the object; the host turns
//! it into the same ask the submenu's click makes, so no lock or delete rule
//! is re-implemented here.

use eframe::egui;
use quantick_chart_interaction::pane::ObjectAction;
use quantick_chart_interaction::pane_menu::{ObjectFact, object_chips};

use crate::theme;

/// Draw `row`: the name, its chips and the per-object actions. Returns the
/// action clicked, and the test-only trace of the action buttons.
pub(crate) fn object_row(
    ui: &mut egui::Ui,
    row: &ObjectFact,
) -> (Option<ObjectAction>, Vec<(&'static str, egui::Rect)>) {
    let palette = theme::get(ui.ctx());
    let id = row.id;
    let mut action = None;
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut rects = Vec::new();
    ui.horizontal(|ui| {
        let mut label = egui::RichText::new(&row.name);
        if row.hidden {
            label = label.weak();
        }
        if ui.selectable_label(row.selected, label).clicked() {
            action = Some(ObjectAction::Select(id));
        }
        for chip in object_chips(row) {
            let mut text = egui::RichText::new(chip.label).small();
            if chip.amber {
                text = text.color(palette.amber());
            }
            if chip.support {
                text = text.color(palette.text_support());
            }
            let response = ui.label(text);
            if let Some(hint) = chip.hint {
                response.on_hover_text(hint);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut button = |label: &'static str, text: &str, clicked: ObjectAction| {
                let response = ui.small_button(text);
                #[cfg(test)]
                rects.push((label, response.rect));
                #[cfg(not(test))]
                let _ = label;
                if response.clicked() {
                    action = Some(clicked);
                }
            };
            button("Delete", "Delete", ObjectAction::Delete(id));
            button("Front", "Front", ObjectAction::BringToFront(id));
            let lock = if row.locked { "Unlock" } else { "Lock" };
            button("Lock", lock, ObjectAction::ToggleLocked(id));
            let eye = if row.hidden { "Show" } else { "Hide" };
            button("Eye", eye, ObjectAction::ToggleHidden(id));
        });
    });
    (action, rects)
}

/// The count-bearing gate (audit M7): deleting everything is one command, but
/// never one stray click — and locked objects go too, which the question says
/// out loud. `Some(true)` deletes, `Some(false)` keeps, `None` is unanswered.
pub(crate) fn delete_all_question(ui: &mut egui::Ui, count: usize) -> Option<bool> {
    let mut answer = None;
    ui.horizontal(|ui| {
        ui.label(format!("Delete all {count} drawing(s), locked included?"));
        if ui.button("Delete all").clicked() {
            answer = Some(true);
        }
        if ui.button("Keep").clicked() {
            answer = Some(false);
        }
    });
    answer
}
