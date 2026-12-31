//! What a form reads of a plugin's settings, and one change of several at once.

use std::collections::BTreeMap;
use std::path::Path;

use quantick_sources::plugin::{
    MIN_SECRET_BYTES, PluginManifest, Secret, SettingKind, SettingSpec, SettingValue,
};

use super::{SecretVault, destination, home_of, save, saved, secret_name, spec};
use crate::StoreError;

/// The longest secret the Windows credential store takes.
pub const MAX_SECRET_BYTES: usize = 2560;

/// Where the value a start is handed comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Saved,
    /// A variable quantick inherited.
    Inherited,
    /// Nothing is handed: the plugin does what its manifest's `default` says.
    Default,
    Unset,
}

/// What stands for one declared setting.
#[derive(Debug, PartialEq, Eq)]
pub enum Shown {
    Value {
        source: Source,
        value: Option<SettingValue>,
    },
    /// Whether a start would be handed a secret. Nothing else is said of one.
    Secret { set: bool },
}

/// One declared setting and what stands for it.
#[derive(Debug)]
pub struct Setting<'a> {
    pub spec: &'a SettingSpec,
    pub shown: Shown,
}

/// The changes of one call. `None` clears; a key left out stays as it is.
#[derive(Default)]
pub struct Change {
    pub values: BTreeMap<String, Option<SettingValue>>,
    pub secrets: BTreeMap<String, Option<Secret>>,
}

/// What a change did, by key.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Every setting that now stands otherwise than before, in order.
    pub changed: Vec<String>,
    /// Secrets saved for the old destination and none for the new one.
    pub reenter: Vec<String>,
}

/// An inherited variable's text as the value its setting takes, else as text.
fn inherited_value(kind: SettingKind, text: String) -> SettingValue {
    let typed = match kind {
        SettingKind::Switch => text.parse().ok().map(SettingValue::Switch),
        SettingKind::Number => text.parse().ok().map(SettingValue::Number),
        SettingKind::List => Some(SettingValue::List(
            text.split(',').map(str::to_owned).collect(),
        )),
        _ => None,
    };
    typed.unwrap_or(SettingValue::Text(text))
}

/// Every declared setting of `manifest`'s plugin, in the manifest's order, and
/// what is wrong with what was saved.
pub fn view<'a>(
    manifest: &'a PluginManifest,
    data_dir: &Path,
    install_dir: &Path,
    vault: &dyn SecretVault,
    inherited: &dyn Fn(&str) -> Option<String>,
) -> (Vec<Setting<'a>>, Vec<String>) {
    let mut held = saved(manifest, data_dir);
    let destination = destination(manifest, &held.values, inherited);
    let mut settings = Vec::new();
    for spec in &manifest.settings {
        let from_env = inherited(&spec.env).filter(|text| !text.is_empty());
        let shown = if spec.kind == SettingKind::Secret {
            let name = secret_name(
                home_of(data_dir),
                install_dir,
                &manifest.id,
                &spec.key,
                &destination,
            );
            let stored = vault.read(&name).unwrap_or_else(|why| {
                held.problems.push(format!("setting '{}': {why}", spec.key));
                None
            });
            Shown::Secret {
                set: stored.is_some() || from_env.is_some(),
            }
        } else {
            let (source, value) = match (held.values.remove(&spec.key), from_env) {
                (Some(value), _) => (Source::Saved, Some(value)),
                (None, Some(text)) => (Source::Inherited, Some(inherited_value(spec.kind, text))),
                (None, None) if spec.default.is_some() => (Source::Default, spec.default.clone()),
                (None, None) => (Source::Unset, None),
            };
            Shown::Value { source, value }
        };
        settings.push(Setting { spec, shown });
    }
    (settings, held.problems)
}

/// Refuse a change before any of it is made. No refusal quotes what was sent.
///
/// # Errors
/// A key or a value the plugin does not take.
pub fn check(manifest: &PluginManifest, change: &Change) -> Result<(), StoreError> {
    let unknown = || StoreError::invalid("the plugin has no setting of one of these keys");
    for (key, value) in &change.values {
        let spec = spec(manifest, key).ok_or_else(unknown)?;
        if spec.kind == SettingKind::Secret {
            return Err(StoreError::invalid(format!(
                "setting '{key}' is a secret: send it in `secrets` or `clear_secrets`"
            )));
        }
        if let Some(value) = value {
            spec.check(value)?;
        }
    }
    for (key, secret) in &change.secrets {
        let spec = spec(manifest, key).ok_or_else(unknown)?;
        if spec.kind != SettingKind::Secret {
            return Err(StoreError::invalid(format!(
                "setting '{key}' is no secret: send it in `set` or `clear`"
            )));
        }
        let Some(secret) = secret else { continue };
        let length = secret.expose().len();
        let text = std::str::from_utf8(secret.expose());
        if !(MIN_SECRET_BYTES..=MAX_SECRET_BYTES).contains(&length)
            || !text.is_ok_and(|text| !text.chars().any(char::is_control))
        {
            return Err(StoreError::invalid(format!(
                "setting '{key}' takes a secret of {MIN_SECRET_BYTES} to {MAX_SECRET_BYTES} \
                 bytes without control characters"
            )));
        }
    }
    Ok(())
}

/// Put `secret`, or nothing, under `name`; `false` when it stood so already.
fn keep(vault: &dyn SecretVault, name: &str, secret: Option<&Secret>) -> Result<bool, StoreError> {
    let held = vault.read(name)?;
    if held.as_ref().map(Secret::expose) == secret.map(Secret::expose) {
        return Ok(false);
    }
    match secret {
        Some(secret) => vault.write(name, secret)?,
        None => vault.delete(name)?,
    }
    Ok(true)
}

/// Make the changes of `change`: secrets first, under the name of the
/// destination the new values give, then the values file in one write, then
/// the cleared secrets. A new destination's secrets are read by nothing until
/// the file is written, so a failure before that leaves the old state working.
/// With the same destination a secret stored before a failure stays stored,
/// and the words say so: nothing is put back.
///
/// # Errors
/// A key or value the plugin does not take, which changes nothing, or a store
/// that did not write. The words say what was saved and what was not, and
/// never quote what was sent.
pub fn apply(
    manifest: &PluginManifest,
    data_dir: &Path,
    install_dir: &Path,
    vault: &dyn SecretVault,
    inherited: &dyn Fn(&str) -> Option<String>,
    change: Change,
) -> Result<Applied, StoreError> {
    check(manifest, &change)?;
    // A file that takes no write is found before a secret is stored.
    if !change.values.is_empty() {
        save(manifest, data_dir, BTreeMap::new())?;
    }
    let old = saved(manifest, data_dir).values;
    let mut new = old.clone();
    for (key, value) in &change.values {
        match value {
            Some(value) => new.insert(key.clone(), value.clone()),
            None => new.remove(key),
        };
    }
    let [from, to] = [&old, &new].map(|values| destination(manifest, values, inherited));
    let name = |key: &str, destination: &str| {
        let home = home_of(data_dir);
        secret_name(home, install_dir, &manifest.id, key, destination)
    };
    let moved = from != to;
    let mut stored: Vec<&str> = Vec::new();
    let mut applied = Applied::default();
    for (key, secret) in &change.secrets {
        let Some(secret) = secret else { continue };
        match keep(vault, &name(key, &to), Some(secret)) {
            Ok(false) => {}
            Ok(true) => {
                stored.push(key);
                applied.changed.push(key.clone());
            }
            Err(why) => {
                let left = match stored.is_empty() || moved {
                    true => "nothing in use was changed".to_owned(),
                    false => format!("saved all the same: {}", stored.join(", ")),
                };
                return Err(StoreError::invalid(format!(
                    "setting '{key}' was not stored: {why}; {left}; no value was saved"
                )));
            }
        }
    }
    if !change.values.is_empty()
        && let Err(why) = save(manifest, data_dir, change.values.clone())
    {
        let left = match stored.is_empty() || moved {
            true => "nothing in use was changed".to_owned(),
            false => format!("these secrets were saved: {}", stored.join(", ")),
        };
        return Err(StoreError::invalid(format!(
            "the values were not saved: {why}; {left}"
        )));
    }
    applied.changed.extend(
        (change.values.keys())
            .filter(|key| old.get(*key) != new.get(*key))
            .cloned(),
    );
    let mut kept = Vec::new();
    for (key, _) in change.secrets.iter().filter(|(_, held)| held.is_none()) {
        let remove = || {
            let mut changed = keep(vault, &name(key, &to), None)?;
            // A clear takes the one kept for the destination being left too.
            if moved {
                changed |= keep(vault, &name(key, &from), None)?;
            }
            Ok::<_, StoreError>(changed)
        };
        match remove() {
            Ok(true) => applied.changed.push(key.clone()),
            Ok(false) => {}
            Err(why) => kept.push(format!("{key} ({why})")),
        }
    }
    if !kept.is_empty() {
        return Err(StoreError::invalid(format!(
            "the rest was saved, but these secrets were not removed: {}",
            kept.join(", ")
        )));
    }
    applied.changed.sort();
    if moved {
        let lost = |key: &str| {
            !change.secrets.contains_key(key)
                && matches!(vault.read(&name(key, &from)), Ok(Some(_)))
                && !matches!(vault.read(&name(key, &to)), Ok(Some(_)))
        };
        let secrets = (manifest.settings.iter()).filter(|s| s.kind == SettingKind::Secret);
        applied.reenter = secrets
            .filter(|s| lost(&s.key))
            .map(|s| s.key.clone())
            .collect();
    }
    Ok(applied)
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
