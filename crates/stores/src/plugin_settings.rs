//! What a user set for a plugin, and what a start of its process is handed.
//!
//! Values that are no secret are kept in [`SETTINGS_FILE`] of the plugin's
//! data folder, which a reinstall and an upgrade leave alone. A secret is
//! never in that file: [`SecretVault`] keeps it. A file that does not read is
//! kept and said, never written over ([`crate::versioned_store`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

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
/// The `--config` file written for the values that have no `env`.
pub const CONFIG_FILE: &str = "quantick-config.toml";
const VERSION: u32 = 1;

/// Where secrets are kept. An error says why, never what.
pub trait SecretVault {
    /// The secret under `name`, `None` when there is none.
    ///
    /// # Errors
    /// The store is missing or did not read.
    fn read(&self, name: &str) -> Result<Option<Secret>, StoreError>;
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

/// Set each key of `changes` to its value, or clear it with `None`; other
/// saved keys stay.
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
        let Some(value) = change else {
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

/// The name a secret is kept under. It holds a hash of the data folder, so a
/// run on another folder never reads this one's.
#[must_use]
pub fn secret_name(data_home: &Path, plugin: &str, key: &str) -> String {
    let full = std::path::absolute(data_home).unwrap_or_else(|_| data_home.to_path_buf());
    let mut folder = full.to_string_lossy().into_owned();
    if cfg!(windows) {
        folder = folder.replace('/', "\\").to_lowercase();
    }
    let folder = folder.trim_end_matches(std::path::MAIN_SEPARATOR);
    let digest = Sha256::digest(folder.as_bytes());
    let mut name = "quantick/".to_owned();
    for byte in &digest[..8] {
        let _ = write!(name, "{byte:02x}");
    }
    let _ = write!(name, "/{plugin}/{key}");
    name
}

/// What one start of the plugin is handed, and what went wrong on the way.
///
/// A value saved in quantick wins over the variable quantick inherited, which
/// wins over the plugin's own `config.toml`; with nothing saved, nothing is
/// set. `data_dir` is `<data folder>/plugin-data/<id>`, `config` the file
/// `--config` would name, and `inherited` reads quantick's environment.
pub fn child_settings(
    manifest: &PluginManifest,
    data_dir: &Path,
    config: Option<&Path>,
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
    let data_home = data_dir.ancestors().nth(2).unwrap_or(data_dir);
    let mut keys = toml::Table::new();
    for spec in &manifest.settings {
        if spec.kind == SettingKind::Secret {
            // The manifest is refused without one.
            let Some(env) = &spec.env else { continue };
            match vault.read(&secret_name(data_home, &manifest.id, &spec.key)) {
                Ok(Some(secret)) => {
                    child.secrets.push((env.clone(), secret));
                    continue;
                }
                Ok(None) => {}
                Err(why) => problems.push(format!("setting '{}': {why}", spec.key)),
            }
            let held = inherited(env).map(|value| Secret::new(value.into_bytes()));
            child.inherited.extend(held);
        } else if let Some(value) = values.remove(&spec.key) {
            match &spec.env {
                Some(env) => child.env.push((env.clone(), value.as_env())),
                None => {
                    if let Ok(value) = toml::Value::try_from(value) {
                        keys.insert(spec.key.clone(), value);
                    }
                }
            }
        }
    }
    if !keys.is_empty() {
        match overlay(data_dir, config, keys) {
            Ok(path) => child.config = Some(path),
            Err(why) => problems.push(why.to_string()),
        }
    }
    (child, problems)
}

/// [`CONFIG_FILE`]: the config the plugin would have read, with `keys` over it.
fn overlay(
    data_dir: &Path,
    config: Option<&Path>,
    keys: toml::Table,
) -> Result<PathBuf, StoreError> {
    let own = Some(data_dir.join("config.toml")).filter(|path| path.is_file());
    let mut table = match config.map(Path::to_path_buf).or(own) {
        Some(base) => {
            let refused = |why: &dyn std::fmt::Display| {
                StoreError::parse(format!(
                    "'{}' does not read, so the saved settings without an `env` are not \
                     sent: {why}",
                    base.display()
                ))
            };
            let text = std::fs::read_to_string(&base).map_err(|error| refused(&error))?;
            toml::from_str::<toml::Table>(&text).map_err(|error| refused(&error.message()))?
        }
        None => toml::Table::new(),
    };
    table.extend(keys);
    let path = data_dir.join(CONFIG_FILE);
    let text = toml::to_string_pretty(&table).map_err(StoreError::parse)?;
    atomic_write(&path, text)
        .map_err(|error| StoreError::io(format!("could not write '{}'", path.display()), error))?;
    Ok(path)
}

#[cfg(test)]
#[path = "plugin_settings_tests.rs"]
mod tests;
