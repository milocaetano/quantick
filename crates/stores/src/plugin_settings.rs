//! What a user set for a plugin, and what a start of its process is handed.
//!
//! Values that are no secret are kept in [`SETTINGS_FILE`] of the plugin's
//! data folder, which a reinstall and an upgrade leave alone. A secret is
//! never in that file: [`SecretVault`] keeps it. A file that does not read is
//! kept and said, never written over ([`crate::versioned_store`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use quantick_sources::plugin::{
    ChildSettings, PluginManifest, Secret, SettingKind, SettingSpec, SettingValue,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::StoreError;
use crate::atomic_write::atomic_write;
use crate::versioned_store::{self, Format};

/// The values, in the plugin's data folder.
pub const SETTINGS_FILE: &str = "quantick-settings.toml";
const VERSION: u32 = 1;

/// Where secrets are kept. An error says why, never what.
pub trait SecretVault {
    /// The secret under `name`, `None` when there is none.
    ///
    /// # Errors
    /// The store is missing or did not read.
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError>;

    /// Keep `secret` under `name`, over what was there.
    ///
    /// # Errors
    /// The store is missing or refused.
    fn write(&self, name: &str, secret: &Secret) -> Result<(), StoreError>;

    /// Remove `name`; one that is not there is already removed.
    ///
    /// # Errors
    /// The store is missing or refused.
    fn delete(&self, name: &str) -> Result<(), StoreError>;
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    values: BTreeMap<String, SettingValue>,
}

/// The values a plugin takes of those saved, and what is wrong with the rest.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Saved {
    pub values: BTreeMap<String, SettingValue>,
    pub problems: Vec<String>,
}

/// The file, or nothing with the store's notice: an unusable one is kept
/// beside its place or in it, as [`versioned_store::open`] decides.
fn load(data_dir: &Path) -> (SettingsFile, Option<String>) {
    // The data and the order start of one plugin may both meet a file that
    // does not read: the second must find it already set aside, not fail to
    // move it and refuse every later save.
    static OPENING: Mutex<()> = Mutex::new(());
    let _opening = OPENING.lock().unwrap_or_else(PoisonError::into_inner);
    let path = data_dir.join(SETTINGS_FILE);
    let format = Format::only(VERSION);
    let opened = versioned_store::open(&path, "Plugin settings", |text| {
        versioned_store::parse_versioned::<SettingsFile>(text, &format)
    });
    let file = opened.loaded().unwrap_or_default();
    (file, versioned_store::notice(&path))
}

fn spec<'a>(manifest: &'a PluginManifest, key: &str) -> Option<&'a SettingSpec> {
    manifest.settings.iter().find(|spec| spec.key == key)
}

/// What is saved for `manifest`'s plugin.
#[must_use]
pub fn saved(manifest: &PluginManifest, data_dir: &Path) -> Saved {
    let mut saved = Saved::default();
    let (file, notice) = load(data_dir);
    saved.problems.extend(notice);
    for (key, value) in file.values {
        if is_unset(&value) {
            continue;
        }
        match spec(manifest, &key).map(|spec| spec.check(&value)) {
            Some(Ok(())) => {
                saved.values.insert(key, value);
            }
            _ => saved.problems.push(format!(
                "setting '{key}' is saved, but this version of the plugin does not take it: \
                 it is not sent"
            )),
        }
    }
    saved
}

/// An empty text or list sets nothing: the plugin's own way of reading stays.
fn is_unset(value: &SettingValue) -> bool {
    match value {
        SettingValue::Text(text) => text.is_empty(),
        SettingValue::List(items) => items.is_empty(),
        SettingValue::Switch(_) | SettingValue::Number(_) => false,
    }
}

/// Set each key of `changes` to its value, or clear it with `None` or an empty
/// one; other saved keys stay.
///
/// # Errors
/// A value its setting does not take, a file a newer quantick wrote, or a
/// failed write. Nothing is changed then.
pub fn save(
    manifest: &PluginManifest,
    data_dir: &Path,
    changes: BTreeMap<String, Option<SettingValue>>,
) -> Result<(), StoreError> {
    let (mut file, _) = load(data_dir);
    file.version = VERSION;
    for (key, change) in changes {
        let Some(value) = change.filter(|value| !is_unset(value)) else {
            file.values.remove(&key);
            continue;
        };
        let spec = spec(manifest, &key)
            .ok_or_else(|| StoreError::invalid(format!("the plugin has no setting '{key}'")))?;
        spec.check(&value)?;
        file.values.insert(key, value);
    }
    let text = toml::to_string_pretty(&file)
        .map_err(|error| StoreError::Parse(format!("could not serialize settings: {error}")))?;
    let path = data_dir.join(SETTINGS_FILE);
    std::fs::create_dir_all(data_dir)
        .and_then(|()| atomic_write(&path, text))
        .map_err(|error| StoreError::io(format!("could not write '{}'", path.display()), error))
}

/// Where the secrets go, as the settings marked `secret_destination` say: each
/// saved value, else the inherited variable. It is part of a secret's name, so
/// a secret entered for one place is not handed for another.
#[must_use]
pub fn destination(
    manifest: &PluginManifest,
    values: &BTreeMap<String, SettingValue>,
    inherited: &dyn Fn(&str) -> Option<String>,
) -> String {
    let marked = manifest.settings.iter().filter(|s| s.secret_destination);
    let mut text = String::new();
    for spec in marked {
        let saved = values.get(&spec.key).map(SettingValue::as_env);
        if let Some(value) = saved.or_else(|| inherited(&spec.env))
            && !value.is_empty()
        {
            let _ = write!(text, "{}={value}\0", spec.key);
        }
    }
    text
}

/// The folder as one text however it is written, links followed.
fn folder_name(folder: &Path) -> String {
    let full = std::fs::canonicalize(folder)
        .or_else(|_| std::path::absolute(folder))
        .unwrap_or_else(|_| folder.to_path_buf());
    let mut name = full.to_string_lossy().into_owned();
    if cfg!(windows) {
        name = name.replace('/', "\\").to_lowercase();
    }
    name.trim_end_matches(std::path::MAIN_SEPARATOR).to_owned()
}

/// The name a secret is kept under. It holds a hash of the data folder, the
/// plugin's folder and the [`destination`]: a run on other data, a plugin of
/// the same id in another folder or another destination reads none of them.
#[must_use]
pub fn secret_name(
    data_home: &Path,
    install_dir: &Path,
    plugin: &str,
    key: &str,
    destination: &str,
) -> String {
    let mut hash = Sha256::new();
    for part in [&folder_name(data_home), &folder_name(install_dir)] {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.update(destination.as_bytes());
    let mut name = "quantick/".to_owned();
    for byte in &hash.finalize()[..8] {
        let _ = write!(name, "{byte:02x}");
    }
    let _ = write!(name, "/{plugin}/{key}");
    name
}

/// The data folder that holds `<data folder>/plugin-data/<id>`.
fn home_of(data_dir: &Path) -> &Path {
    data_dir.ancestors().nth(2).unwrap_or(data_dir)
}

/// What one start of the plugin is handed, and what went wrong on the way.
///
/// A value saved in quantick wins over the variable quantick inherited, which
/// wins over the plugin's own config file; with nothing saved, nothing is set.
/// `data_dir` is `<data folder>/plugin-data/<id>`, `install_dir` the plugin's
/// folder, and `inherited` reads quantick's environment.
pub fn child_settings(
    manifest: &PluginManifest,
    data_dir: &Path,
    install_dir: &Path,
    vault: &dyn SecretVault,
    inherited: &dyn Fn(&str) -> Option<String>,
) -> (ChildSettings, Vec<String>) {
    let mut child = ChildSettings::default();
    if manifest.settings.is_empty() {
        return (child, Vec::new());
    }
    let Saved {
        mut values,
        mut problems,
    } = saved(manifest, data_dir);
    let data_home = home_of(data_dir);
    let destination = destination(manifest, &values, inherited);
    for spec in &manifest.settings {
        if spec.kind != SettingKind::Secret {
            if let Some(value) = values.remove(&spec.key) {
                child.env.push((spec.env.clone(), value.as_env()));
            }
            continue;
        }
        let name = secret_name(
            data_home,
            install_dir,
            &manifest.id,
            &spec.key,
            &destination,
        );
        let why = match vault.read(&name) {
            Ok(Some(secret)) if is_text(&secret) => {
                child.secrets.push((spec.env.clone(), secret));
                continue;
            }
            Ok(Some(_)) => Some("the stored secret is no text: enter it again".to_owned()),
            Ok(None) => None,
            Err(why) => Some(why.to_string()),
        };
        problems.extend(why.map(|why| format!("setting '{}': {why}", spec.key)));
        let held = inherited(&spec.env).map(|value| Secret::new(value.into_bytes()));
        child.inherited.extend(held);
    }
    (child, problems)
}

/// Whether an environment variable can carry `secret`.
fn is_text(secret: &Secret) -> bool {
    std::str::from_utf8(secret.expose()).is_ok_and(|text| !text.is_empty() && !text.contains('\0'))
}

mod change;
pub use change::{Applied, Change, MAX_SECRET_BYTES, Setting, Shown, Source, apply, check, view};

#[cfg(test)]
#[path = "plugin_settings_tests.rs"]
mod tests;
