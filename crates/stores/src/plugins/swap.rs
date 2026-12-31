//! Replacing an installed plugin's folder so that one whole version is always
//! there: the new one is built beside it under a dot name, which no plugin id
//! can take, and renamed into place.

use std::fs;
use std::path::{Path, PathBuf};

use quantick_workspace::durable_file::rename_folder;

use super::*;

/// The folder a new version is copied into before it is swapped in.
const NEW: &str = ".new";
/// The folder the installed version is moved to while the new one takes over.
const OLD: &str = ".old";

pub(super) fn is_working_folder(dir: &Path) -> bool {
    dir.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.starts_with('.') && (name.ends_with(NEW) || name.ends_with(OLD))
    })
}

fn beside(plugins_root: &Path, id: &str, suffix: &str) -> PathBuf {
    plugins_root.join(format!(".{id}{suffix}"))
}

/// Put back a version set aside by a swap that never finished, and say which
/// could not be.
pub(super) fn restore(plugins_root: &Path) -> Vec<PluginDiagnostic> {
    let mut failed = Vec::new();
    for dir in list_subdirectories(plugins_root).unwrap_or_default() {
        let Some(id) = dir
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix('.')?.strip_suffix(OLD))
        else {
            continue;
        };
        let installed = plugins_root.join(id);
        if !installed.exists()
            && let Err(error) = rename_folder(&dir, &installed)
        {
            failed.push(PluginDiagnostic {
                error: format!("could not put back the version set aside: {error}"),
                path: dir,
            });
        }
    }
    failed
}

/// Remove what a swap of `id` may have left beside it.
pub(super) fn discard(plugins_root: &Path, id: &str) -> Result<(), StoreError> {
    clear(&beside(plugins_root, id, NEW))?;
    clear(&beside(plugins_root, id, OLD))
}

/// Install `source_dir` as the plugin `id` and return its on/off state.
pub(super) fn install(
    plugins_root: &Path,
    source_dir: &Path,
    manifest: &PluginManifest,
) -> Result<bool, StoreError> {
    let id = manifest.id.as_str();
    let installed = plugins_root.join(id);
    let replacing = installed.exists();
    if same_directory(source_dir, &installed) {
        return record(plugins_root, manifest, replacing);
    }
    // Still aside after the restore: installing now would forget its on/off
    // state and leave it behind.
    let old = beside(plugins_root, id, OLD);
    if !replacing && old.exists() {
        return Err(StoreError::invalid(format!(
            "the version of '{id}' set aside by an earlier install could not be put back; \
             it is kept in '{}'",
            old.display()
        )));
    }
    let new = beside(plugins_root, id, NEW);
    clear(&new)?;
    let enabled = build(source_dir, &new, id)
        .and_then(|()| record(plugins_root, manifest, replacing))
        .and_then(|enabled| replace(plugins_root, &new, id).map(|()| enabled));
    if enabled.is_err() {
        let _ = fs::remove_dir_all(&new);
    }
    enabled
}

/// Copy the plugin into `new` and check that what landed there is it.
fn build(source_dir: &Path, new: &Path, id: &str) -> Result<(), StoreError> {
    copy_dir_durably(source_dir, new)?;
    let copied = load_and_validate_manifest(&new.join(PLUGIN_MANIFEST_FILE))?;
    if copied.id != id {
        return Err(StoreError::invalid(format!(
            "plugin '{id}' changed to '{}' while it was being copied",
            copied.id
        )));
    }
    Ok(())
}

/// The on/off state `id` keeps when it replaces a version. A new folder of
/// scripts is on, a new program off.
fn record(
    plugins_root: &Path,
    manifest: &PluginManifest,
    replacing: bool,
) -> Result<bool, StoreError> {
    let id = &manifest.id;
    let mut ignored = Vec::new();
    let mut state = load_state_file(plugins_root, &mut ignored);
    let kept = state.enabled.get(id).copied().filter(|_| replacing);
    // One replaced without a switch stands as it stood.
    let unswitched = || replacing && !programs::asks_first(plugins_root);
    let enabled = kept.unwrap_or_else(|| manifest.is_scripts() || unswitched());
    // A new program gets no line, so that the next launch says it is off.
    if enabled || kept.is_some() || !programs::asks_first(plugins_root) {
        state.enabled.insert(id.clone(), enabled);
    } else {
        state.enabled.remove(id);
    }
    save_state_file(plugins_root, &state)?;
    Ok(enabled)
}

fn replace(plugins_root: &Path, new: &Path, id: &str) -> Result<(), StoreError> {
    let installed = plugins_root.join(id);
    let old = beside(plugins_root, id, OLD);
    let had_one = installed.exists();
    // With nothing installed, a version set aside is the only one: leave it.
    if had_one {
        clear(&old)?;
        rename_folder(&installed, &old).map_err(|e| {
            StoreError::io(
                format!(
                    "could not move '{}' aside; close the feed that uses this plugin and try again",
                    installed.display()
                ),
                e,
            )
        })?;
    }
    if let Err(e) = rename_folder(new, &installed) {
        if had_one {
            restore(plugins_root);
        }
        return Err(StoreError::io(
            format!("could not move the new '{id}' into place"),
            e,
        ));
    }
    // The new version is in; a leftover is cleared by the next install.
    if had_one {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

fn clear(dir: &Path) -> Result<(), StoreError> {
    if !dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(dir)
        .map_err(|e| StoreError::io(format!("could not clear '{}'", dir.display()), e))
}
