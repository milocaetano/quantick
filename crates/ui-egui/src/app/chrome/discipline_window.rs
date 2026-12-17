//! The Discipline window: presets, each rule's switch and number, the loss
//! basis, the mode, and Save. The draft and its save are
//! `quantick_ui_model::discipline::RulesForm`'s, which edits through the
//! lock's one edit (`trade.lock.set` runs the same); this file paints it.
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::trading_lock::{LockRules, Preset};
use quantick_ui_model::discipline::{self, Part, RulesForm, Tone};

use crate::app::GatewayPort;
use quantick_control_handlers::local_invoke::ActionOrigin;
use quantick_control_wire::windows::DISCIPLINE;

/// `QUANTICK_DISCIPLINE=card` and `QUANTICK_WINDOW`'s windows, before the
/// toolbar draws so the card paints this frame.
#[cfg(any(feature = "scenario-harness", test))]
pub(in crate::app) fn harness(window: &mut impl GatewayPort, ctx: &egui::Context) {
    use quantick_shell_runtime::ui_commands::commands;
    use quantick_ui_model::command::{UiCommand, UiCommandPort as _};
    let calls = window.workspace_calls().bound();
    if calls.chrome.harness.take_discipline_card() {
        egui::Popup::open_id(ctx, crate::toolbar::discipline_signal::card_id());
    }
    let acts = calls.chrome.harness.take_windows();
    for act in acts {
        _ = commands(window.as_window()).send(UiCommand::Window(act));
    }
}

/// Open on the next session's rules once asked, paint the window and keep
/// what its Save asked for. The hand's Save is
/// `trade.lock.set`, so it journals alike; without control access the form
/// saves through the lock itself.
pub(in crate::app) fn settle(window: &mut impl GatewayPort, ctx: &egui::Context) {
    let calls = window.workspace_calls();
    if calls.chrome.windows.remove(DISCIPLINE) {
        calls.chrome.discipline = Some(RulesForm::open(&calls.runtime.lock.handle));
    }
    unreadable(window, ctx);
    let rules = draw(&mut window.workspace_calls().chrome.discipline, ctx);
    let form = window.workspace_calls().chrome.discipline.as_mut();
    if form.is_some_and(|form| std::mem::take(&mut form.lock_now)) {
        let tab = window.workspace_calls().runtime.active_tab_mut();
        tab.paper
            .send(quantick_session::paper::TradeCommand::LockNow);
    }
    let Some(rules) = rules else {
        return;
    };
    let id = quantick_control_wire::trade_lock::SET_CAPABILITY_ID;
    let (human, input) = (ActionOrigin::Human, serde_json::json!({ "rules": rules }));
    let called = window.control_action(id, 1, human, input).is_ok();
    let calls = window.workspace_calls();
    let (form, lock) = (&mut calls.chrome.discipline, &calls.runtime.lock.handle);
    if called || form.as_mut().is_some_and(|form| form.save(lock)) {
        *form = None;
    }
}

/// The unreadable-rules banner; Restore is `trade.lock.restore_last_good`.
fn unreadable(window: &mut impl GatewayPort, ctx: &egui::Context) {
    let lock = window.workspace_calls().runtime.lock.handle.clone();
    let Some(banner) = discipline::UnreadableBanner::read(&lock) else {
        return;
    };
    let area = egui::Area::new(egui::Id::unique("lock-unreadable"));
    let area = area.anchor(egui::Align2::CENTER_TOP, [0.0, 96.0]);
    let [restore, settings] = area.show(ctx, |ui| banner_body(ui, &banner)).inner;
    let id = quantick_control_wire::trade_lock::RESTORE_CAPABILITY_ID;
    let (human, input) = (ActionOrigin::Human, serde_json::json!({}));
    let called = restore && window.control_action(id, 1, human, input).is_ok();
    if restore && !called {
        _ = lock.restore_last_good(quantick_paper::route::Actor::Trader);
    }
    if settings {
        window.workspace_calls().chrome.discipline = Some(RulesForm::open(&lock));
    }
}

/// The banner's words on the locked red; which of its actions was pressed.
fn banner_body(ui: &mut egui::Ui, banner: &discipline::UnreadableBanner) -> [bool; 2] {
    use discipline::unreadable::{RESTORE, SETTINGS};
    let [r, g, b] = Tone::Locked.rgb(ui.visuals().dark_mode).unwrap_or_default();
    let frame = egui::Frame::popup(ui.style()).fill(egui::Color32::from_rgb(r, g, b));
    let ink = egui::Color32::WHITE;
    let body = frame.show(ui, |ui| {
        ui.label(egui::RichText::new(&banner.text).strong().color(ink));
        ui.horizontal(|ui| {
            let restore = banner.restore && ui.button(RESTORE).clicked();
            [restore, ui.button(SETTINGS).clicked()]
        })
    });
    body.inner.inner
}

/// Paint the window while `window` holds its draft; the rules a Save asks
/// for, once they read, for the caller to keep.
fn draw(window: &mut Option<RulesForm>, ctx: &egui::Context) -> Option<LockRules> {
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
    form.rules()
        .map_err(|error| form.error = Some(error.to_string()))
        .ok()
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
                    Part::Flag(key, words) => {
                        _ = form.flag_mut(key).map(|on| ui.checkbox(on, words))
                    }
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
    // The footer on its own line: a button beside it covers its end.
    ui.label(faint(&format!("{} {}", icons::LOCK, discipline::FOOTER)));
    ui.horizontal(|ui| {
        let lock = ui.button(discipline::LOCK_NOW);
        form.lock_now |= lock.on_hover_text(discipline::LOCK_NOW_HOVER).clicked();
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
