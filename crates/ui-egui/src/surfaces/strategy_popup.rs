//! Paint the strategy form and emit field intents; bank IO stays host-owned.
use super::{SurfaceEnv, SurfaceResponse, ViewContext};
use crate::theme;
use eframe::egui;
use quantick_stores::strategy_bank::{STRATEGIES_FILE, StrategyBank};
use quantick_strategy::presets::{self, Kind, PRESET_FIELDS, PresetField};
use quantick_strategy::sound::{AlertSound, SoundCategory};
use quantick_ui_model::{
    UpdateSession,
    strategy_popup::{Effects, Field, Intent, Model},
};

type Session<'a> = UpdateSession<'a, Model>;
pub(crate) type StrategyPopupSurface = super::Adapter<Model, View>;
const ARM_DIALOG_BODY_SCREEN_FRACTION: f32 = 0.45;
const ARM_DIALOG_MIN_BODY_PT: f32 = 200.0;
const DELETE_HOVER: &str = "remove it from the bank; the form keeps its values";
pub(crate) struct View {
    pub bank: StrategyBank,
    initialized: bool,
}
impl Default for View {
    fn default() -> Self {
        Self {
            bank: StrategyBank::load_from(crate::store_home::path(STRATEGIES_FILE)),
            initialized: false,
        }
    }
}
/// The open dialog; only painted while it is open (`paint_updated` returns
/// early otherwise), and a paint pass cannot close it.
#[allow(
    clippy::expect_used,
    reason = "the dialog is painted only while open, and a paint pass cannot close it"
)]
fn popup<'a>(session: &'a Session<'_>) -> &'a quantick_ui_model::strategy_popup::Popup {
    session.state().popup().expect("painted open dialog")
}
fn form<'a>(session: &'a Session<'_>) -> &'a presets::StoredPreset {
    &popup(session).form
}
fn is_on(session: &Session<'_>, key: &str) -> bool {
    PresetField::by_key(key).is_some_and(|row| row.is_on(form(session)))
}
/// A two-way row of the preset table as a checkbox; its new state when clicked.
fn switch_row(ui: &mut egui::Ui, session: &Session<'_>, key: &str) -> Option<bool> {
    let row = PresetField::by_key(key)?;
    let mut on = row.is_on(form(session));
    let response = ui.checkbox(&mut on, row.label);
    let response = if row.hint.is_empty() {
        response
    } else {
        response.on_hover_text(row.hint)
    };
    response.changed().then_some(on)
}
/// A counted row of the preset table as a drag value within its range.
fn count_row(ui: &mut egui::Ui, session: &mut Session<'_>, key: &'static str) {
    let Some((row, range)) = PresetField::by_key(key).and_then(|row| Some((row, row.range()?)))
    else {
        return;
    };
    let mut value = row.text(form(session)).parse().unwrap_or(*range.start());
    if ui
        .add(egui::DragValue::new(&mut value).range(range))
        .changed()
    {
        session.update(Intent::Edit(Field::Text(key, value.to_string())));
    }
}
pub(crate) fn effects(effects: Effects) -> SurfaceResponse {
    SurfaceResponse::effect_if(
        effects.arm.is_some() || effects.test_alert.is_some(),
        super::HostEffect::StrategyPopup(effects),
    )
}
impl super::View<Model> for View {
    fn id(&self) -> &'static str {
        "strategy-popup"
    }
    fn paint_updated(
        &mut self,
        session: &mut Session<'_>,
        target: &mut ViewContext<'_>,
        env: Option<&SurfaceEnv<'_>>,
    ) {
        let Some(env) = env else {
            return;
        };
        let seen = (env.active_tab, env.counted_bar_sides, env.alert_failure);
        if let Some(observe) = session.state().observe(seen) {
            session.update(observe);
        }
        if !session.state().is_open() {
            return;
        }
        if !self.initialized {
            session.update(Intent::BankSnapshot(self.bank.rows()));
            self.initialized = true;
        }
        session.with_local_effects(
            &mut |mut effects: Effects| {
                let receipt = effects
                    .bank
                    .take()
                    .map(|effect| effect.apply(&mut self.bank));
                (effects, receipt)
            },
            |session| paint_popup(session, target.context()),
        );
    }
}
fn paint_popup(session: &mut Session<'_>, ctx: &egui::Context) {
    let mut open = true;
    let max_body =
        (ctx.content_rect().height() * ARM_DIALOG_BODY_SCREEN_FRACTION).max(ARM_DIALOG_MIN_BODY_PT);
    egui::Window::new("Arm strategy")
        .default_size(crate::popup::window_size(ctx, egui::vec2(340.0, 420.0)))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, true])
                .max_height(max_body)
                .show(ui, |ui| {
                    preset_row(ui, session);
                    trade_fields(ui, session);
                    ui.separator();
                    alarm_controls(ui, session);
                    ui.separator();
                    bank_row(ui, session);
                });
            footer(ui, session);
        });
    if !open {
        session.update(Intent::Cancel);
    }
}

fn preset_row(ui: &mut egui::Ui, session: &mut Session<'_>) {
    ui.horizontal(|ui| {
        ui.label("preset");
        let current = popup(session).preset_choice.as_deref().unwrap_or("custom");
        egui::ComboBox::from_id_salt("strategy_preset_pick")
            .selected_text(current)
            .show_ui(ui, |ui| {
                for index in 0..session.state().rows().len() {
                    let name = &session.state().rows()[index].0;
                    let picked = popup(session).preset_choice.as_ref() == Some(name);
                    if ui.selectable_label(picked, name).clicked() {
                        session.update(Intent::SelectPreset(name.clone()));
                    }
                }
            });
    });
}
fn bank_row(ui: &mut egui::Ui, session: &mut Session<'_>) {
    // The question takes the row's place: beside the name field it would run
    // out of the dialog, and under it out of the scrolled body.
    if popup(session).confirming_delete
        && let Some(chosen) = &popup(session).preset_choice
    {
        let question = format!("Delete \"{chosen}\"?");
        match crate::widgets::confirm_row(ui, &question, "Delete", DELETE_HOVER) {
            Some(true) => session.update(Intent::DeletePreset),
            Some(false) => session.update(Intent::AskDeletePreset(false)),
            None => {}
        }
        return;
    }
    ui.horizontal(|ui| {
        let mut name = popup(session).save_name.clone();
        if ui
            .add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text("preset name")
                    .desired_width(140.0),
            )
            .changed()
        {
            session.update(Intent::SaveName(name));
        }
        let can_save = !popup(session).save_name.trim().is_empty();
        if ui
            .add_enabled(can_save, egui::Button::new("Save preset"))
            .clicked()
        {
            session.update(Intent::SavePreset);
        }
        if popup(session).preset_choice.is_some()
            && ui
                .button("Delete preset")
                .on_hover_text(DELETE_HOVER)
                .clicked()
        {
            session.update(Intent::AskDeletePreset(true));
        }
    });
}
fn footer(ui: &mut egui::Ui, session: &mut Session<'_>) {
    if let Some(error) = &popup(session).error {
        ui.colored_label(theme::get(ui.ctx()).sell(), error);
    }
    ui.separator();
    let mut intent = None;
    ui.horizontal(|ui| {
        if ui.button("Arm").clicked() {
            intent = Some(Intent::Submit);
        }
        if ui.button("Cancel").clicked() {
            intent = Some(Intent::Cancel);
        }
    });
    if let Some(intent) = intent {
        session.update(intent);
    }
}
fn alarm_controls(ui: &mut egui::Ui, session: &mut Session<'_>) {
    let drop_sound_list_open = session.state().sound_picker_pending();
    session.update(Intent::AlarmSection);
    if let Some(alarm) = switch_row(ui, session, "alarm") {
        session.update(Intent::Edit(Field::Alarm(alarm)));
    }
    if !form(session).alarm {
        session.update(Intent::Edit(Field::Alarm(false)));
        return;
    }
    when_rows(session, ui, session.state().shares_available);
    repeat_row(session, ui);
    // Preserve the pre-selection sound and pre-cut length used by this frame's Test.
    let current = AlertSound::from_token(&form(session).alarm_sound).unwrap_or_default();
    sound_row(session, ui, current, drop_sound_list_open);
    cut_row(session, ui, current);
    if let Some(only) = switch_row(ui, session, "alarm_only") {
        session.update(Intent::Edit(Field::Switch("alarm_only", only)));
    }
    if let Some(reason) = &session.state().alert_failure {
        ui.colored_label(
            theme::get(ui.ctx()).sell(),
            format!("no sound was played: {reason}"),
        );
    }
}
fn when_rows(session: &mut Session<'_>, ui: &mut egui::Ui, shares_available: bool) {
    // A click always writes, so it also repairs a token that does not read.
    let mut share = is_on(session, "alarm_when");
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label("when:");
        if ui
            .selectable_label(!share, "bar closes")
            .on_hover_text("the same instant the strategy itself judges")
            .clicked()
        {
            (share, clicked) = (false, true);
        }
        let share_button = ui.add_enabled(
            shares_available,
            egui::Button::selectable(share, "part-way through the bar"),
        );
        if share_button.clicked() {
            (share, clicked) = (true, true);
        }
        if !shares_available {
            share_button.on_hover_text(
                "this bar rule closes on a condition rather than on a count, so there \
                     is no share of it to wait for — the alarm speaks at the close",
            );
        }
    });
    if clicked {
        session.update(Intent::Edit(Field::AlarmWhen(share)));
    }
    if share {
        ui.horizontal(|ui| {
            ui.label("from");
            count_row(ui, session, "alarm_share_percent");
            ui.label("% of the bar onward").on_hover_text(
                "on a 2000-tick chart at 70%, the alarm starts judging past tick \
                     1400. The bar is still moving, so the signal is marked \"preview\" \
                     — and if it stops qualifying before the close, the chart says so.",
            );
        });
    }
}
fn repeat_row(session: &mut Session<'_>, ui: &mut egui::Ui) {
    // A click always writes, so it also repairs a token that does not read.
    let mut cooldown = is_on(session, "alarm_repeat");
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.label("repeat:");
        if ui
            .selectable_label(!cooldown, "once per bar")
            .on_hover_text("one sound per bar, however many prints agree")
            .clicked()
        {
            (cooldown, clicked) = (false, true);
        }
        if ui.selectable_label(cooldown, "every").clicked() {
            (cooldown, clicked) = (true, true);
        }
        if clicked {
            session.update(Intent::Edit(Field::Switch("alarm_repeat", cooldown)));
        }
        if cooldown {
            count_row(ui, session, "alarm_cooldown_secs");
            ui.label("s").on_hover_text(
                "counted across bars, not reset by one closing — the rule for a \
                     trader who wants a reminder rather than one notice",
            );
        }
    });
}
fn sound_row(
    session: &mut Session<'_>,
    ui: &mut egui::Ui,
    current: AlertSound,
    drop_sound_list_open: bool,
) {
    let mut alarm_sound = form(session).alarm_sound.clone();

    ui.horizontal(|ui| {
        ui.label("sound");
        const SOUND_PICKER_ID: &str = "strategy_alarm_sound";
        /// The shortest the sound list is allowed to be, in points:
        /// a heading and two names, enough to see that it scrolls.
        const SOUND_PICKER_MIN_HEIGHT: f32 = 72.0;
        if drop_sound_list_open {
            // The capture hook's one click: open the list the way the
            // button's own click does. The popup id is the widget id
            // plus "popup", and the widget id is the salt *as an `IdSalt`*
            // under this `Ui` — how `ComboBox::from_id_salt` derives
            // it. The one private detail this hook depends on; a
            // capture that opens nothing is the symptom if egui moves
            // it.
            let button_id = ui.make_persistent_id(egui::IdSalt::new(SOUND_PICKER_ID));
            egui::Popup::open_id(ui.ctx(), button_id.with("popup"));
        }
        // The list scrolls inside the room under the button. egui flips
        // a combo above its button only from the size it remembered
        // last frame, and a thirty-two-row list opened from the last
        // rows of a dialog docked at the window's foot otherwise runs
        // off the screen; a shorter list that scrolls is the honest
        // answer, and the headings keep the scroll short.
        let room_below = ui.ctx().content_rect().bottom()
            - ui.next_widget_position().y
            - ui.spacing().interact_size.y
            - ui.spacing().menu_margin.sum().y;
        // `min` then `max`, not `clamp`: `clamp` asserts its bounds are
        // ordered, and a style whose combo height is under the floor
        // must shorten the list, not crash the dialog.
        let list_height = room_below
            .min(ui.spacing().combo_height)
            .max(SOUND_PICKER_MIN_HEIGHT);
        egui::ComboBox::from_id_salt(SOUND_PICKER_ID)
            .selected_text(current.label())
            .height(list_height)
            .show_ui(ui, |ui| {
                // Grouped under the catalogue's headings: five system
                // beeps, then the clips that behave like alarms, then
                // the ones that behave like a room. A flat list of
                // thirty-two names would make the trader read every
                // row to find the phone.
                for category in SoundCategory::ALL {
                    ui.label(egui::RichText::new(category.label()).small().weak());
                    for sound in AlertSound::in_category(category) {
                        if ui
                            .selectable_label(sound == current, sound.label())
                            .clicked()
                        {
                            alarm_sound = sound.token().to_owned();
                        }
                    }
                }
            });
        if ui
            .button("Test")
            .on_hover_text(
                "play it now, cut where the row below says, so the sound is chosen \
                     with the ears",
            )
            .clicked()
        {
            // Same door as a real alarm, and the same cue — length
            // included — so an audition that cannot be heard reports
            // itself exactly as a missed signal would, and one that can
            // is what the signal will sound like.
            // The speaker is the host's — one sink, shared with every
            // armed instance — so the audition is asked for rather than
            // played here. Same door, same cue, and the same report of a
            // sound that could not be heard.
            session.update(Intent::TestSound { current });
        }
    });
    if alarm_sound != form(session).alarm_sound {
        session.update(Intent::Edit(Field::Text("alarm_sound", alarm_sound)));
    }
}
fn cut_row(session: &mut Session<'_>, ui: &mut egui::Ui, current: AlertSound) {
    ui.horizontal(|ui| {
        let mut cut = form(session).alarm_play_secs.is_some();
        if ui
            .checkbox(&mut cut, "stop after")
            .on_hover_text(
                "cut the sound here rather than letting it run to its end — a nature \
                     clip runs for minutes, and an alarm that outstays its news is one the \
                     trader learns to talk over. Off, the sound plays whole.",
            )
            .changed()
        {
            session.update(Intent::Edit(Field::AlarmCut(cut)));
        }
        if form(session).alarm_play_secs.is_some() {
            count_row(ui, session, "alarm_play_secs");
            ui.label("s");
            if !current.can_be_cut() {
                // Honest rather than silent: the cut is stored and
                // applies the moment a clip is picked, but this sound
                // is one beep the operating system plays whole.
                ui.weak("(a system sound is one beep — the cut applies to the clips)");
            }
        }
    });
}
fn trade_fields(ui: &mut egui::Ui, session: &mut Session<'_>) {
    egui::Grid::new("strategy_trade_fields")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            ui.label("Side");
            ui.horizontal(|ui| {
                let buy = is_on(session, "side");
                if ui.selectable_label(buy, "BUY").clicked() {
                    session.update(Intent::Edit(Field::Switch("side", true)));
                }
                if ui.selectable_label(!buy, "SELL").clicked() {
                    session.update(Intent::Edit(Field::Switch("side", false)));
                }
            });
            ui.end_row();
            let grid_rows = PRESET_FIELDS
                .iter()
                .filter(|row| matches!(row.kind, Kind::Number(_)) || row.key == "window");
            for row in grid_rows {
                ui.label(row.label);
                if !matches!(row.kind, Kind::Number(_)) {
                    count_row(ui, session, row.key);
                    ui.end_row();
                    continue;
                }
                let mut text = row.text(form(session));
                if ui
                    .add(egui::TextEdit::singleline(&mut text).desired_width(70.0))
                    .changed()
                {
                    session.update(Intent::Edit(Field::Text(row.key, text)));
                }
                ui.end_row();
            }
        });
    ui.label("The candle floor includes wicks. Zero disables the floor or a projected leg.");
    for key in ["rearm", "on_break"] {
        if let Some(on) = switch_row(ui, session, key) {
            session.update(Intent::Edit(Field::Switch(key, on)));
        }
    }
}

#[cfg(test)]
#[path = "strategy_popup/tests/mod.rs"]
mod tests;
