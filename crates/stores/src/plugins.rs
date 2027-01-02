//! Headless plugin registry.
//!
//! Owns discovery, installation, enable/disable state, and uninstallation of
//! plugins under a caller-supplied plugins root directory: out-of-process
//! providers and folders of scripts. It also switches the built-in MetaTrader.
//! A second root, read only, holds what quantick ships ([`set_shipped_root`]):
//! a folder there is on unless switched off, its switch is kept in the user's
//! root, and the user's own folder of the same id is used in its place.
//!
//! Strictly headless: no async, no network, no wall clock, deterministic
//! ordering (`BTreeMap` / sorted `Vec`), and every state file write goes
//! through [`crate::atomic_write::atomic_write`].

use crate::StoreError;
use crate::versioned_store::{self, Format};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use quantick_sources::config::built_in_providers;
use quantick_sources::plugin::{PluginFeed, PluginManifest, validate_plugin_id};
use quantick_workspace::market_list::{MissingPlugin, PluginMissing};
use serde::{Deserialize, Serialize};

/// Filename of each plugin's static manifest inside its install directory.
pub const PLUGIN_MANIFEST_FILE: &str = "plugin.toml";

/// Filename of the enabled/disabled state map at the plugins root.
pub const PLUGINS_STATE_FILE: &str = "plugins-state.toml";
/// The state file carries no `version` key yet, so every file reads as this one.
const PLUGINS_STATE_VERSION: u32 = 1;

/// One validated plugin installed under the plugins root directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub manifest: PluginManifest,
    pub install_dir: PathBuf,
    pub enabled: bool,
}

impl InstalledPlugin {
    /// The screen files of this folder, each by name and text, in order.
    ///
    /// # Errors
    ///
    /// The first that cannot be read or is too large, with why.
    pub fn screen_files(&self) -> std::io::Result<Vec<(String, String)>> {
        let read = |file: &String| {
            let path = self.install_dir.join(file);
            let refused =
                |why: &dyn std::fmt::Display| std::io::Error::other(format!("{file}: {why}"));
            let text = fs::read_to_string(path).map_err(|error| refused(&error))?;
            if text.len() > crate::script_library::MAX_SOURCE_BYTES {
                return Err(refused(&"it is too large"));
            }
            Ok((file.clone(), text))
        };
        self.manifest.screen.iter().map(read).collect()
    }
}

/// A non-fatal problem encountered while scanning a plugin directory or state
/// file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginDiagnostic {
    pub path: PathBuf,
    pub error: String,
}

/// What this launch found wrong with the plugins, for the launch toast.
static LAUNCH_NOTICE: OnceLock<String> = OnceLock::new();

/// The plugins root this launch loaded from.
static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// The folder of the plugins quantick ships, set once by the launch.
static SHIPPED_ROOT: OnceLock<PathBuf> = OnceLock::new();

/// The providers the loaded config's feeds name, each with its first feed's
/// name, whether or not anything here answers for them.
static NAMED: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// [`NAMED`]; empty before the launch loaded the config.
#[must_use]
pub fn named_providers() -> &'static [(String, String)] {
    NAMED.get().map_or(&[], Vec::as_slice)
}

pub(crate) fn set_named_providers<'a>(feeds: impl Iterator<Item = (&'a str, &'a str)>) {
    let mut named: Vec<(String, String)> = Vec::new();
    for (provider, name) in feeds {
        if !named.iter().any(|(seen, _)| seen == provider) {
            named.push((provider.to_owned(), name.to_owned()));
        }
    }
    let _ = NAMED.set(named);
}

/// Name the folder of the shipped plugins, for every later discovery.
pub fn set_shipped_root(root: PathBuf) {
    let _ = SHIPPED_ROOT.set(root);
}

fn shipped_root() -> Option<&'static Path> {
    SHIPPED_ROOT.get().map(PathBuf::as_path)
}

/// Where this run's plugins are; `None` before the launch loaded them.
#[must_use]
pub fn root() -> Option<&'static Path> {
    ROOT.get().map(PathBuf::as_path)
}

pub(crate) fn set_root(root: &Path) {
    let _ = ROOT.set(root.to_path_buf());
}

/// One line for each plugin problem this launch met; `None` without one.
#[must_use]
pub fn launch_notice() -> Option<String> {
    LAUNCH_NOTICE.get().cloned()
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
    /// The state file: each plugin or built-in provider a switch was set on.
    switches: BTreeMap<String, bool>,
    diagnostics: Vec<PluginDiagnostic>,
}

impl PluginRegistry {
    /// Scan `<plugins_root>/*/plugin.toml` and then the shipped root, validate
    /// every manifest, and merge enabled flags from
    /// `<plugins_root>/plugins-state.toml`.
    ///
    /// Invalid manifests or a malformed state file are recorded in
    /// [`Self::diagnostics`] rather than panicking or aborting discovery of
    /// other plugins. Plugins not explicitly listed in `plugins-state.toml`
    /// default to enabled, except a program plugin of `plugins_root` first seen
    /// after the baseline ([`PROGRAMS_BASELINE_FILE`]), which is off.
    #[must_use]
    pub fn discover(plugins_root: &Path) -> Self {
        Self::discover_with(plugins_root, shipped_root())
    }

    /// [`Self::discover`] with the shipped root handed in.
    /// Only what ships, all on: for a run with no usable data folder.
    pub(crate) fn shipped() -> Self {
        Self::shipped_in(shipped_root())
    }

    fn shipped_in(root: Option<&Path>) -> Self {
        let mut shipped = Self::discover_with(Path::new(""), root);
        shipped
            .installed
            .iter_mut()
            .for_each(|one| one.enabled = true);
        shipped
    }

    fn discover_with(plugins_root: &Path, shipped_root: Option<&Path>) -> Self {
        let mut diagnostics = Vec::new();
        let state = load_state_file(plugins_root, &mut diagnostics);

        if plugins_root.exists() {
            diagnostics.extend(swap::restore(plugins_root));
        }
        let asks_first = programs::asks_first(plugins_root);
        let mut listed = |root: &Path| {
            if !root.exists() {
                return Vec::new();
            }
            let mut dirs = list_subdirectories(root).unwrap_or_else(|error| {
                diagnostics.push(PluginDiagnostic {
                    path: root.to_path_buf(),
                    error: error.to_string(),
                });
                Vec::new()
            });
            dirs.sort();
            dirs
        };
        // The user's own first, so that theirs is the one kept of an id.
        let mut subdirs: Vec<(PathBuf, bool)> = listed(plugins_root)
            .into_iter()
            .map(|dir| (dir, false))
            .collect();
        let shipped = shipped_root.map(&mut listed).unwrap_or_default();
        subdirs.extend(shipped.into_iter().map(|dir| (dir, true)));

        let mut installed = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for (dir, is_shipped) in subdirs {
            // A half-made or set-aside install is no plugin.
            if swap::is_working_folder(&dir) {
                continue;
            }
            let manifest_path = dir.join(PLUGIN_MANIFEST_FILE);
            if !manifest_path.exists() {
                continue;
            }
            match load_and_validate_manifest(&manifest_path) {
                Ok(manifest) => {
                    if !seen_ids.insert(manifest.id.clone()) {
                        if is_shipped {
                            continue;
                        }
                        diagnostics.push(PluginDiagnostic {
                            path: manifest_path,
                            error: format!("duplicate plugin id '{}'", manifest.id),
                        });
                        continue;
                    }
                    for family in &manifest.asset_families {
                        let prefix = family.strip_suffix('*');
                        if prefix.is_none_or(str::is_empty) {
                            diagnostics.push(PluginDiagnostic {
                                path: manifest_path.clone(),
                                error: format!(
                                    "asset family '{family}' joins no contracts; write a prefix \
                                     and '*', as in 'WIN*'"
                                ),
                            });
                        }
                    }
                    let new_is_on = is_shipped || manifest.is_scripts() || !asks_first;
                    let switch = state.enabled.get(&manifest.id).copied();
                    let enabled = switch.unwrap_or(new_is_on);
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
            switches: state.enabled,
            diagnostics,
        }
    }

    /// Validate `<source_dir>/plugin.toml` and install the plugin directory as
    /// `<plugins_root>/<manifest.id>/`, returning the installed record. It is
    /// copied beside the installed one, checked, and only then swapped in. A
    /// new program is marked off, a new folder of scripts on; a reinstalled one
    /// keeps its on/off state.
    ///
    /// # Errors
    ///
    /// Returns a human-readable error if the manifest is missing or invalid,
    /// copying fails, persisting the state file fails or the folders cannot be
    /// swapped. A version already installed is then left as it was, and the
    /// error says so.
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
        // First, so that a version set aside counts as installed.
        swap::restore(plugins_root);
        let replacing = dest_dir.exists();
        let enabled = swap::install(plugins_root, source_dir, &manifest).map_err(|error| {
            if replacing {
                StoreError::invalid(format!(
                    "{error}; the installed '{}' was kept as it was",
                    manifest.id
                ))
            } else {
                error
            }
        })?;

        Ok(InstalledPlugin {
            manifest,
            install_dir: dest_dir,
            enabled,
        })
    }

    /// Enable or disable an installed plugin or a built-in provider in `<plugins_root>/plugins-state.toml`.
    ///
    /// # Errors
    ///
    /// Returns an error if `plugin_id` is invalid, names no built-in provider
    /// and no installed plugin, or saving the state file fails.
    pub fn set_enabled(
        plugins_root: &Path,
        plugin_id: &str,
        enabled: bool,
    ) -> Result<(), StoreError> {
        validate_plugin_id(plugin_id)?;
        let manifest_path = plugins_root.join(plugin_id).join(PLUGIN_MANIFEST_FILE);
        let built_in = built_in_providers().iter().any(|one| one.id == plugin_id);
        let shipped = shipped_root().map(|root| root.join(plugin_id));
        let shipped = shipped.is_some_and(|dir| dir.join(PLUGIN_MANIFEST_FILE).is_file());
        let offered = || Self::discover(plugins_root).answered(plugin_id);
        if !built_in && !shipped && !manifest_path.is_file() && !offered() {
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
        validate_plugin_id(plugin_id)?;
        swap::restore(plugins_root);
        let plugin_dir = plugins_root.join(plugin_id);
        if !plugin_dir.exists() {
            return Err(StoreError::invalid(format!(
                "plugin '{plugin_id}' is not installed"
            )));
        }
        // Before the folder: a version left aside would be put back later.
        swap::discard(plugins_root, plugin_id)?;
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

    /// Whether `id` is on: as switched, else as the installed plugin of that id
    /// stands, else on.
    #[must_use]
    pub fn is_on(&self, id: &str) -> bool {
        let unswitched = || self.get(id).is_none_or(|plugin| plugin.enabled);
        self.switches.get(id).copied().unwrap_or_else(unswitched)
    }

    /// Whether an installed plugin is `id` or offers a feed of that id.
    #[must_use]
    pub fn answered(&self, id: &str) -> bool {
        self.installed
            .iter()
            .any(|plugin| plugin.manifest.answers(id))
    }

    /// Why no feed of `provider` can stream, from what is installed and
    /// switched; `None` when an enabled plugin answers it. A built-in provider
    /// switched off has no feeds left to ask for.
    #[must_use]
    pub fn missing(&self, provider: &str) -> Option<MissingPlugin> {
        let installed = self.installed.iter();
        let answers: Vec<&InstalledPlugin> = installed
            .filter(|plugin| plugin.manifest.answers(provider))
            .collect();
        if answers.iter().any(|one| self.is_on(&one.manifest.id)) {
            return None;
        }
        let own = answers.iter().find(|one| one.manifest.id == provider);
        if let Some(off) = own.or_else(|| answers.first()) {
            return Some(MissingPlugin {
                plugin: off.manifest.name.clone(),
                why: PluginMissing::Off,
            });
        }
        if built_in_providers().iter().any(|one| one.id == provider) {
            return None;
        }
        let mut problems = self.diagnostics.iter();
        let unread = problems.any(|problem| {
            !problem.path.ends_with(PLUGINS_STATE_FILE) && !self.loaded(&problem.path)
        });
        Some(MissingPlugin {
            plugin: provider.to_owned(),
            why: match unread {
                true => PluginMissing::Unreadable,
                false => PluginMissing::NotInstalled,
            },
        })
    }

    /// The built-in providers, each with whether it is on. An installed plugin
    /// that answers for one is listed in its place.
    pub fn built_in(&self) -> impl Iterator<Item = (&'static PluginManifest, bool)> {
        let all = built_in_providers().iter();
        let shown = all.filter(|one| !self.answered(&one.id));
        shown.map(|one| (one, self.is_on(&one.id)))
    }

    /// The feeds installed plugins offer under ids of their own, each with its
    /// plugin and whether it runs: its own switch and the plugin's. A plugin's
    /// own id is its own row.
    pub fn offered(&self) -> impl Iterator<Item = (&InstalledPlugin, PluginFeed, bool)> {
        self.installed.iter().flat_map(move |plugin| {
            let own = &plugin.manifest.id;
            let feeds = plugin.manifest.feeds.iter();
            let others = feeds.filter(move |feed| feed.id != *own);
            others.map(move |feed| (plugin, feed.clone(), plugin.enabled && self.is_on(&feed.id)))
        })
    }

    /// Log every problem of [`Self::diagnostics`] and keep it, with `also`,
    /// for [`launch_notice`]. The state file's own is the store's to tell.
    pub(crate) fn report(&self, also: Option<&str>) {
        for PluginDiagnostic { path, error } in &self.diagnostics {
            if !path.ends_with(PLUGINS_STATE_FILE) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PLUGIN_PROBLEM",
                    path = %path.display(),
                    %error,
                    action = if self.loaded(path) { "plugin_loaded" } else { "plugin_skipped" },
                    "a plugin on disk has a problem"
                );
            }
        }
        let mut lines = self.problems();
        lines.extend(self.new_programs());
        lines.extend(also.map(str::to_owned));
        if !lines.is_empty() {
            let _ = LAUNCH_NOTICE.set(lines.join("\n"));
        }
    }

    /// One line for each folder with a problem, naming the folder and no
    /// path to it: it also reaches agents.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let problems = self.diagnostics.iter();
        problems
            .filter(|problem| !problem.path.ends_with(PLUGINS_STATE_FILE))
            .map(|PluginDiagnostic { path, error }| {
                let name = folder_of(path).file_name().unwrap_or_default();
                let outcome = if self.loaded(path) {
                    ""
                } else {
                    " was not loaded"
                };
                let error = error.replace(&path.display().to_string(), PLUGIN_MANIFEST_FILE);
                format!("Plugin folder {}{outcome}: {error}", name.to_string_lossy())
            })
            .collect()
    }

    fn loaded(&self, problem: &Path) -> bool {
        let folder = folder_of(problem);
        (self.installed.iter()).any(|plugin| plugin.install_dir == folder)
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

    /// Take `id` as switched to `on`, as [`Self::set_enabled`] wrote it.
    pub fn switched(&mut self, id: &str, on: bool) {
        self.switches.insert(id.to_owned(), on);
        let found = self.installed.iter_mut().find(|p| p.manifest.id == id);
        found.into_iter().for_each(|plugin| plugin.enabled = on);
    }

    /// The enabled folders of scripts, in sorted `id` order.
    pub fn script_folders(&self) -> impl Iterator<Item = &InstalledPlugin> {
        let enabled = self.installed.iter().filter(|plugin| plugin.enabled);
        enabled.filter(|plugin| plugin.manifest.is_scripts())
    }

    /// `(manifest, install_dir)` pairs for all enabled plugins that run a
    /// program, in sorted `id` order.
    #[must_use]
    pub fn enabled_manifests(&self) -> Vec<(PluginManifest, PathBuf)> {
        self.enabled_plugins()
            .into_iter()
            .filter(|p| !p.manifest.is_scripts())
            .map(|p| (p.manifest.clone(), p.install_dir.clone()))
            .collect()
    }
}

#[cfg(test)]
#[path = "plugins_shipped_tests.rs"]
mod shipped_tests;

mod programs;
mod swap;
pub use programs::PROGRAMS_BASELINE_FILE;
pub(crate) use programs::take_baseline;

/// The plugin folder a problem at `path` is about.
fn folder_of(path: &Path) -> &Path {
    let manifest = path.ends_with(PLUGIN_MANIFEST_FILE);
    path.parent().filter(|_| manifest).unwrap_or(path)
}

fn load_and_validate_manifest(manifest_path: &Path) -> Result<PluginManifest, StoreError> {
    let raw = fs::read_to_string(manifest_path).map_err(|e| {
        StoreError::io(
            format!("could not read manifest '{}'", manifest_path.display()),
            e,
        )
    })?;
    let manifest: PluginManifest = toml::from_str(&raw).map_err(|e| {
        // One line, for the launch toast. A missing key spans the whole file.
        let before = e.span().and_then(|span| raw.get(..span.start));
        let line = (before.filter(|before| !before.is_empty()))
            .map(|before| format!(" at line {}", before.matches('\n').count() + 1));
        StoreError::Parse(format!(
            "invalid TOML in manifest '{}'{}: {}",
            manifest_path.display(),
            line.unwrap_or_default(),
            e.message().replace('\n', ", ")
        ))
    })?;
    manifest.validate()?;
    Ok(manifest)
}

fn load_state_file(
    plugins_root: &Path,
    diagnostics: &mut Vec<PluginDiagnostic>,
) -> PluginsStateFile {
    let state_path = plugins_root.join(PLUGINS_STATE_FILE);
    let format = Format::only(PLUGINS_STATE_VERSION);
    let opened = versioned_store::open(&state_path, "plugin switches", |text| {
        versioned_store::parse_versioned::<PluginsStateFile>(text, &format)
    });
    opened.loaded().unwrap_or_else(|| {
        if let Some(error) = versioned_store::notice(&state_path) {
            diagnostics.push(PluginDiagnostic {
                path: state_path,
                error,
            });
        }
        PluginsStateFile::default()
    })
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
