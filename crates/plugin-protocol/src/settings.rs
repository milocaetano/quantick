//! The `[[settings]]` of a manifest: what a plugin asks its user to set, and
//! what a start hands to its process. Quantick keeps the values; a plugin
//! reads them as environment variables.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{ProtocolError, validate_plugin_id};

/// The shortest secret kept: a shorter one cannot be removed from a log line
/// without blanking ordinary words.
pub const MIN_SECRET_BYTES: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    Text,
    Secret,
    /// A whole number.
    Number,
    Switch,
    Choice,
    /// Texts; in an environment variable, joined by commas.
    List,
    /// A time of day, `HH:MM`.
    Time,
}

/// A value of a setting that is not a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Switch(bool),
    Number(i64),
    Text(String),
    List(Vec<String>),
}

impl SettingValue {
    /// As an environment variable carries it.
    #[must_use]
    pub fn as_env(&self) -> String {
        match self {
            Self::Switch(on) => on.to_string(),
            Self::Number(number) => number.to_string(),
            Self::Text(text) => text.clone(),
            Self::List(items) => items.join(","),
        }
    }
}

/// One `[[settings]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingSpec {
    /// Never renamed: the saved value is kept under it.
    pub key: String,
    pub label: String,
    pub kind: SettingKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub advanced: bool,
    /// The value decides where the plugin sends its secrets (a server
    /// address): a change asks for them again.
    #[serde(default)]
    pub secret_destination: bool,
    /// What the plugin does with nothing set. Shown, never sent.
    #[serde(default)]
    pub default: Option<SettingValue>,
    #[serde(default)]
    pub min: Option<i64>,
    #[serde(default)]
    pub max: Option<i64>,
    /// Of a number, as the form writes it (`ms`).
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub choices: Vec<String>,
    /// The environment variable the plugin reads it from.
    pub env: String,
}

impl SettingSpec {
    /// Why `value` is not one this setting takes. Never quotes the value.
    ///
    /// # Errors
    ///
    /// A value of another kind, outside the limits, or a secret: a secret is
    /// no [`SettingValue`].
    pub fn check(&self, value: &SettingValue) -> Result<(), ProtocolError> {
        use SettingKind as Kind;
        use SettingValue as Value;
        let plain = |text: &str| !text.chars().any(char::is_control);
        let fits = match (self.kind, value) {
            (Kind::Switch, Value::Switch(_)) => true,
            (Kind::Number, Value::Number(number)) => {
                self.min.is_none_or(|min| *number >= min)
                    && self.max.is_none_or(|max| *number <= max)
            }
            (Kind::Text, Value::Text(text)) => plain(text),
            (Kind::Choice, Value::Text(text)) => self.choices.contains(text),
            (Kind::Time, Value::Text(text)) => is_time(text),
            (Kind::List, Value::List(items)) => items
                .iter()
                .all(|item| !item.is_empty() && !item.contains(',') && plain(item)),
            _ => false,
        };
        if fits {
            return Ok(());
        }
        Err(ProtocolError::new(format!(
            "setting '{}' does not take this value",
            self.key
        )))
    }

    /// Why this entry cannot be offered.
    fn validate(&self) -> Result<(), &'static str> {
        validate_plugin_id(&self.key.replace('_', "-"))
            .map_err(|_| "takes a key of a-z, 0-9 and '_'")?;
        if self.label.trim().is_empty() {
            return Err("has an empty label");
        }
        let env = &self.env;
        let name = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
        let starts = env.starts_with(|c: char| c.is_ascii_uppercase() || c == '_');
        if !starts || !env.bytes().all(name) || env.starts_with("QUANTICK_") {
            return Err("names an `env` that is not A-Z, 0-9 and '_', or starts QUANTICK_");
        }
        if (self.kind == SettingKind::Choice) == self.choices.is_empty() {
            return Err("takes `choices` if, and only if, it is a choice");
        }
        if self.min.zip(self.max).is_some_and(|(min, max)| min > max) {
            return Err("has `min` above `max`");
        }
        if self.kind == SettingKind::Secret && self.default.is_some() {
            return Err("is a secret and takes no `default`");
        }
        if let Some(default) = &self.default {
            self.check(default)
                .map_err(|_| "has a `default` it does not take")?;
        }
        Ok(())
    }
}

/// Whether `text` is a time of day, `HH:MM`, as a `time` setting takes it.
#[must_use]
pub fn is_time(text: &str) -> bool {
    let two = |part: &str, below: u8| {
        part.len() == 2
            && part.bytes().all(|b| b.is_ascii_digit())
            && part.parse::<u8>().is_ok_and(|number| number < below)
    };
    text.split_once(':')
        .is_some_and(|(hours, minutes)| two(hours, 24) && two(minutes, 60))
}

/// The settings of the manifest of `plugin`.
pub(crate) fn validate(plugin: &str, settings: &[SettingSpec]) -> Result<(), ProtocolError> {
    let refused = |key: &str, why: &str| {
        Err(ProtocolError::new(format!(
            "plugin '{plugin}': setting '{key}' {why}"
        )))
    };
    for (at, spec) in settings.iter().enumerate() {
        if let Err(why) = spec.validate() {
            return refused(&spec.key, why);
        }
        let before = &settings[..at];
        if before.iter().any(|other| other.key == spec.key) {
            return refused(&spec.key, "is declared twice");
        }
        if before.iter().any(|other| other.env == spec.env) {
            return refused(&spec.key, "shares its `env` with another");
        }
    }
    Ok(())
}

/// A secret on its way to one plugin process. It has no `Debug`, `Display` or
/// `Serialize`, and its bytes are wiped when it is dropped.
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(Zeroizing::new(bytes))
    }

    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// One more copy, wiped on drop like this one.
    #[must_use]
    pub fn copy(&self) -> Self {
        Self(self.0.clone())
    }
}

/// What one start of a plugin's process is handed.
#[derive(Default)]
pub struct ChildSettings {
    pub env: Vec<(String, String)>,
    pub secrets: Vec<(String, Secret)>,
    /// Secrets the process inherits from Quantick's own environment: not set
    /// again, only kept out of the log.
    pub inherited: Vec<Secret>,
}

impl ChildSettings {
    /// The same, handed to one more start.
    #[must_use]
    pub fn copy(&self) -> Self {
        let secrets = self.secrets.iter();
        Self {
            env: self.env.clone(),
            secrets: secrets.map(|(name, s)| (name.clone(), s.copy())).collect(),
            inherited: self.inherited.iter().map(Secret::copy).collect(),
        }
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
