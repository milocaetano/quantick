//! The form of what a plugin's user sets: the fields `plugin.settings.read`
//! answers, what was typed over them, the `plugin.settings.set` input Save
//! sends and the words said about it.
//!
//! Contract: a typed secret lives in [`SecretText`] alone, a buffer that never
//! moves and is wiped when cleared and when dropped. It has no `Debug` and no
//! reader but its length; only [`SettingsForm::save_input`] copies it out, into
//! the input of the call.

use std::collections::BTreeSet;

use quantick_control::error::{ControlError, codes};
use quantick_control_handlers::plugin_list::settings::{
    PluginSettings, PluginSettingsChanged, SettingView,
};
use quantick_sources::plugin::{MIN_SECRET_BYTES, SettingKind, SettingValue, is_time};
use quantick_stores::plugin_settings::{MAX_SECRET_BYTES, Source};
use serde_json::{Map, Value, json};
use zeroize::{Zeroize, Zeroizing};

pub const SET_OUTSIDE: &str = "set outside quantick";
pub const REENTER: &str = "The secrets must be entered again for the new destination.";
const NOTHING_SAVED: &str = "nothing was saved";

/// A secret as it is typed: appended to or replaced whole, never read.
pub struct SecretText {
    /// Allocated once at the most a secret takes, so it is never copied by
    /// growing.
    text: Zeroizing<String>,
    all: bool,
    too_long: bool,
}

impl Default for SecretText {
    fn default() -> Self {
        Self {
            text: Zeroizing::new(String::with_capacity(MAX_SECRET_BYTES)),
            all: false,
            too_long: false,
        }
    }
}

impl SecretText {
    /// Add what was typed or pasted and wipe the source. The line break a
    /// paste ends with is left out. What would not fit is refused whole.
    pub fn absorb(&mut self, typed: &mut String) {
        let added = typed.trim_matches(['\r', '\n']);
        if !added.is_empty() {
            if self.all {
                self.clear();
            }
            self.too_long = self.text.len() + added.len() > MAX_SECRET_BYTES;
            if !self.too_long {
                self.text.push_str(added);
            }
        }
        typed.zeroize();
    }

    pub fn backspace(&mut self) {
        if self.all {
            self.clear();
        } else {
            self.text.pop();
        }
        self.too_long = false;
    }

    /// The next thing typed or erased takes the whole text.
    pub fn select_all(&mut self) {
        self.all = !self.text.is_empty();
    }

    #[must_use]
    pub fn all_selected(&self) -> bool {
        self.all
    }

    /// How many dots stand for it.
    #[must_use]
    pub fn chars(&self) -> usize {
        self.text.chars().count()
    }

    pub fn clear(&mut self) {
        self.text.zeroize();
        (self.all, self.too_long) = (false, false);
    }

    fn fault(&self) -> Option<String> {
        if self.too_long {
            Some(format!("takes at most {MAX_SECRET_BYTES} bytes"))
        } else if self.text.chars().any(char::is_control) {
            Some("takes no line breaks or tabs".to_owned())
        } else if !self.text.is_empty() && self.text.len() < MIN_SECRET_BYTES {
            Some(format!("takes at least {MIN_SECRET_BYTES} characters"))
        } else {
            None
        }
    }
}

/// What stands in one field, beside what stood there when it was read.
pub enum Draft {
    /// Of a text, a number, a list (commas between) and a time.
    Text { now: String, was: String },
    /// `None`: nothing saved and nothing picked.
    Switch {
        now: Option<bool>,
        was: Option<bool>,
    },
    Choice {
        now: Option<String>,
        was: Option<String>,
    },
    Secret {
        typed: SecretText,
        /// Save removes the stored one.
        remove: bool,
    },
}

pub struct Field {
    pub view: SettingView,
    pub draft: Draft,
    pub error: Option<String>,
}

impl Field {
    fn read(view: SettingView) -> Self {
        let saved = (view.source == Some(Source::Saved))
            .then(|| view.value.clone())
            .flatten();
        let draft = match view.kind {
            SettingKind::Secret => Draft::Secret {
                typed: SecretText::default(),
                remove: false,
            },
            SettingKind::Switch => {
                let was = match saved {
                    Some(SettingValue::Switch(on)) => Some(on),
                    _ => None,
                };
                Draft::Switch { now: was, was }
            }
            SettingKind::Choice => {
                let was = saved.map(|value| value.as_env());
                Draft::Choice {
                    now: was.clone(),
                    was,
                }
            }
            _ => {
                let was = saved.map_or_else(String::new, |value| shown(&value));
                Draft::Text {
                    now: was.clone(),
                    was,
                }
            }
        };
        Self {
            view,
            draft,
            error: None,
        }
    }

    /// Save would send something of this field.
    #[must_use]
    pub fn edited(&self) -> bool {
        match &self.draft {
            Draft::Text { now, was } => now.trim() != was.trim(),
            Draft::Switch { now, was } => now != was,
            Draft::Choice { now, was } => now != was,
            Draft::Secret { typed, remove, .. } => *remove || typed.chars() > 0,
        }
    }

    /// Whether a secret of this field is there now.
    #[must_use]
    pub fn secret_set(&self) -> bool {
        self.view.secret_set == Some(true)
    }

    /// Whether what stands is saved in quantick.
    #[must_use]
    pub fn saved(&self) -> bool {
        self.view.source == Some(Source::Saved)
    }

    #[must_use]
    pub fn inherited(&self) -> bool {
        self.view.source == Some(Source::Inherited)
    }

    /// The label as the field wears it, with its unit and whether it is needed.
    #[must_use]
    pub fn title(&self) -> String {
        let mut title = self.view.label.clone();
        if !self.view.unit.is_empty() {
            title = format!("{title} ({})", self.view.unit);
        }
        if self.view.required {
            title.push_str(" *required");
        }
        title
    }

    /// What is said under a field that is not a secret.
    #[must_use]
    pub fn hint(&self) -> Option<String> {
        match self.default_words() {
            _ if matches!(self.draft, Draft::Secret { .. }) => None,
            _ if self.inherited() => Some(SET_OUTSIDE.to_owned()),
            default => default.map(|default| format!("default: {default}")),
        }
    }

    /// Where a secret stands, `moved` when the secrets' destination changes.
    #[must_use]
    pub fn secret_state(&self, moved: bool) -> &'static str {
        match () {
            () if matches!(self.draft, Draft::Secret { remove: true, .. }) => "will be removed",
            () if self.inherited() => SET_OUTSIDE,
            () if self.asked(moved) => "saved, enter it again",
            () if self.secret_set() => "saved, leave empty to keep it",
            () => "not set",
        }
    }

    /// Whether a saved secret has to be typed again now.
    #[must_use]
    pub fn asked(&self, moved: bool) -> bool {
        matches!(self.draft, Draft::Secret { .. }) && moved && self.secret_set()
    }

    /// What the plugin does with nothing set, as it is written.
    #[must_use]
    pub fn default_words(&self) -> Option<String> {
        let word = |value: &SettingValue| match value {
            SettingValue::Switch(true) => "on".to_owned(),
            SettingValue::Switch(false) => "off".to_owned(),
            value => shown(value),
        };
        self.view.default.as_ref().map(word)
    }

    /// Why Save cannot send this field as it stands; `moved` when the secrets'
    /// destination changes.
    fn fault(&self, moved: bool) -> Option<String> {
        let missing = |empty: bool| {
            let covered = self.inherited() || self.view.default.is_some();
            (self.view.required && empty && !covered).then(|| "is required".to_owned())
        };
        match &self.draft {
            Draft::Text { now, .. } => {
                let now = now.trim();
                if now.is_empty() {
                    return missing(true);
                }
                match self.view.kind {
                    SettingKind::Number => self.number_fault(now),
                    SettingKind::Time => {
                        (!is_time(now)).then(|| "takes a time of day, HH:MM".to_owned())
                    }
                    _ => None,
                }
            }
            Draft::Switch { now, .. } => missing(now.is_none()),
            Draft::Choice { now, .. } => missing(now.is_none()),
            Draft::Secret { typed, remove, .. } => typed.fault().or_else(|| {
                let lost = moved && !self.inherited();
                // "Clear" is asked for: a required secret can be removed.
                let none = !*remove && typed.chars() == 0 && (!self.secret_set() || lost);
                (self.view.required && none).then(|| match lost {
                    true => "enter it again".to_owned(),
                    false => "is required".to_owned(),
                })
            }),
        }
    }

    fn number_fault(&self, text: &str) -> Option<String> {
        let Ok(number) = text.parse::<i64>() else {
            return Some("takes a whole number".to_owned());
        };
        let unit = &self.view.unit;
        if let Some(min) = self.view.min.filter(|min| number < *min) {
            return Some(format!("takes at least {min} {unit}").trim_end().to_owned());
        }
        let max = self.view.max.filter(|max| number > *max);
        max.map(|max| format!("takes at most {max} {unit}").trim_end().to_owned())
    }

    /// The value `plugin.settings.set` takes; `None`: the key is cleared.
    fn value(&self) -> Option<Value> {
        match &self.draft {
            Draft::Text { now, .. } => {
                let now = now.trim();
                match self.view.kind {
                    _ if now.is_empty() => None,
                    SettingKind::Number => now.parse::<i64>().ok().map(Value::from),
                    SettingKind::List => {
                        let items = now.split(',').map(str::trim);
                        let items: Vec<&str> = items.filter(|item| !item.is_empty()).collect();
                        (!items.is_empty()).then(|| json!(items))
                    }
                    _ => Some(now.into()),
                }
            }
            Draft::Switch { now, .. } => now.map(Value::from),
            Draft::Choice { now, .. } => now.clone().map(Value::from),
            Draft::Secret { .. } => None,
        }
    }
}

/// A value as a field writes it.
fn shown(value: &SettingValue) -> String {
    match value {
        SettingValue::List(items) => items.join(", "),
        value => value.as_env(),
    }
}

/// Wipe text typed into a secret field that is not kept.
pub fn wipe(typed: &mut String) {
    typed.zeroize();
}

/// What the painted form asks of its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    Save,
    Cancel,
}

/// One plugin's open form.
pub struct SettingsForm {
    pub plugin: String,
    pub name: String,
    sends_orders: bool,
    /// Required ones first, then the rest, each in the manifest's order; the
    /// advanced ones are painted folded.
    pub fields: Vec<Field>,
    pub problems: Vec<String>,
    /// What the last Save did, or why it did not.
    pub said: Option<String>,
    pub ask: Option<Ask>,
}

impl SettingsForm {
    #[must_use]
    pub fn new(name: String, read: PluginSettings) -> Self {
        let mut fields: Vec<Field> = read.settings.into_iter().map(Field::read).collect();
        fields.sort_by_key(|field| !field.view.required);
        Self {
            plugin: read.plugin,
            name,
            sends_orders: read.sends_orders,
            fields,
            problems: read.problems,
            said: None,
            ask: None,
        }
    }

    /// Whether the place the secrets go to was edited.
    #[must_use]
    pub fn moved(&self) -> bool {
        let mut fields = self.fields.iter();
        fields.any(|field| field.view.secret_destination && field.edited())
    }

    /// The line beside Save.
    #[must_use]
    pub fn on_save(&self) -> &'static str {
        match self.sends_orders {
            true => "Waits until quantick is started again.",
            false => "This plugin's open charts reconnect.",
        }
    }

    /// The `plugin.settings.set` input of what was edited, or `None` with each
    /// field's error set.
    #[must_use]
    pub fn save_input(&mut self) -> Option<Value> {
        let moved = self.moved();
        for field in &mut self.fields {
            field.error = field.fault(moved);
        }
        self.said = None;
        if self.fields.iter().any(|field| field.error.is_some()) {
            return None;
        }
        let (mut set, mut secrets) = (Map::new(), Map::new());
        let (mut clear, mut clear_secrets) = (BTreeSet::new(), BTreeSet::new());
        for field in self.fields.iter().filter(|field| field.edited()) {
            let key = field.view.key.clone();
            match &field.draft {
                Draft::Secret { remove: true, .. } => {
                    clear_secrets.insert(key);
                }
                Draft::Secret { typed, .. } => {
                    // Copied into the call's input, which is not wiped.
                    secrets.insert(key, Value::String(typed.text.as_str().to_owned()));
                }
                _ => match field.value() {
                    Some(value) => {
                        set.insert(key, value);
                    }
                    None => {
                        clear.insert(key);
                    }
                },
            }
        }
        let mut input = Map::new();
        input.insert("plugin".to_owned(), self.plugin.clone().into());
        input.insert("set".to_owned(), set.into());
        input.insert("secrets".to_owned(), secrets.into());
        input.insert("clear".to_owned(), json!(clear));
        input.insert("clear_secrets".to_owned(), json!(clear_secrets));
        Some(input.into())
    }

    /// Take up a refused Save: at the field it names, else at the foot.
    /// `true` when something may have been written, so the form reads again;
    /// else what was edited stays.
    pub fn refused(&mut self, why: &ControlError) -> bool {
        let code = (why.context.details.as_ref()).and_then(|details| details["code"].as_str());
        let nothing_written = why.code.as_str() == codes::INVALID_REQUEST
            || code == Some("plugin_settings_not_saved");
        let words = why.message.clone();
        let mut fields = self.fields.iter_mut();
        let named = fields.find(|field| words.contains(&format!("'{}'", field.view.key)));
        match named.filter(|_| nothing_written) {
            Some(field) => field.error = Some(words),
            None => self.said = Some(words),
        }
        !nothing_written
    }

    /// The form read again after a call, `said` kept.
    pub fn read_again(&mut self, read: PluginSettings) {
        let said = self.said.take();
        *self = Self::new(std::mem::take(&mut self.name), read);
        self.said = said;
    }

    /// What a Save did, in words.
    pub fn saved(&mut self, done: &PluginSettingsChanged) {
        let mut said = match done.applies.as_str() {
            "reconnecting" => format!(
                "Saved. {} of this plugin's charts {} reconnecting.",
                done.tabs,
                if done.tabs == 1 { "is" } else { "are" }
            ),
            "next_start" => {
                "Saved. No chart uses the plugin now; its next start takes this.".to_owned()
            }
            "quantick_restart" => "Saved. The running plugin still has the old values until \
                                   quantick is started again."
                .to_owned(),
            _ => "Nothing changed.".to_owned(),
        };
        let label = |key: &String| {
            let found = self.fields.iter().find(|field| field.view.key == *key);
            found.map_or_else(|| key.clone(), |field| field.view.label.clone())
        };
        if !done.reenter_secrets.is_empty() {
            let labels: Vec<String> = done.reenter_secrets.iter().map(label).collect();
            said = format!("{said} Enter again: {}.", labels.join(", "));
        }
        self.said = Some(said);
    }

    /// Save would send something.
    #[must_use]
    pub fn edited(&self) -> bool {
        self.fields.iter().any(Field::edited)
    }

    /// What closing the form says: only that edits are lost.
    #[must_use]
    pub fn closing(&self) -> Option<&'static str> {
        self.edited().then_some(NOTHING_SAVED)
    }
}

#[cfg(test)]
#[path = "plugin_settings_form_tests.rs"]
mod tests;
