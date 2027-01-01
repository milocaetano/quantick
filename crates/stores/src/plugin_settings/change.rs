//! What a form reads of a plugin's settings, and one change of several at once.

use std::collections::BTreeMap;
use std::path::Path;

use quantick_sources::plugin::{
    MIN_SECRET_BYTES, PluginManifest, Secret, SettingKind, SettingSpec, SettingValue,
};
use serde::{Deserialize, Serialize};

use super::{SecretVault, destination, home_of, is_text, save, saved, secret_name, spec};
use crate::StoreError;

/// The longest secret the Windows credential store takes.
pub const MAX_SECRET_BYTES: usize = 2560;

/// Where the value a start is handed comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Saved,
    /// A variable quantick inherited.
    Inherited,
    /// Nothing is handed: the plugin does what its manifest's `default` says.
    Default,
    Unset,
}

/// One declared setting and what stands for it. Of a secret only
/// `secret_set` and whether it is saved or inherited; of the rest the source, and the value unless it is an
/// inherited variable's, which is nobody's to read.
#[derive(Debug)]
pub struct Setting<'a> {
    pub spec: &'a SettingSpec,
    /// Whether a start would be handed a secret.
    pub secret_set: Option<bool>,
    pub source: Option<Source>,
    pub value: Option<SettingValue>,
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
    /// Every setting that now stands otherwise than before, and every secret
    /// typed, in order.
    pub changed: Vec<String>,
    /// Secrets saved for the old destination and none for the new one.
    pub reenter: Vec<String>,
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
        let mut one = Setting {
            spec,
            secret_set: None,
            source: None,
            value: None,
        };
        if spec.kind == SettingKind::Secret {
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
            let saved = stored.as_ref().is_some_and(is_text);
            let inherited = from_env.is_some().then_some(Source::Inherited);
            one.source = saved.then_some(Source::Saved).or(inherited);
            one.secret_set = Some(one.source.is_some());
        } else {
            let (source, value) = match held.values.remove(&spec.key) {
                Some(value) => (Source::Saved, Some(value)),
                None if from_env.is_some() => (Source::Inherited, None),
                None if spec.default.is_some() => (Source::Default, spec.default.clone()),
                None => (Source::Unset, None),
            };
            (one.source, one.value) = (Some(source), value);
        }
        settings.push(one);
    }
    (settings, held.problems)
}

/// Refuse a change before any of it is made. No refusal quotes what was sent.
fn check(manifest: &PluginManifest, change: &Change) -> Result<(), StoreError> {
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

/// Why a change did not land whole. The words never quote what was sent.
#[derive(Debug, thiserror::Error)]
pub enum Failed {
    /// A key or a value the plugin does not take: nothing changed.
    #[error("{0}")]
    Refused(StoreError),
    /// A store did not write; `saved` holds the keys saved all the same.
    #[error("{why}")]
    Store { saved: Vec<String>, why: StoreError },
}

fn failed(saved: &[String], words: String) -> Failed {
    let why = StoreError::invalid(words);
    let saved = saved.to_vec();
    Failed::Store { saved, why }
}

/// Remove `name`; `false` when nothing was there.
fn remove(vault: &dyn SecretVault, name: &str) -> Result<bool, StoreError> {
    if vault.read(name)?.is_none() {
        return Ok(false);
    }
    vault.delete(name)?;
    Ok(true)
}

/// Make the changes of `change`: secrets first, under the name of the
/// destination the new values give, then the values file in one write, then
/// the cleared secrets. A new destination's secrets are read by nothing until
/// the file is written, so a failure before that leaves the old state working.
/// With the same destination a secret stored before a failure stays stored,
/// and the words say so: nothing is put back.
///
/// A typed secret is stored and counted as changed even when it was held
/// already, so sending a change again after a failure applies it.
///
/// # Errors
/// [`Failed`]; its words say what was saved and what was not.
pub fn apply(
    manifest: &PluginManifest,
    data_dir: &Path,
    install_dir: &Path,
    vault: &dyn SecretVault,
    inherited: &dyn Fn(&str) -> Option<String>,
    change: Change,
) -> Result<Applied, Failed> {
    check(manifest, &change).map_err(Failed::Refused)?;
    // A file that takes no write is found before a secret is stored. It also
    // makes the data folder, which the secrets' names are taken from: named
    // before it exists, a secret would be looked for elsewhere afterwards.
    if !change.values.is_empty() || change.secrets.values().any(Option::is_some) {
        save(manifest, data_dir, BTreeMap::new()).map_err(|why| Failed::Store {
            saved: Vec::new(),
            why,
        })?;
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
    let mut applied = Applied::default();
    for (key, secret) in &change.secrets {
        let Some(secret) = secret else { continue };
        if let Err(why) = vault.write(&name(key, &to), secret) {
            let left = match applied.changed.is_empty() || moved {
                true => "nothing in use was changed".to_owned(),
                false => format!("saved all the same: {}", applied.changed.join(", ")),
            };
            return Err(failed(
                &applied.changed,
                format!("setting '{key}' was not stored: {why}; {left}; no value was saved"),
            ));
        }
        applied.changed.push(key.clone());
    }
    if !change.values.is_empty()
        && let Err(why) = save(manifest, data_dir, change.values.clone())
    {
        let left = match applied.changed.is_empty() || moved {
            true => "nothing in use was changed".to_owned(),
            false => format!("these secrets were saved: {}", applied.changed.join(", ")),
        };
        return Err(failed(
            &applied.changed,
            format!("the values were not saved: {why}; {left}"),
        ));
    }
    applied.changed.extend(
        (change.values.keys())
            .filter(|key| old.get(*key) != new.get(*key))
            .cloned(),
    );
    let mut kept = Vec::new();
    for (key, _) in change.secrets.iter().filter(|(_, held)| held.is_none()) {
        let clear = || {
            let mut changed = remove(vault, &name(key, &to))?;
            // A clear takes the one kept for the destination being left too.
            if moved {
                changed |= remove(vault, &name(key, &from))?;
            }
            Ok::<_, StoreError>(changed)
        };
        match clear() {
            Ok(true) => applied.changed.push(key.clone()),
            Ok(false) => {}
            Err(why) => kept.push(format!("{key} ({why})")),
        }
    }
    if !kept.is_empty() {
        applied.changed.sort();
        let words = format!(
            "the rest was saved, but these secrets were not removed: {}",
            kept.join(", ")
        );
        return Err(failed(&applied.changed, words));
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
