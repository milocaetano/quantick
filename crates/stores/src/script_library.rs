//! The script library: where `.js` sources come from.
//!
//! Embedded starter scripts, the `.js` files in the indicators directory
//! (created on first scan) and those of each plugin folder of scripts, named
//! `<plugin id>/<file>` and never written. The window hands the directory in;
//! nothing here reads the environment. The window reloads a loaded
//! file-backed script when its mtime changes.

use crate::StoreError;
use quantick_indicators::script_runtime::{NOT_JAVASCRIPT, is_javascript, not_javascript};
use std::path::{Path, PathBuf};

mod catalog;
mod create_source;
mod last_good;
mod persistence;
pub use catalog::{
    EMBEDDED_SCRIPTS, POPULAR_INDICATORS, RETIRED_BUILTINS, ScriptMetadata, script_title,
};
pub const MAX_SOURCE_BYTES: usize = 256 * 1024;
/// An id that opens with this names a script of the strategy library, where the locks are.
pub const STRATEGY: &str = "strategy:";

/// Default scripts folder, relative to the working directory.
pub const DEFAULT_DIR: &str = "indicators";

/// The scripts folder for this launch: the operator's explicit folder
/// (`QUANTICK_INDICATORS_DIR`, read by the window), else [`DEFAULT_DIR`].
#[must_use]
pub fn operator_dir(explicit: Option<&str>) -> PathBuf {
    explicit.map_or_else(|| PathBuf::from(DEFAULT_DIR), PathBuf::from)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptEntry {
    /// Menu label (the file name).
    pub name: String,
    pub origin: ScriptOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptOrigin {
    Embedded(&'static str),
    File(PathBuf),
    /// A file of a plugin folder, read-only here.
    Plugin(PathBuf),
}

/// A script source owned by the store. The file name is its stable identity.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScriptDocument {
    pub id: String,
    pub title: String,
    pub source: String,
    /// Embedded originals are read-only; editing starts from a named copy.
    pub read_only: bool,
}

/// Library operations shared by the editor and its control adapter.
/// Calls may perform file I/O and belong to explicit library actions, never paint.
pub trait ScriptLibraryPort {
    fn list(&self) -> &[ScriptEntry];
    fn read(&self, id: &str) -> Result<ScriptDocument, StoreError>;
    fn copy(&mut self, id: &str, new_id: &str) -> Result<ScriptDocument, StoreError>;
    fn save(&mut self, document: &ScriptDocument) -> Result<(), StoreError>;
    /// When the file behind `id` last changed; `None` for a script with none.
    fn modified(&self, _id: &str) -> Option<std::time::SystemTime> {
        None
    }
}

/// Value requests from either the editor surface or an admitted control call.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ScriptEditorAction {
    Inspect,
    Open {
        id: String,
    },
    Copy {
        id: String,
        new_id: String,
    },
    /// A whole new source from a call: saved once it has been idle.
    ReplaceSource {
        source: String,
    },
    /// The draft as typed in the panel, its lines ended by `\n`. Never saved
    /// by itself.
    Type {
        source: String,
    },
    Save,
    /// Back to the source on file.
    Discard,
    Close,
}

#[derive(Debug, Default)]
pub struct ScriptLibrary {
    entries: Vec<ScriptEntry>,
    directory: PathBuf,
    /// The strategy library's folder, for ids that open with [`STRATEGY`].
    strategies: PathBuf,
}

impl ScriptLibrary {
    /// Embedded scripts plus a scan of `dir` (created on first run). File
    /// system problems degrade to embedded-only.
    pub fn open(dir: &Path) -> Self {
        if let Err(error) = std::fs::create_dir_all(dir) {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "INDICATOR_DIR_UNAVAILABLE",
                dir = %dir.display(),
                error = %error,
                action = "embedded_scripts_only",
                "cannot create the indicators directory; using embedded scripts only"
            );
            return Self::bundled(dir);
        }
        Self::scan_dir(dir)
    }

    /// List the plugin folders' scripts not listed yet. An entry already
    /// listed keeps its place, which open charts are keyed by.
    pub fn refresh_plugins(&mut self) {
        if let Some(root) = crate::plugins::root() {
            self.add_plugins(root);
        }
    }

    /// [`Self::refresh_plugins`] over the plugins root `root`.
    pub fn add_plugins(&mut self, root: &Path) {
        let registry = crate::plugins::PluginRegistry::discover(root);
        for plugin in registry.script_folders() {
            let screen = &plugin.manifest.screen;
            let templates = script_files(&plugin.install_dir).into_iter();
            for (file, path) in templates.filter(|(file, _)| !screen.contains(file)) {
                let name = format!("{}/{file}", plugin.manifest.id);
                if self.entries.iter().all(|entry| entry.name != name) {
                    let origin = ScriptOrigin::Plugin(path);
                    self.entries.push(ScriptEntry { name, origin });
                }
            }
        }
    }

    /// The embedded scripts alone, over `dir`.
    fn bundled(dir: &Path) -> Self {
        Self {
            entries: Self::embedded(),
            directory: dir.to_owned(),
            strategies: PathBuf::new(),
        }
    }

    /// Reach the strategy library in `folder` too, by ids that open with [`STRATEGY`].
    #[must_use]
    pub fn beside(mut self, folder: &str) -> Self {
        self.strategies = PathBuf::from(folder);
        self
    }

    /// For an id of the strategy library: that library, read afresh, and the name there.
    pub(crate) fn strategy<'a>(&self, id: &'a str) -> Option<(Self, &'a str)> {
        let name = id.strip_prefix(STRATEGY)?;
        Some((Self::scan_reporting(&self.strategies, true).0, name))
    }

    fn embedded() -> Vec<ScriptEntry> {
        EMBEDDED_SCRIPTS
            .iter()
            .map(|(name, source)| ScriptEntry {
                name: (*name).to_owned(),
                origin: ScriptOrigin::Embedded(source),
            })
            .collect()
    }

    /// Embedded scripts plus the `.js` files in `dir`, without creating it.
    pub fn scan_dir(dir: &Path) -> Self {
        let mut library = match std::fs::read_dir(dir) {
            Ok(read) => Self::listed(dir, read),
            Err(error) => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_DIR_UNREADABLE",
                    dir = %dir.display(),
                    error = %error,
                    action = "embedded_scripts_only",
                    "cannot read the indicators directory; using embedded scripts only"
                );
                Self::bundled(dir)
            }
        };
        library.refresh_plugins();
        library
    }

    /// The strategy library: the embedded scripts plus the `.js` files of
    /// `dir`, from one read, for a caller that reports how the folder read
    /// itself: `Ok(true)` found and listed, `Ok(false)` for the default folder (`is_default`) that does not exist — no folder,
    /// not a fault. The embedded scripts stand in for both misses.
    ///
    /// # Errors
    ///
    /// Any other failure to read the folder, the embedded scripts listed.
    pub fn scan_reporting(dir: &Path, is_default: bool) -> (Self, std::io::Result<bool>) {
        let (mut library, read) = match std::fs::read_dir(dir) {
            Ok(read) => (Self::listed(dir, read), Ok(true)),
            Err(error) if is_default && error.kind() == std::io::ErrorKind::NotFound => {
                (Self::bundled(dir), Ok(false))
            }
            Err(error) => (Self::bundled(dir), Err(error)),
        };
        library.refresh_plugins();
        (library, read)
    }

    /// Embedded scripts plus the `.js` files `read` lists from `dir`, any
    /// case: on Windows `EMA.JS` is a `.js` file.
    fn listed(dir: &Path, read: std::fs::ReadDir) -> Self {
        let mut entries = Self::embedded();
        for (name, path) in javascript_files(read) {
            // A same-named file never shadows a bundled script.
            if entries
                .iter()
                .any(|entry| entry.name.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            entries.push(ScriptEntry {
                name,
                origin: ScriptOrigin::File(path),
            });
        }
        Self {
            entries,
            directory: dir.to_owned(),
            strategies: PathBuf::new(),
        }
    }

    /// Every loadable script, embedded first, then files (sorted).
    pub fn entries(&self) -> &[ScriptEntry] {
        &self.entries
    }

    /// The file behind an entry and its mtime, for the hot-reload poll.
    pub fn file_info(&self, index: usize) -> Option<(std::path::PathBuf, std::time::SystemTime)> {
        match &self.entries.get(index)?.origin {
            ScriptOrigin::Embedded(_) => None,
            ScriptOrigin::File(path) | ScriptOrigin::Plugin(path) => {
                let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
                Some((path.clone(), mtime))
            }
        }
    }

    /// A script's text; a failed file read is the slot's error.
    pub fn read(&self, index: usize) -> Option<Result<String, StoreError>> {
        let entry = self.entries.get(index)?;
        Some(match &entry.origin {
            ScriptOrigin::Embedded(source) => Ok((*source).to_owned()),
            ScriptOrigin::File(path) | ScriptOrigin::Plugin(path) => persistence::read_source(path),
        })
    }

    /// The entry named `name`; a retired built-in's name finds its
    /// JavaScript twin.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.name == twin_name(name))
    }

    /// Keep `source` as the new library file `name` (the desk's "save as").
    ///
    /// # Errors
    ///
    /// A name that is not `letters-digits_.js`, one already taken, or a
    /// write that failed.
    pub fn save_as(&mut self, name: &str, source: &str) -> Result<ScriptDocument, StoreError> {
        self.create_document(name, source)
    }

    /// What a saved entry naming `name` loads.
    pub fn load(&self, name: &str) -> LoadedScript {
        let loaded = self.index_of(name).and_then(|index| self.load_at(index));
        loaded.unwrap_or_else(|| LoadedScript::Missing {
            message: if retired(name) == Some(None) {
                format!("{name} was a built-in indicator and has been removed from the library")
            } else if is_pine(name) {
                format!("{name}: {NOT_JAVASCRIPT}")
            } else if !is_javascript(name) {
                not_javascript(name)
            } else {
                format!("{name} is not in the script library")
            },
        })
    }

    /// What the entry at `index` loads; `None` when there is none.
    pub fn load_at(&self, index: usize) -> Option<LoadedScript> {
        Some(match self.read(index)? {
            Ok(text) => LoadedScript::Read { index, text },
            Err(message) => LoadedScript::Unreadable {
                index,
                message: message.to_string(),
            },
        })
    }
}

/// The `.js` files `read` lists, any case (on Windows `EMA.JS` is one), by
/// name and path, sorted whatever order the OS returns.
fn javascript_files(read: std::fs::ReadDir) -> Vec<(String, PathBuf)> {
    let mut files: Vec<PathBuf> = read
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| entry.path())
        .filter(|path| is_javascript(&path.to_string_lossy()))
        .collect();
    files.sort();
    let name = |path: &PathBuf| {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string())
    };
    files.into_iter().map(|path| (name(&path), path)).collect()
}

/// The scripts of one plugin folder; a folder that cannot be read has none.
fn script_files(folder: &Path) -> Vec<(String, PathBuf)> {
    std::fs::read_dir(folder)
        .map(javascript_files)
        .unwrap_or_default()
}

/// Whether `name` is a `.pine` file, any case.
fn is_pine(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("pine"))
}

/// The name a saved `name` goes by now: a retired built-in's JavaScript twin,
/// else `name` itself.
#[must_use]
pub fn twin_name(name: &str) -> &str {
    retired(name).flatten().unwrap_or(name)
}

/// `Some(twin)` for a name the library once bundled: `Some(new name)` when a
/// JavaScript twin replaced it, `None` when it was removed.
fn retired(name: &str) -> Option<Option<&'static str>> {
    RETIRED_BUILTINS
        .iter()
        .find(|(old, _)| old.eq_ignore_ascii_case(name))
        .map(|(_, twin)| *twin)
}

/// [`ScriptLibrary::load`]: each case carries the message its error slot
/// shows, and the library index the hot-reload watch keys on when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadedScript {
    Read {
        index: usize,
        text: String,
    },
    /// Listed, but its file could not be read.
    Unreadable {
        index: usize,
        message: String,
    },
    /// The library no longer has it.
    Missing {
        message: String,
    },
}

impl LoadedScript {
    pub fn index(&self) -> Option<usize> {
        match self {
            Self::Read { index, .. } | Self::Unreadable { index, .. } => Some(*index),
            Self::Missing { .. } => None,
        }
    }
}

impl ScriptLibraryPort for ScriptLibrary {
    fn list(&self) -> &[ScriptEntry] {
        self.entries()
    }

    fn read(&self, id: &str) -> Result<ScriptDocument, StoreError> {
        if let Some((strategies, name)) = self.strategy(id) {
            let mut file = ScriptLibraryPort::read(&strategies, name)?;
            file.id = id.to_owned();
            return Ok(file);
        }
        let index = self.index_of(id).ok_or_else(|| {
            if is_pine(id) {
                StoreError::invalid(NOT_JAVASCRIPT)
            } else {
                StoreError::not_found(format!("unknown script: {id}"))
            }
        })?;
        let entry = &self.entries[index];
        Ok(ScriptDocument {
            id: entry.name.clone(),
            title: script_title(&entry.name).to_owned(),
            source: self
                .read(index)
                .ok_or_else(|| StoreError::not_found(format!("unknown script: {id}")))??,
            read_only: !matches!(entry.origin, ScriptOrigin::File(_)),
        })
    }

    fn copy(&mut self, id: &str, new_id: &str) -> Result<ScriptDocument, StoreError> {
        if let Some((mut strategies, name)) = self.strategy(id) {
            let mut file = strategies.copy_document(name, new_id)?;
            file.id = format!("{STRATEGY}{new_id}");
            return Ok(file);
        }
        self.copy_document(id, new_id)
    }

    fn save(&mut self, document: &ScriptDocument) -> Result<(), StoreError> {
        if let Some((mut strategies, name)) = self.strategy(&document.id) {
            let mut file = document.clone();
            file.id = name.to_owned();
            return strategies.save_document(&file);
        }
        self.save_document(document)
    }

    fn modified(&self, id: &str) -> Option<std::time::SystemTime> {
        if let Some(name) = id.strip_prefix(STRATEGY) {
            let file = std::fs::metadata(self.strategies.join(name));
            return file.and_then(|file| file.modified()).ok();
        }
        Some(self.file_info(self.index_of(id)?)?.1)
    }
}

#[cfg(test)]
#[path = "script_library_tests.rs"]
mod tests;
