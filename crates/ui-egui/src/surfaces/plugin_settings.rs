//! The form of a plugin's settings in the drawer: painting and input. What its
//! fields hold, what Save sends and the words are
//! `quantick_ui_model::plugin_settings_form`.

use eframe::egui::{self, Sense, accesskit, vec2};
use quantick_ui_model::plugin_settings_form as model;
use quantick_ui_model::plugin_settings_form::{Ask, Draft, Field, SecretText, SettingsForm};

use crate::theme;

/// Between the centres of two dots of a secret, and a dot's radius.
const DOT_STEP: f32 = 9.0;
const DOT_RADIUS: f32 = 3.0;

pub(super) fn show(ui: &mut egui::Ui, form: &mut SettingsForm) {
    let palette = theme::get(ui.ctx());
    let id = egui::Id::unique(("plugin-settings", &form.plugin));
    egui::Panel::bottom(id.with("foot")).show(ui, |ui| foot(ui, form));
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.strong(format!("{} settings", form.name));
            for problem in &form.problems {
                ui.colored_label(palette.warn(), problem);
            }
            let moved = form.moved();
            if moved {
                ui.colored_label(palette.warn(), model::REENTER);
            }
            let mut ask = None;
            let (advanced, plain): (Vec<&mut Field>, Vec<&mut Field>) =
                (form.fields.iter_mut()).partition(|field| field.view.advanced);
            for field in plain {
                draw_field(ui, id, field, moved, &mut ask);
            }
            if !advanced.is_empty() {
                let wanted = advanced
                    .iter()
                    .any(|field| field.error.is_some() || field.asked(moved));
                egui::CollapsingHeader::new("Advanced")
                    .id_salt(id.with("advanced"))
                    .open(wanted.then_some(true))
                    .show(ui, |ui| {
                        for field in advanced {
                            draw_field(ui, id, field, moved, &mut ask);
                        }
                    });
            }
            form.ask = form.ask.or(ask);
        });
}

fn foot(ui: &mut egui::Ui, form: &mut SettingsForm) {
    let palette = theme::get(ui.ctx());
    ui.add_space(4.0);
    if let Some(said) = &form.said {
        ui.label(said);
    }
    if form.fields.iter().any(|field| field.error.is_some()) {
        ui.colored_label(palette.warn(), "Nothing was sent: see the fields above.");
    }
    ui.colored_label(palette.text_muted(), form.on_save());
    ui.horizontal(|ui| {
        for (label, ask) in [("Save", Ask::Save), ("Cancel", Ask::Cancel)] {
            let button = ui.button(label);
            if button.clicked() {
                form.ask = Some(ask);
                ui.ctx().request_repaint();
            }
            escape(ui, &button, &mut form.ask);
        }
    });
}

/// Escape on a widget of the form cancels it, as in the other forms.
fn escape(ui: &egui::Ui, widget: &egui::Response, ask: &mut Option<Ask>) {
    let pressed =
        |input: &mut egui::InputState| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    if widget.lost_focus() && ui.input_mut(pressed) {
        *ask = Some(Ask::Cancel);
        ui.ctx().request_repaint();
    }
}

fn draw_field(
    ui: &mut egui::Ui,
    form: egui::Id,
    field: &mut Field,
    moved: bool,
    ask: &mut Option<Ask>,
) {
    let palette = theme::get(ui.ctx());
    let id = form.with(&field.view.key);
    ui.add_space(8.0);
    let label = ui.label(field.title()).id;
    let enter = ui.input(|input| input.key_pressed(egui::Key::Enter));
    let default = field.default_words();
    let hint = field.hint();
    let saved = field.saved();
    let (secret_set, inherited) = (field.secret_set(), field.inherited());
    let state = field.secret_state(moved);
    let mut changed = false;
    match &mut field.draft {
        Draft::Text { now, .. } => {
            let text = egui::TextEdit::singleline(now)
                .id(id)
                .desired_width(f32::INFINITY);
            let text = ui.add(text).labelled_by(label);
            changed = text.changed();
            if text.lost_focus() && enter {
                *ask = Some(Ask::Save);
                ui.ctx().request_repaint();
            }
            escape(ui, &text, ask);
        }
        Draft::Switch { now, .. } => {
            let fallback = default.as_deref() == Some("on");
            let mut on = now.unwrap_or(fallback);
            ui.horizontal(|ui| {
                let word = if on { "on" } else { "off" };
                let switch = ui.checkbox(&mut on, word).labelled_by(label);
                if switch.changed() {
                    (*now, changed) = (Some(on), true);
                }
                escape(ui, &switch, ask);
                if saved && now.is_some() && ui.small_button("Clear").clicked() {
                    (*now, changed) = (None, true);
                }
            });
        }
        Draft::Choice { now, .. } => {
            ui.horizontal_wrapped(|ui| {
                let picked = now.as_deref().or(default.as_deref()).unwrap_or("not set");
                let list = crate::menus::button(ui, egui::Button::new(picked).wrap(), |ui| {
                    for choice in &field.view.choices {
                        if ui.button(choice).clicked() {
                            (*now, changed) = (Some(choice.clone()), true);
                            ui.close();
                        }
                    }
                });
                escape(ui, &list.response.labelled_by(label), ask);
                if saved && now.is_some() && ui.small_button("Clear").clicked() {
                    (*now, changed) = (None, true);
                }
            });
        }
        Draft::Secret { typed, remove } => {
            let mut cleared = false;
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(palette.text_muted(), state);
                if secret_set && !inherited && ui.small_button("Clear").clicked() {
                    (*remove, changed, cleared) = (!*remove, true, true);
                    typed.clear();
                }
            });
            let length = typed.chars();
            let text = secret_field(ui, id, typed, &field.view.label);
            if typed.chars() != length {
                (*remove, changed) = (false, true);
            }
            if cleared {
                // The keyboard goes on into the field, not to the window.
                ui.memory_mut(|memory| memory.request_focus(id));
            }
            if text.has_focus() && enter {
                *ask = Some(Ask::Save);
                ui.ctx().request_repaint();
            }
            escape(ui, &text, ask);
        }
    }
    if let Some(hint) = hint {
        ui.colored_label(palette.text_muted(), hint);
    }
    if changed {
        field.error = None;
    }
    if let Some(error) = &field.error {
        ui.colored_label(palette.warn(), format!("{}: {error}", field.view.label));
    }
}

/// A secret's own field, not a `TextEdit`, which would keep the text in its
/// undo history. It draws dots, and takes what is typed or pasted out of this
/// pass's input, wiped. Nothing is copied from it.
fn secret_field(
    ui: &mut egui::Ui,
    id: egui::Id,
    text: &mut SecretText,
    label: &str,
) -> egui::Response {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let field = ui.interact(rect, id, Sense::click());
    // Empty: the window's type-ahead takes a widget with this state for a text field.
    egui::text_edit::TextEditState::default().store(ui.ctx(), id);
    if field.clicked() {
        field.request_focus();
    }
    // Not `Response::has_focus`, false while the window is not in front.
    let focused = ui.memory(|memory| memory.has_focus(id));
    if focused {
        // Arrows stay in the field, as in a `TextEdit`: they would move the
        // keyboard to a widget that takes the next letters as commands.
        let arrows = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|memory| memory.set_focus_lock_filter(id, arrows));
        ui.input_mut(|input| take_typing(input, text));
        ui.output_mut(|output| {
            output.ime = Some(egui::output::IMEOutput {
                purpose: egui::IMEPurpose::Password,
                rect,
                cursor_rect: rect,
                should_interrupt_composition: false,
            });
        });
    }
    let visuals = ui.visuals();
    let edge = match focused {
        true => visuals.selection.stroke,
        false => visuals.widgets.noninteractive.bg_stroke,
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, visuals.text_edit_bg_color());
    painter.rect_stroke(rect, 3.0, edge, egui::StrokeKind::Inside);
    let fits = ((rect.width() - 16.0) / DOT_STEP).max(0.0) as usize;
    let dots = text.chars().min(fits);
    let start = rect.left() + 8.0;
    let end = start + DOT_STEP * dots as f32;
    if text.all_selected() {
        let selected =
            egui::Rect::from_x_y_ranges(start - 2.0..=end + 2.0, rect.shrink(3.0).y_range());
        painter.rect_filled(selected, 2.0, visuals.selection.bg_fill);
    }
    for dot in 0..dots {
        let centre = egui::pos2(start + DOT_STEP * (dot as f32 + 0.5), rect.center().y);
        painter.circle_filled(centre, DOT_RADIUS, visuals.text_color());
    }
    if focused {
        let caret = rect.shrink(4.0).y_range();
        painter.vline(end + 1.0, caret, visuals.text_cursor.stroke);
    }
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(accesskit::Role::PasswordInput);
        node.set_label(format!("{label}, password"));
    });
    field
}

/// Move this pass's typing into `text`, wiping the events that carried it.
fn take_typing(input: &mut egui::InputState, text: &mut SecretText) {
    use egui::{Event, ImeEvent, Key};
    input.events.retain_mut(|event| match event {
        Event::Text(typed) | Event::Paste(typed) | Event::Ime(ImeEvent::Commit(typed)) => {
            text.absorb(typed);
            false
        }
        Event::Ime(ImeEvent::Preedit { text: typed, .. }) => {
            model::wipe(typed);
            false
        }
        Event::Key {
            key: Key::Backspace,
            pressed: true,
            ..
        } => {
            text.backspace();
            false
        }
        Event::Key {
            key: Key::Delete,
            pressed: true,
            ..
        } => {
            if text.all_selected() {
                text.clear();
            }
            false
        }
        Event::Key {
            key: Key::A,
            pressed: true,
            modifiers,
            ..
        } if modifiers.command => {
            text.select_all();
            false
        }
        Event::Copy | Event::Cut => false,
        _ => true,
    });
    // The frame keeps a second copy of every event.
    for event in &mut input.raw.events {
        if let Event::Text(typed)
        | Event::Paste(typed)
        | Event::Ime(ImeEvent::Commit(typed) | ImeEvent::Preedit { text: typed, .. }) = event
        {
            model::wipe(typed);
        }
    }
}

#[cfg(test)]
#[path = "plugin_settings_tests.rs"]
mod tests;
