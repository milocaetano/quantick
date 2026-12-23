//! Strategy arming presentation state; execution and preset IO stay with the host.
use crate::error::ModelError;
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::DrawingId;
use quantick_stores::strategy_bank::StrategyBank;
use quantick_strategy::{
    presets::{PresetField, StoredPreset},
    sound::{AlertSound, Cue},
};

#[derive(Debug, Clone, PartialEq)]
pub struct ArmRequest {
    pub side: PaneSide,
    pub drawing: DrawingId,
    pub form: Box<StoredPreset>,
    pub label: String,
}

#[derive(Debug)]
pub struct Popup {
    pub tab: u64,
    pub side: PaneSide,
    pub drawing: DrawingId,
    pub form: StoredPreset,
    pub preset_choice: Option<String>,
    /// The chosen preset's Delete waits for its answer.
    pub confirming_delete: bool,
    pub save_name: String,
    pub error: Option<String>,
}
#[derive(Default, Debug)]
pub struct State {
    popup: Option<Popup>,
    rows: Vec<(String, StoredPreset)>,
    pending_sound_picker: bool,
    pub shares_available: bool,
    pub alert_failure: Option<String>,
}
impl State {
    pub fn popup(&self) -> Option<&Popup> {
        self.popup.as_ref()
    }
    pub fn is_open(&self) -> bool {
        self.popup.is_some()
    }
    pub fn rows(&self) -> &[(String, StoredPreset)] {
        &self.rows
    }
    pub fn sound_picker_pending(&self) -> bool {
        self.pending_sound_picker
    }
    /// The observation the host owes when the active tab, the open side's
    /// share support or the alert failure moved; `None` when nothing did.
    pub fn observe(&self, seen: (u64, &[PaneSide], Option<&str>)) -> Option<Intent> {
        let (active_tab, counted_bar_sides, alert_failure) = seen;
        let moved = self.popup.as_ref().is_some_and(|popup| {
            popup.tab != active_tab
                || self.shares_available != counted_bar_sides.contains(&popup.side)
        });
        (moved || self.alert_failure.as_deref() != alert_failure).then(|| Intent::Observe {
            active_tab,
            counted_bar_sides: counted_bar_sides.to_vec(),
            alert_failure: alert_failure.map(str::to_owned),
        })
    }
}

/// Each editor changes only its named field, never replaces an authoritative form.
#[derive(Debug)]
pub enum Field {
    /// A row of [`quantick_strategy::presets::PRESET_FIELDS`] by key, as typed: a draft that does not
    /// read is kept for Arm to refuse.
    Text(&'static str, String),
    /// A two-way row of the preset table by key: `true` picks its second token.
    Switch(&'static str, bool),
    /// The alarm; off also clears alarm-only.
    Alarm(bool),
    /// Part-way timing, only on a bar rule with a share to wait for.
    AlarmWhen(bool),
    /// Cut the sound, at the proposed length.
    AlarmCut(bool),
}
#[derive(Debug)]
pub enum Intent {
    Open {
        tab: u64,
        side: PaneSide,
        drawing: DrawingId,
        form: Box<StoredPreset>,
    },
    Observe {
        active_tab: u64,
        counted_bar_sides: Vec<PaneSide>,
        alert_failure: Option<String>,
    },
    BankSnapshot(Vec<(String, StoredPreset)>),
    Edit(Field),
    SelectPreset(String),
    SaveName(String),
    SavePreset,
    /// The window's Delete asks first (`true`), or the trader keeps the
    /// preset (`false`).
    AskDeletePreset(bool),
    DeletePreset,
    Submit,
    Cancel,
    SettleArm(Result<(), ModelError>),
    StageSoundPicker,
    AlarmSection,
    TestSound {
        current: AlertSound,
    },
}
#[derive(Debug, PartialEq)]
pub enum BankEffect {
    Save {
        name: String,
        form: Box<StoredPreset>,
    },
    Remove(String),
}
impl BankEffect {
    /// Run the requested write through the authoritative bank; its rows after.
    pub fn apply(self, bank: &mut StrategyBank) -> Intent {
        match self {
            Self::Save { name, form } => {
                let _ = bank.save(&name, *form);
            }
            Self::Remove(name) => {
                let _ = bank.remove(&name);
            }
        }
        Intent::BankSnapshot(bank.rows())
    }
}
#[derive(Default, Debug, PartialEq)]
pub struct Effects {
    pub arm: Option<ArmRequest>,
    pub test_alert: Option<Cue>,
    pub bank: Option<BankEffect>,
}
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        let mut effects = Effects::default();
        match intent {
            Intent::Open {
                tab,
                side,
                drawing,
                form,
            } => {
                state.popup = Some(Popup {
                    tab,
                    side,
                    drawing,
                    form: *form,
                    preset_choice: None,
                    confirming_delete: false,
                    save_name: String::new(),
                    error: None,
                });
            }
            Intent::Observe {
                active_tab,
                counted_bar_sides,
                alert_failure,
            } => {
                if state.popup.as_ref().is_some_and(|p| p.tab != active_tab) {
                    state.popup = None;
                }
                state.shares_available = state
                    .popup
                    .as_ref()
                    .is_some_and(|p| counted_bar_sides.contains(&p.side));
                if state.alert_failure != alert_failure {
                    state.alert_failure = alert_failure;
                }
            }
            Intent::BankSnapshot(rows) => state.rows = rows,
            Intent::StageSoundPicker => state.pending_sound_picker = true,
            Intent::AlarmSection => state.pending_sound_picker = false,
            Intent::Cancel | Intent::SettleArm(Ok(())) => state.popup = None,
            Intent::SettleArm(Err(error)) => {
                if let Some(popup) = state.popup.as_mut() {
                    popup.error = Some(error.to_string());
                }
            }
            intent => {
                let Some(popup) = state.popup.as_mut() else {
                    return effects;
                };
                match intent {
                    Intent::Edit(field) => edit(&mut popup.form, field, state.shares_available),
                    Intent::SelectPreset(name) => {
                        if let Some((_, form)) = state.rows.iter().find(|(row, _)| *row == name) {
                            popup.form = form.clone();
                            popup.preset_choice = Some(name);
                            popup.confirming_delete = false;
                        }
                    }
                    Intent::SaveName(name) => popup.save_name = name,
                    Intent::SavePreset => {
                        let name = popup.save_name.trim();
                        if !name.is_empty() {
                            effects.bank = Some(BankEffect::Save {
                                name: name.to_owned(),
                                form: Box::new(popup.form.clone()),
                            });
                            popup.preset_choice = Some(name.to_owned());
                            popup.confirming_delete = false;
                        }
                    }
                    Intent::AskDeletePreset(asking) => popup.confirming_delete = asking,
                    Intent::DeletePreset => {
                        popup.confirming_delete = false;
                        effects.bank = popup.preset_choice.take().map(BankEffect::Remove);
                    }
                    Intent::Submit => {
                        let label = popup
                            .preset_choice
                            .clone()
                            .or_else(|| {
                                let name = popup.save_name.trim();
                                (!name.is_empty()).then(|| name.to_owned())
                            })
                            .unwrap_or_else(|| "custom".into());
                        effects.arm = Some(ArmRequest {
                            side: popup.side,
                            drawing: popup.drawing,
                            form: Box::new(popup.form.clone()),
                            label,
                        });
                    }
                    Intent::TestSound { current } => {
                        effects.test_alert = Some(Cue::new(current, popup.form.alarm_play_secs))
                    }
                    _ => crate::invariant::broken("lifecycle intents handled above"),
                }
            }
        }
        effects
    }
}
fn edit(form: &mut StoredPreset, field: Field, shares_available: bool) {
    let switch = |form: &mut StoredPreset, key, on| {
        PresetField::by_key(key).inspect(|row| row.switch(form, on));
    };
    match field {
        Field::Text(key, value) => {
            PresetField::by_key(key).inspect(|row| row.write(form, &value));
        }
        Field::Switch(key, on) => switch(form, key, on),
        Field::Alarm(on) => {
            form.alarm = on;
            form.alarm_only &= on;
        }
        Field::AlarmWhen(share) if share && !shares_available => {}
        Field::AlarmWhen(share) => switch(form, "alarm_when", share),
        Field::AlarmCut(cut) => {
            form.alarm_play_secs =
                cut.then_some(quantick_strategy::presets::DEFAULT_ALARM_PLAY_SECS);
        }
    }
}
#[cfg(test)]
#[path = "strategy_popup/tests/mod.rs"]
mod tests;
