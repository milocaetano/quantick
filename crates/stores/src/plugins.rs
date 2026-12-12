//! Headless provider plugin registry and local catalog source.
//!
//! Owns discovery, installation, enable/disable state, and uninstallation of
//! out-of-process provider plugins under a caller-supplied plugins root
//! directory, plus [`LocalCatalogSource`] implementing
//! [`quantick_sources::plugin_catalog::PluginCatalogSource`] for offline
//! discovery.
//!
//! Strictly headless: no async, no network, no wall clock, deterministic
//! ordering (`BTreeMap` / sorted `Vec`), and every state file write goes
//! through [`crate::atomic_write::atomic_write`].

use crate::StoreError;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use quantick_sources::plugin::{PluginManifest, validate_plugin_id};
use quantick_sources::plugin_catalog::{
    PluginCatalogEntry, PluginCatalogSource, StaticPluginCatalog,
};
use serde::{Deserialize, Serialize};

/// Filename of each plugin's static manifest inside its install directory.
pub const PLUGIN_MANIFEST_FILE: &str = "plugin.toml";

/// Filename of the enabled/disabled state map at the plugins root.
pub const PLUGINS_STATE_FILE: &str = "plugins-state.toml";

/// One validated plugin installed under the plugins root directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub install_dir: PathBuf,
    pub enabled: bool,
}

/// A non-fatal problem encountered while scanning a plugin directory or state
/// file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDiagnostic {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PluginsStateFile {
    #[serde(default)]
    enabled: BTreeMap<String, bool>,
}

/// Headless view of installed provider plugins and their enabled state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginRegistry {
    installed: Vec<InstalledPlugin>,
    diagnostics: Vec<PluginDiagnostic>,
}

impl PluginRegistry {
    /// Scan `<plugins_root>/*/plugin.toml`, validate every manifest, and merge
    /// enabled flags from `<plugins_root>/plugins-state.toml`.
    ///
    /// Invalid manifests or a malformed state file are recorded in
    /// [`Self::diagnostics`] rather than panicking or aborting discovery of
    /// other plugins. Plugins not explicitly listed in `plugins-state.toml`
    /// default to enabled.
    #[must_use]
    pub fn discover(plugins_root: &Path) -> Self {
        let mut diagnostics = Vec::new();
        let state = load_state_file(plugins_root, &mut diagnostics);

        if !plugins_root.exists() {
            return Self {
                installed: Vec::new(),
                diagnostics,
            };
        }

        let mut subdirs = match list_subdirectories(plugins_root) {
            Ok(dirs) => dirs,
            Err(error) => {
                diagnostics.push(PluginDiagnostic {
                    path: plugins_root.to_path_buf(),
                    error: error.to_string(),
                });
                return Self {
                    installed: Vec::new(),
                    diagnostics,
                };
            }
        };
        subdirs.sort();

        let mut installed = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for dir in subdirs {
            let manifest_path = dir.join(PLUGIN_MANIFEST_FILE);
            if !manifest_path.exists() {
                continue;
            }
            match load_and_validate_manifest(&manifest_path) {
                Ok(manifest) => {
                    if !seen_ids.insert(manifest.id.clone()) {
                        diagnostics.push(PluginDiagnostic {
                            path: manifest_path,
                            error: format!("duplicate plugin id '{}'", manifest.id),
                        });
                        continue;
                    }
                    let enabled = state.enabled.get(&manifest.id).copied().unwrap_or(true);
                    installed.push(InstalledPlugin {
                        manifest,
                        install_dir: dir,
                        enabled,
                    });
                }
                Err(error) => {
                    diagnostics.push(PluginDiagnostic {
                        path: manifest_path,
                        error: error.to_string(),
                    });
                }
            }
        }

        installed.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        Self {
            installed,
            diagnostics,
        }
    }

    /// Validate `<source_dir>/plugin.toml`, copy the plugin directory into
    /// `<plugins_root>/<manifest.id>/`, mark it enabled in `plugins-state.toml`
    /// via durable write, and return the installed record.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error if the manifest is missing or invalid,
    /// copying fails, or persisting the state file fails.
    pub fn install_from_dir(
        plugins_root: &Path,
        source_dir: &Path,
    ) -> Result<InstalledPlugin, StoreError> {
        let manifest_path = source_dir.join(PLUGIN_MANIFEST_FILE);
        let manifest = load_and_validate_manifest(&manifest_path)?;

        fs::create_dir_all(plugins_root).map_err(|e| {
            StoreError::io(
                format!("could not create plugins root '{}'", plugins_root.display()),
                e,
            )
        })?;

        let dest_dir = plugins_root.join(&manifest.id);
        let same_dir = same_directory(source_dir, &dest_dir);
        if !same_dir {
            if dest_dir.exists() {
                fs::remove_dir_all(&dest_dir).map_err(|e| {
                    StoreError::io(
                        format!(
                            "could not replace existing plugin directory '{}'",
                            dest_dir.display()
                        ),
                        e,
                    )
                })?;
            }
            copy_dir_durably(source_dir, &dest_dir)?;
        }

        let mut ignored = Vec::new();
        let mut state = load_state_file(plugins_root, &mut ignored);
        state.enabled.insert(manifest.id.clone(), true);
        save_state_file(plugins_root, &state)?;

        Ok(InstalledPlugin {
            manifest,
            install_dir: dest_dir,
            enabled: true,
        })
    }

    /// Enable or disable an installed plugin in `<plugins_root>/plugins-state.toml`.
    ///
    /// # Errors
    ///
    /// Returns an error if `plugin_id` is invalid, the plugin is not installed,
    /// or saving the state file fails.
    pub fn set_enabled(
        plugins_root: &Path,
        plugin_id: &str,
        enabled: bool,
    ) -> Result<(), StoreError> {
        validate_plugin_id(plugin_id).map_err(StoreError::Invalid)?;
        let manifest_path = plugins_root.join(plugin_id).join(PLUGIN_MANIFEST_FILE);
        if !manifest_path.is_file() {
            return Err(StoreError::invalid(format!(
                "plugin '{plugin_id}' is not installed"
            )));
        }

        let mut ignored = Vec::new();
        let mut state = load_state_file(plugins_root, &mut ignored);
        state.enabled.insert(plugin_id.to_string(), enabled);
        save_state_file(plugins_root, &state)
    }

    /// Remove `<plugins_root>/<plugin_id>/` and clear its entry from
    /// `plugins-state.toml`.
    ///
    /// # Errors
    ///
    /// Returns an error if `plugin_id` is invalid, the plugin is not installed,
    /// or removal / state persistence fails.
    pub fn uninstall(plugins_root: &Path, plugin_id: &str) -> Result<(), StoreError> {
        validate_plugin_id(plugin_id).map_err(StoreError::Invalid)?;
        let plugin_dir = plugins_root.join(plugin_id);
        if !plugin_dir.exists() {
            return Err(StoreError::invalid(format!(
                "plugin '{plugin_id}' is not installed"
            )));
        }
        fs::remove_dir_all(&plugin_dir).map_err(|e| {
            StoreError::io(
                format!(
                    "could not remove plugin directory '{}'",
                    plugin_dir.display()
                ),
                e,
            )
        })?;

        let mut ignored = Vec::new();
        let mut state = load_state_file(plugins_root, &mut ignored);
        state.enabled.remove(plugin_id);
        save_state_file(plugins_root, &state)
    }

    /// All valid installed plugins, sorted by `manifest.id`.
    #[must_use]
    pub fn installed(&self) -> &[InstalledPlugin] {
        &self.installed
    }

    /// Non-fatal diagnostics recorded during [`Self::discover`].
    #[must_use]
    pub fn diagnostics(&self) -> &[PluginDiagnostic] {
        &self.diagnostics
    }

    /// Look up an installed plugin by its exact kebab-case `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&InstalledPlugin> {
        self.installed
            .iter()
            .find(|plugin| plugin.manifest.id == id)
    }

    /// All currently enabled installed plugins, in sorted `id` order.
    #[must_use]
    pub fn enabled_plugins(&self) -> Vec<&InstalledPlugin> {
        self.installed
            .iter()
            .filter(|plugin| plugin.enabled)
            .collect()
    }

    /// `(manifest, install_dir)` pairs for all enabled plugins, in sorted `id` order.
    #[must_use]
    pub fn enabled_manifests(&self) -> Vec<(PluginManifest, PathBuf)> {
        self.enabled_plugins()
            .into_iter()
            .map(|p| (p.manifest.clone(), p.install_dir.clone()))
            .collect()
    }
}

/// Offline [`PluginCatalogSource`] backed by one or more local directories
/// containing `<dir>/<plugin>/plugin.toml` (or `<dir>/plugin.toml`) manifests.
#[derive(Debug, Clone)]
pub struct LocalCatalogSource {
    catalog: StaticPluginCatalog,
    source_dirs: BTreeMap<String, PathBuf>,
}

impl LocalCatalogSource {
    /// Scan `roots` in order and build a deterministic offline catalog.
    ///
    /// When multiple roots contain a plugin with the same `id`, the first root
    /// wins. Invalid or unreadable manifests are skipped without failing.
    #[must_use]
    pub fn from_dirs<I, P>(roots: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut entries_by_id: BTreeMap<String, PluginCatalogEntry> = BTreeMap::new();
        let mut source_dirs: BTreeMap<String, PathBuf> = BTreeMap::new();

        for root in roots {
            let root = root.as_ref();
            if !root.is_dir() {
                continue;
            }
            let mut candidates = Vec::new();
            if root.join(PLUGIN_MANIFEST_FILE).is_file() {
                candidates.push(root.to_path_buf());
            }
            if let Ok(mut subdirs) = list_subdirectories(root) {
                subdirs.sort();
                candidates.extend(subdirs);
            }
            for dir in candidates {
                let manifest_path = dir.join(PLUGIN_MANIFEST_FILE);
                if !manifest_path.is_file() {
                    continue;
                }
                let Ok(manifest) = load_and_validate_manifest(&manifest_path) else {
                    continue;
                };
                if entries_by_id.contains_key(&manifest.id) {
                    continue;
                }
                let entry = PluginCatalogEntry::from(&manifest);
                source_dirs.insert(manifest.id.clone(), dir);
                entries_by_id.insert(manifest.id, entry);
            }
        }

        let entries: Vec<PluginCatalogEntry> = entries_by_id.into_values().collect();
        Self {
            catalog: StaticPluginCatalog::new(entries),
            source_dirs,
        }
    }

    /// The local source directory that provided `id`, for passing to
    /// [`PluginRegistry::install_from_dir`].
    #[must_use]
    pub fn source_dir(&self, id: &str) -> Option<&Path> {
        self.source_dirs.get(id).map(PathBuf::as_path)
    }
}

impl PluginCatalogSource for LocalCatalogSource {
    fn search(&self, query: &str) -> Vec<PluginCatalogEntry> {
        self.catalog.search(query)
    }

    fn describe(&self, id: &str) -> Option<PluginCatalogEntry> {
        self.catalog.describe(id)
    }
}

fn load_and_validate_manifest(manifest_path: &Path) -> Result<PluginManifest, StoreError> {
    let raw = fs::read_to_string(manifest_path).map_err(|e| {
        StoreError::io(
            format!("could not read manifest '{}'", manifest_path.display()),
            e,
        )
    })?;
    let manifest: PluginManifest = toml::from_str(&raw).map_err(|e| {
        StoreError::Parse(format!(
            "invalid TOML in manifest '{}': {e}",
            manifest_path.display()
        ))
    })?;
    manifest.validate().map_err(StoreError::Invalid)?;
    Ok(manifest)
}

fn load_state_file(
    plugins_root: &Path,
    diagnostics: &mut Vec<PluginDiagnostic>,
) -> PluginsStateFile {
    let state_path = plugins_root.join(PLUGINS_STATE_FILE);
    if !state_path.exists() {
        return PluginsStateFile::default();
    }
    match fs::read_to_string(&state_path) {
        Ok(raw) => match toml::from_str::<PluginsStateFile>(&raw) {
            Ok(state) => state,
            Err(error) => {
                diagnostics.push(PluginDiagnostic {
                    path: state_path,
                    error: format!("invalid TOML in plugins state file: {error}"),
                });
                PluginsStateFile::default()
            }
        },
        Err(error) => {
            diagnostics.push(PluginDiagnostic {
                path: state_path,
                error: format!("could not read plugins state file: {error}"),
            });
            PluginsStateFile::default()
        }
    }
}

fn save_state_file(plugins_root: &Path, state: &PluginsStateFile) -> Result<(), StoreError> {
    fs::create_dir_all(plugins_root).map_err(|e| {
        StoreError::io(
            format!("could not create plugins root '{}'", plugins_root.display()),
            e,
        )
    })?;
    let serialized = toml::to_string_pretty(state)
        .map_err(|e| StoreError::Parse(format!("could not serialize plugins state: {e}")))?;
    let state_path = plugins_root.join(PLUGINS_STATE_FILE);
    crate::atomic_write::atomic_write(&state_path, serialized).map_err(|e| {
        StoreError::io(
            format!("could not write plugins state '{}'", state_path.display()),
            e,
        )
    })
}

fn list_subdirectories(root: &Path) -> Result<Vec<PathBuf>, StoreError> {
    let entries = fs::read_dir(root)
        .map_err(|e| StoreError::io(format!("could not list directory '{}'", root.display()), e))?;
    let mut dirs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| {
            StoreError::io(
                format!("could not read directory entry in '{}'", root.display()),
                e,
            )
        })?;
        let path = entry.path();
        if path.is_dir() {
            dirs.push(path);
        }
    }
    Ok(dirs)
}

fn same_directory(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

/// Recursively copy `src` into `dst` using the store's durable writer so
/// every installed file passes the write gate and crash-safe sync/rename.
fn copy_dir_durably(src: &Path, dst: &Path) -> Result<(), StoreError> {
    fs::create_dir_all(dst).map_err(|e| {
        StoreError::io(format!("could not create directory '{}'", dst.display()), e)
    })?;
    let entries = fs::read_dir(src).map_err(|e| {
        StoreError::io(
            format!("could not read source directory '{}'", src.display()),
            e,
        )
    })?;
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| {
            StoreError::io(format!("could not read entry in '{}'", src.display()), e)
        })?;
        paths.push(entry.path());
    }
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name() else {
            continue;
        };
        let target = dst.join(name);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| StoreError::io(format!("could not stat '{}'", path.display()), e))?;
        if meta.file_type().is_symlink() {
            return Err(StoreError::invalid(format!(
                "refusing to install symlink '{}' inside plugin directory",
                path.display()
            )));
        }
        if meta.is_dir() {
            copy_dir_durably(&path, &target)?;
        } else if meta.is_file() {
            let bytes = fs::read(&path)
                .map_err(|e| StoreError::io(format!("could not read '{}'", path.display()), e))?;
            crate::atomic_write::atomic_write(&target, bytes).map_err(|e| {
                StoreError::io(format!("could not install '{}'", target.display()), e)
            })?;
            #[cfg(unix)]
            {
                let _ = fs::set_permissions(&target, meta.permissions());
            }
        }
    }
    Ok(())
}
