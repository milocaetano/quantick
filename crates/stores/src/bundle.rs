//! One file that holds the whole cockpit, to copy, keep and carry to another
//! machine: every cockpit store's file, parsed, under that store's key. No
//! section knows it is in a bundle; a new store is one `COCKPIT_STORES` entry.
//!
//! Import is all-or-nothing: every section is parsed and every replacement
//! staged before any store is replaced ([`apply`]); only the final renames are
//! atomic one at a time, and a failure there is reported by name. Machine-local
//! keys are stripped on capture and kept on apply ([`CockpitStore::local_keys`]).

use crate::StoreError;
use std::path::{Path, PathBuf};

pub use quantick_workspace::bundle::Bundle;

use quantick_workspace::bundle::{
    CaptureFailure, CaptureStep, CaptureText, CaptureTransaction, CurrentText, FORMAT_VERSION,
    ImportFailure, ImportStep, ImportTransaction, InstalledStores,
};

use crate::home::CockpitStore;

/// Its own extension so the file picker can offer "quantick workspace".
pub const BUNDLE_EXTENSION: &str = "qws.toml";

/// The folder inside the documents shelf where exports land by default.
pub const BUNDLE_DIR: &str = "workspaces";

/// Where a store's file is; tests point it at scratch folders.
pub type StorePath<'a> = &'a dyn Fn(&CockpitStore) -> PathBuf;

/// Every store where it lives this run, through the window's resolver.
pub fn live_paths(store: &CockpitStore) -> PathBuf {
    (store.path)(store.file)
}

/// Read every cockpit store into one bundle. A missing file is skipped; a
/// file that exists but cannot be parsed is an error, since the bundle could
/// never be imported back.
pub fn capture(
    name: &str,
    stores: &[CockpitStore],
    path_of: StorePath<'_>,
) -> Result<Bundle, StoreError> {
    let mut step = CaptureTransaction::begin(name, stores);
    let mut current_path = PathBuf::new();
    loop {
        step = match step {
            CaptureStep::Read(read) => {
                current_path = path_of(&stores[read.store_index()]);
                let text = match std::fs::read_to_string(&current_path) {
                    Ok(text) => CaptureText::Text(text),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        CaptureText::Missing
                    }
                    Err(error) => CaptureText::Failed(error.to_string()),
                };
                read.complete(text)
            }
            CaptureStep::Finished(result) => {
                return result.map_err(|error| match error {
                    CaptureFailure::Read { message, .. } => StoreError::Invalid(format!(
                        "could not read {}: {message}",
                        current_path.display()
                    )),
                    CaptureFailure::Parse { message, .. } => StoreError::Parse(format!(
                        "{} is not readable: {message}",
                        current_path.display()
                    )),
                });
            }
        };
    }
}

/// Execute the core's validated staging/install protocol against real store paths.
/// Per-file installation remains atomic; a late rename can leave earlier stores installed.
pub fn apply<'stores>(
    bundle: &Bundle,
    stores: &'stores [CockpitStore],
    path_of: StorePath<'_>,
) -> Result<InstalledStores<'stores>, StoreError> {
    // A saves-off session opens no workspace file; checked before any store
    // path is resolved.
    quantick_workspace::write_refusal::guard_writes(&"workspace import")
        .map_err(|reason| StoreError::Refused(format!("nothing was opened: {reason}")))?;
    apply_with_rename(bundle, stores, path_of, |temp, live| {
        std::fs::rename(temp, live)
    })
}

/// [`apply`] with the final rename injected and without the saves-off check,
/// for recovery tests; every production caller goes through [`apply`].
pub fn apply_with_rename<'stores>(
    bundle: &Bundle,
    stores: &'stores [CockpitStore],
    path_of: StorePath<'_>,
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<InstalledStores<'stores>, StoreError> {
    let mut step = ImportTransaction::begin(bundle, stores);
    // Resolved once per Prepare, never eagerly before validation or earlier stages.
    let mut paths: Vec<Option<PathBuf>> = vec![None; stores.len()];
    loop {
        step = match step {
            ImportStep::Notice(notice) => {
                tracing::info!(target: "quantick::app", schema_version = 1_u8,
                    event_code = "WORKSPACE_SECTION_UNKNOWN", section = %notice.key(),
                    action = "skip_section", "a workspace file names a store this build does not have");
                notice.acknowledge()
            }
            ImportStep::Prepare(prepare) => {
                let index = prepare.store_index();
                let path = path_of(&stores[index]);
                let current = if prepare.needs_current_text() {
                    std::fs::read_to_string(&path)
                        .map_or(CurrentText::Unavailable, CurrentText::Available)
                } else {
                    CurrentText::Unavailable
                };
                paths[index] = Some(path);
                prepare.complete(current)
            }
            ImportStep::Stage(stage) => {
                let path = resolved_path(&paths, stage.store_index());
                let result = quantick_workspace::durable_file::write_synced(
                    &path.with_extension("importing"),
                    stage.text().as_bytes(),
                );
                stage.complete(result)
            }
            ImportStep::Install(install) => {
                let path = resolved_path(&paths, install.store_index());
                let result = rename(&path.with_extension("importing"), path);
                install.complete(result)
            }
            ImportStep::Cleanup(cleanup) => {
                let path = resolved_path(&paths, cleanup.store_index());
                let _ = std::fs::remove_file(path.with_extension("importing"));
                cleanup.complete()
            }
            ImportStep::Finished(result) => {
                return result.map_err(|error| import_error(error, stores, &paths));
            }
        };
    }
}

/// The path `Prepare` recorded for a store; every later step of that store follows it.
#[allow(
    clippy::expect_used,
    reason = "the import state machine yields Prepare before Stage, Install and Cleanup of the same store"
)]
fn resolved_path(paths: &[Option<PathBuf>], index: usize) -> &PathBuf {
    paths[index]
        .as_ref()
        .expect("Prepare resolved this store's path")
}

fn version_refused(found: u32) -> StoreError {
    StoreError::Invalid(format!(
        "workspace file version {found} (this build reads {FORMAT_VERSION})"
    ))
}

fn import_error(
    error: ImportFailure,
    stores: &[CockpitStore],
    paths: &[Option<PathBuf>],
) -> StoreError {
    match error {
        ImportFailure::Version(found) => version_refused(found),
        ImportFailure::InvalidSection { store_index, error } => StoreError::Invalid(format!(
            "section \"{}\" is not valid: {error}",
            stores[store_index].key
        )),
        ImportFailure::RenderSection { store_index, error } => StoreError::Parse(format!(
            "section \"{}\" cannot be written: {error}",
            stores[store_index].key
        )),
        ImportFailure::Stage { store_index, error } => StoreError::Invalid(format!(
            "could not stage {}: {error}. Nothing was changed.",
            resolved_path(paths, store_index).display()
        )),
        ImportFailure::Install {
            store_index,
            installed,
            total,
            error,
        } => StoreError::Invalid(format!(
            "replaced {installed} of {total} settings groups, then {} failed: {error}. Open the file again to finish.",
            resolved_path(paths, store_index).display()
        )),
    }
}

/// Read a bundle from disk, refusing anything that is not one.
pub fn read(path: &Path) -> Result<Bundle, StoreError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| StoreError::io(format!("could not read {}", path.display()), error))?;
    let bundle: Bundle = toml::from_str(&text).map_err(|error| {
        StoreError::Parse(format!(
            "{} is not a quantick workspace: {error}",
            path.display()
        ))
    })?;
    // Only the version here; per-section checks belong to `apply`, so each
    // section is validated (and logged) once per import.
    if bundle.version != FORMAT_VERSION {
        return Err(version_refused(bundle.version));
    }
    Ok(bundle)
}

/// Write a bundle, creating its folder; a saves-off session is refused first.
pub fn write(path: &Path, bundle: &Bundle) -> Result<(), StoreError> {
    quantick_workspace::write_refusal::guard_write(path)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            StoreError::io(format!("could not create {}", parent.display()), error)
        })?;
    }
    let text = toml::to_string_pretty(bundle)
        .map_err(|error| StoreError::Parse(format!("could not write the workspace: {error}")))?;
    crate::atomic_write::atomic_write(path, text)
        .map_err(|error| StoreError::io("could not save the workspace", error))
}

/// The recent entries whose file is still there, newest first. The stored
/// list is left alone: an unplugged drive's entries come back later.
pub fn existing_recent(recent: &[String]) -> Vec<PathBuf> {
    recent
        .iter()
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .collect()
}

/// The Open-recent label: the file name without the bundle extension.
pub fn recent_label(path: &Path) -> String {
    path.file_name()
        .map(|name| {
            let text = name.to_string_lossy();
            text.strip_suffix(&format!(".{BUNDLE_EXTENSION}"))
                .unwrap_or(&text)
                .to_owned()
        })
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// `left_out` is what the bundle still does not carry.
pub fn exported_note(path: &Path, stores: usize, left_out: &str) -> String {
    format!(
        "Workspace exported to {} — {stores} settings groups{left_out}",
        path.display()
    )
}

pub fn imported_note(path: &Path, stores: usize) -> String {
    format!(
        "Workspace \"{}\" opened — {stores} settings groups restored",
        recent_label(path)
    )
}

pub fn not_exported_note(error: &str) -> String {
    format!("Workspace not exported — {error}")
}

pub fn not_opened_note(error: &str) -> String {
    format!("Workspace not opened — {error}")
}

pub const PICKER_LOST_NOTE: &str = "The file chooser could not open — see the log. Try again.";

pub fn cockpit_home_note(home: Option<&Path>) -> String {
    match home {
        Some(home) => format!("Cockpit saved in {}", home.display()),
        None => "This system reports no documents folder — quantick keeps the cockpit beside \
                 wherever it was launched from"
            .to_owned(),
    }
}

/// A file name for `name`: only characters Windows forbids are replaced,
/// never transliterated.
pub fn file_name_for(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|character| match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            other if other.is_control() => '-',
            other => other,
        })
        .collect();
    let trimmed = safe.trim().trim_end_matches('.');
    let stem = if trimmed.is_empty() {
        "workspace"
    } else {
        trimmed
    };
    format!("{stem}.{BUNDLE_EXTENSION}")
}

#[cfg(test)]
#[path = "bundle_tests.rs"]
mod tests;
