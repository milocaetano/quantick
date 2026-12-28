//! Replacing an installed plugin's folder so that one whole version is always
//! there: the new one is built beside it under a dot name, which no plugin id
//! can take, and renamed into place.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;

/// The folder a new version is copied into before it is swapped in.
const NEW: &str = ".new";
/// The folder the installed version is moved to while the new one takes over.
const OLD: &str = ".old";

pub(super) fn is_working_folder(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

fn beside(plugins_root: &Path, id: &str, suffix: &str) -> PathBuf {
    plugins_root.join(format!(".{id}{suffix}"))
}

/// Put back a version set aside by a swap that never finished.
pub(super) fn restore(plugins_root: &Path) {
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
            && let Err(error) = fs::rename(&dir, &installed)
        {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PLUGIN_RESTORE_FAILED",
                path = %dir.display(),
                %error,
                action = "left_set_aside",
                "cannot put back a plugin whose replacement did not finish"
            );
        }
    }
}

/// Install `source_dir` as the plugin `id` and return its on/off state.
pub(super) fn install(
    plugins_root: &Path,
    source_dir: &Path,
    id: &str,
) -> Result<bool, StoreError> {
    restore(plugins_root);
    let installed = plugins_root.join(id);
    if same_directory(source_dir, &installed) {
        return record(plugins_root, id);
    }
    let new = beside(plugins_root, id, NEW);
    clear(&new)?;
    let enabled = build(source_dir, &new, id)
        .and_then(|()| record(plugins_root, id))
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

/// The on/off state of `id`, written down as enabled when it has none.
fn record(plugins_root: &Path, id: &str) -> Result<bool, StoreError> {
    let mut ignored = Vec::new();
    let mut state = load_state_file(plugins_root, &mut ignored);
    let enabled = *state.enabled.entry(id.to_owned()).or_insert(true);
    save_state_file(plugins_root, &state)?;
    Ok(enabled)
}

fn replace(plugins_root: &Path, new: &Path, id: &str) -> Result<(), StoreError> {
    let installed = plugins_root.join(id);
    let old = beside(plugins_root, id, OLD);
    clear(&old)?;
    let had_one = installed.exists();
    if had_one {
        fs::rename(&installed, &old).map_err(|e| {
            StoreError::io(
                format!(
                    "could not move '{}' aside; close the feed that uses this plugin and try again",
                    installed.display()
                ),
                e,
            )
        })?;
    }
    if let Err(e) = fs::rename(new, &installed) {
        if had_one {
            restore(plugins_root);
        }
        return Err(StoreError::io(
            format!("could not move the new '{id}' into place"),
            e,
        ));
    }
    // The new version is in; a leftover is cleared by the next install.
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

fn clear(dir: &Path) -> Result<(), StoreError> {
    if !dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(dir)
        .map_err(|e| StoreError::io(format!("could not clear '{}'", dir.display()), e))
}
