//! The Discipline window: presets, each rule's switch and number, the loss
//! basis, the mode, and Save. The draft and its save are
//! `quantick_ui_model::discipline::RulesForm`'s, which edits through the
//! lock's one edit (`trade.lock.set` runs the same); this file paints it.
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::trading_lock::{LockHandle, LockRules, Preset};
use quantick_ui_model::discipline::{self, Part, RulesForm, Tone};

/// Bring the window up on the rules the next session starts with.
pub(in crate::app) fn open(window: &mut Option<RulesForm>, lock: &LockHandle) {
    *window = Some(RulesForm::open(lock));
}

/// Paint the window while `window` holds its draft; the rules a Save asks
/// for, once they read, for the caller to keep.
pub(in crate::app) fn draw(
    window: &mut Option<RulesForm>,
    ctx: &egui::Context,
) -> Option<LockRules> {
    let form = window.as_mut()?;
    let (mut open, mut save) = (true, false);
    egui::Window::new("Discipline")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| save = paint(ui, form));
    if !open {
        *window = None;
        return None;
    }
    if !save {
        return None;
    }
    form.rules().map_err(|error| form.error = Some(error)).ok()
}

/// The form; `true` when Save was pressed.
fn paint(ui: &mut egui::Ui, form: &mut RulesForm) -> bool {
    let palette = crate::theme::get(ui.ctx());
    let faint = |text: &str| {
        egui::RichText::new(text)
            .small()
            .color(palette.text_muted())
    };
    ui.label(faint("PRESET"));
    ui.horizontal(|ui| {
        let current = form.preset();
        for preset in Preset::ALL {
            if ui
                .selectable_label(current == Some(preset), preset.label())
                .clicked()
            {
                form.apply(preset);
            }
        }
        let _ = ui.selectable_label(current.is_none(), "Custom");
        ui.label(faint(current.map_or("your own numbers", Preset::summary)));
    });
    ui.separator();
    ui.label(faint("RULES"));
    for row in form.rows() {
        ui.horizontal_wrapped(|ui| {
            let mut on = row.enabled;
            if ui.checkbox(&mut on, "").changed() {
                form.set_enabled(row.rule, on);
            }
            for part in row.parts {
                match *part {
                    Part::Words(words) => _ = ui.label(words),
                    Part::Number(field) => {
                        let edit = egui::TextEdit::singleline(form.text_mut(field));
                        ui.add(edit.desired_width(56.0));
                    }
                    Part::Basis => basis(ui, form),
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_space(24.0);
            ui.label(faint(row.hint));
        });
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label("When a rule trips");
        for (mode, words) in discipline::MODES {
            if ui.selectable_label(form.mode() == mode, words).clicked() {
                form.set_mode(mode);
            }
        }
        ui.add_space(16.0);
        ui.label(faint(discipline::ROUTES_NOTE));
    });
    if let Some(error) = &form.error {
        let [r, g, b] = Tone::Near.rgb(palette.resolved.dark).unwrap_or_default();
        ui.colored_label(egui::Color32::from_rgb(r, g, b), error);
    }
    ui.horizontal(|ui| {
        ui.label(faint(&format!("{} {}", icons::LOCK, discipline::FOOTER)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.button("Save").clicked()
        })
        .inner
    })
    .inner
}

/// The loss basis picker.
fn basis(ui: &mut egui::Ui, form: &mut RulesForm) {
    egui::ComboBox::from_id_salt("discipline-loss-basis")
        .selected_text(discipline::basis(form.basis()))
        .show_ui(ui, |ui| {
            for basis in discipline::BASES {
                let chosen = form.basis() == basis;
                if ui
                    .selectable_label(chosen, discipline::basis(basis))
                    .clicked()
                {
                    form.set_basis(basis);
                }
            }
        });
}
