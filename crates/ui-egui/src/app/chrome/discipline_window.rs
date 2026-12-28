//! The Discipline window: presets, each rule's switch and number, the loss
//! basis, the mode, and Save. The draft and what an answer makes of it are
//! `quantick_ui_model::discipline::RulesForm`'s; this file paints it and
//! sends its calls.
use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_paper::error::PaperError;
use quantick_paper::plugin_api::notices::Reply;
use quantick_paper::plugin_api::top_bar::Tone;
use quantick_paper::route::Actor;
use quantick_paper::trading_lock::Preset;
use quantick_ui_model::discipline::{self, Change, Part, RulesForm};
use quantick_ui_model::error::ModelError;
use quantick_ui_model::lamps::rgb;

use crate::app::{GatewayPort as _, QuantickApp};
use quantick_control_handlers::{notify, trade_lock};
use quantick_control_wire::command::Invoke;
use quantick_control_wire::windows::DISCIPLINE;
use quantick_shell_runtime::hand_calls::{Hand as _, toast_refusal};

/// How far down the unreadable-rules banner hangs.
const BANNER_TOP: f32 = 96.0;
/// Where the window first opens: clear of that banner's Restore, with room
/// for the reason of a refusal. A window the trader moved stays.
const DEFAULT_POSITION: [f32; 2] = [16.0, BANNER_TOP + 128.0];

/// `QUANTICK_DISCIPLINE=card` and `QUANTICK_WINDOW`'s windows, before the
/// toolbar draws so the card paints this frame.
#[cfg(any(feature = "harness", test))]
pub(in crate::app) fn harness(window: &mut QuantickApp, ctx: &egui::Context) {
    if window.chrome.harness.take_discipline_card() {
        egui::Popup::open_id(ctx, crate::toolbar::lamps::card_id("trading-lock"));
    }
    let acts = window.chrome.harness.take_windows();
    for act in acts {
        _ = quantick_shell_runtime::hand_calls::window_act(window.as_window(), act);
    }
}

/// Open on the next session's rules once asked, paint the window and send
/// what its Lock now and Save asked for as the hand's `trade.lock.lock_now`
/// and `trade.lock.set`.
pub(in crate::app) fn settle(window: &mut QuantickApp, ctx: &egui::Context) {
    if window.chrome.windows.remove(DISCIPLINE) {
        window.chrome.discipline = Some(RulesForm::open(&window.runtime.lock.handle));
    }
    unreadable(window, ctx);
    let save = draw(&mut window.chrome.discipline, ctx);
    let Some(mut form) = window.chrome.discipline.take() else {
        return;
    };
    if std::mem::take(&mut form.edited) {
        window.chrome.restore_refused = None;
    }
    if std::mem::take(&mut form.lock_now) {
        let answer = window.as_window().invoke(trade_lock::lock_now());
        _ = toast_refusal(window.as_window(), answer);
    }
    let lock = window.runtime.lock.handle.clone();
    let saved = save
        && form.save(&lock, |rules| {
            let call = trade_lock::set_rules(rules.clone());
            send(window, call, || lock.set_rules(rules))
        });
    if !saved {
        window.chrome.discipline = Some(form);
    }
}

/// The trader pressed a button of the strip's `question`: `plugin.notice.answer`.
pub(in crate::app) fn answer(window: &mut QuantickApp, question: &str, yes: bool) {
    let refused = if signs(window) {
        let call = quantick_control_handlers::plugin_notice::answer(question, yes);
        window.as_window().invoke(call).err().map(|why| why.message)
    } else {
        let reply = if yes { Reply::Yes } else { Reply::No };
        let answered = (window.active_tab_mut().paper).answer_lock_question(question, reply);
        answered.err().map(|why| why.to_string())
    };
    if let Some(why) = refused {
        notify::toast(window.as_window(), why);
    }
}

/// Whether there is a control access to send a call of the hand's through.
fn signs(window: &mut QuantickApp) -> bool {
    let access = window.gateway_slot().as_ref();
    access.is_some_and(|access| access.seat().identity().is_some())
}

/// Send `call` as the trader's hand. Only a window with no control access to
/// send it through runs `by_hand` on the lock instead: a refusal is final.
/// That way leaves no journal row, for the journal and the name it signs
/// with are the control access's own.
fn send(
    window: &mut QuantickApp,
    call: Invoke,
    by_hand: impl FnOnce() -> Result<(), PaperError>,
) -> Result<(), ModelError> {
    if signs(window) {
        let answer = window.as_window().invoke(call);
        return answer
            .map(drop)
            .map_err(|refused| ModelError::host(refused.message));
    }
    by_hand().map_err(|error| ModelError::invalid(error.to_string()))
}

/// The unreadable-rules banner; Restore is `trade.lock.restore_last_good`.
fn unreadable(window: &mut QuantickApp, ctx: &egui::Context) {
    let lock = window.runtime.lock.handle.clone();
    let refused = &mut window.chrome.restore_refused;
    let Some(banner) = discipline::UnreadableBanner::read(&lock) else {
        *refused = None;
        return;
    };
    let area = egui::Area::new(egui::Id::unique(quantick_ui_model::lock_strip::BANNER_AREA));
    let area = area.anchor(egui::Align2::CENTER_TOP, [0.0, BANNER_TOP]);
    let shown = area.show(ctx, |ui| banner_body(ui, &banner, refused.as_deref()));
    let [restore, settings] = shown.inner;
    if restore {
        let change = Change::of(&lock, || {
            send(window, trade_lock::restore(), || {
                lock.restore_last_good(Actor::Trader)
            })
        });
        if change == Change::Unread {
            notify::toast(window.as_window(), discipline::RESTORE_UNREAD.to_owned());
        }
        let chrome = &mut window.chrome;
        if let Change::Refused(why) = change {
            chrome.restore_refused = Some(format!("{}: {why}", discipline::NOT_RESTORED));
        } else if let Some(form) = &mut chrome.discipline {
            *form = RulesForm::open(&lock);
        }
    }
    if settings {
        window.chrome.discipline = Some(RulesForm::open(&lock));
    }
}

/// The banner's words on the locked red, and why the last Restore was
/// refused; which of its actions was pressed.
fn banner_body(
    ui: &mut egui::Ui,
    banner: &discipline::UnreadableBanner,
    refused: Option<&str>,
) -> [bool; 2] {
    use discipline::unreadable::{RESTORE, SETTINGS};
    let [r, g, b] = rgb(Tone::Stop, ui.visuals().dark_mode).unwrap_or_default();
    let frame = egui::Frame::popup(ui.style()).fill(egui::Color32::from_rgb(r, g, b));
    let ink = egui::Color32::WHITE;
    let body = frame.show(ui, |ui| {
        ui.label(egui::RichText::new(&banner.text).strong().color(ink));
        if let Some(refused) = refused {
            ui.label(egui::RichText::new(refused).color(ink));
        }
        ui.horizontal(|ui| {
            let restore = banner.restore && ui.button(RESTORE).clicked();
            [restore, ui.button(SETTINGS).clicked()]
        })
    });
    body.inner.inner
}

/// Paint the window while `window` holds its draft; `true` when Save was
/// pressed.
fn draw(window: &mut Option<RulesForm>, ctx: &egui::Context) -> bool {
    let Some(form) = window else {
        return false;
    };
    let (mut open, mut save) = (true, false);
    egui::Window::new("Discipline")
        .open(&mut open)
        .default_pos(DEFAULT_POSITION)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| save = paint(ui, form));
    if !open {
        *window = None;
    }
    save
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
            for part in row.row.parts {
                match *part {
                    Part::Words(words) => _ = ui.label(words),
                    Part::Number(field) => {
                        let edit = egui::TextEdit::singleline(form.text_mut(field));
                        if ui.add(edit.desired_width(56.0)).changed() {
                            form.touched();
                        }
                    }
                    // The rows' one choice, which the form's test holds.
                    Part::Choice(_) => basis(ui, form),
                    Part::Flag(key, words) => {
                        let flag = form.flag_mut(key);
                        if flag.is_some_and(|on| ui.checkbox(on, words).changed()) {
                            form.touched();
                        }
                    }
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_space(24.0);
            ui.label(faint(row.row.hint));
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
        let [r, g, b] = rgb(Tone::Near, palette.resolved.dark).unwrap_or_default();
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
        .selected_text(form.basis().words())
        .show_ui(ui, |ui| {
            for basis in discipline::BASES {
                let chosen = form.basis() == basis;
                if ui.selectable_label(chosen, basis.words()).clicked() {
                    form.set_basis(basis);
                }
            }
        });
}
