//! Theme persistence. A file is validated whole before replacing active state.

use crate::StoreError;
use crate::versioned_store;
use std::io::{Read, Write};
use std::path::Path;

pub use quantick_appearance::Builtin;
use quantick_appearance::{Appearance, ApplyOutcome, ResolvedTheme, ThemeError};

mod legacy;

pub const DEFAULT_SOURCE: &str = quantick_appearance::DARK;

pub const THEME_FILE: &str = "appearance.toml";

#[derive(Debug, thiserror::Error)]
pub enum AppearanceError {
    #[error("{0}")]
    Invalid(ThemeError),
    #[error("theme file: {0}")]
    Io(std::io::Error),
}

fn read_source(path: &Path) -> std::io::Result<String> {
    let mut source = String::new();
    std::fs::File::open(path)?
        .take(MAX_SOURCE_BYTES as u64 + 1)
        .read_to_string(&mut source)?;
    Ok(source)
}

/// Missing files open Dark. Malformed or unreadable files are reported; callers
/// must not silently replace a user's invalid file with a default theme.
pub fn load(path: &Path) -> Result<Appearance, AppearanceError> {
    load_selected(path, false)
}

fn load_selected(path: &Path, builtin_choice: bool) -> Result<Appearance, AppearanceError> {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Appearance::default());
        }
        Err(error) => return Err(AppearanceError::Io(error)),
    };
    check_source(&source)?;
    let source = if builtin_choice {
        legacy::current_source(&source).unwrap_or(&source)
    } else {
        &source
    };
    let mut state = Appearance::default();
    state.apply(source).map_err(AppearanceError::Invalid)?;
    Ok(state)
}

/// The bundle registry uses the same full validation gate as a live change.
pub fn validate(source: &str) -> Result<(), StoreError> {
    ResolvedTheme::parse(source)
        .map(|_| ())
        .map_err(StoreError::parse)
}

/// Persist the validated candidate, then publish it. The host installs renderer
/// resources only after this succeeds. The gateway deduplicates keyed retries.
pub fn apply_and_save(
    state: &mut Appearance,
    path: &Path,
    source: &str,
) -> Result<ApplyOutcome, AppearanceError> {
    check_source(source)?;
    let mut candidate = state.clone();
    let outcome = candidate.apply(source).map_err(AppearanceError::Invalid)?;
    write_candidate(path, source).map_err(AppearanceError::Io)?;
    *state = candidate;
    Ok(outcome)
}

/// Appending keeps staging distinct even when the selected destination ends in .tmp.
/// create_new never truncates a pre-existing staging file owned by another writer.
fn write_candidate(path: &Path, source: &str) -> std::io::Result<()> {
    versioned_store::guard(path)?;
    let mut name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("theme destination has no filename"))?
        .to_os_string();
    name.push(".quantick-appearance.tmp");
    let staging = path.with_file_name(name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&staging)?;
    let written = file
        .write_all(source.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| std::fs::rename(&staging, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    result
}

/// A bounded control document. Checked before parsing, including local callers.
pub const MAX_SOURCE_BYTES: usize = 65_536;

fn check_source(source: &str) -> Result<(), AppearanceError> {
    if source.len() > MAX_SOURCE_BYTES {
        return Err(AppearanceError::Invalid(ThemeError::new(
            "source",
            "theme exceeds 65536 UTF-8 bytes",
        )));
    }
    Ok(())
}

/// The selected destination is host-owned and never accepted from remote input.
pub struct AppearanceStore {
    state: Appearance,
    path: std::path::PathBuf,
    origin: &'static str,
    durable: bool,
    load_failed: bool,
    inspection_revision: u64,
    choice_path: std::path::PathBuf,
}

impl std::ops::Deref for AppearanceStore {
    type Target = Appearance;
    fn deref(&self) -> &Appearance {
        &self.state
    }
}

impl AppearanceStore {
    pub fn open(path: std::path::PathBuf) -> Self {
        let choice_path = path.with_file_name(format!(
            "{}.choice.toml",
            path.file_name().unwrap_or_default().to_string_lossy()
        ));
        let builtin_choice = choice_path.exists();
        let path = if builtin_choice {
            choice_path.clone()
        } else {
            path
        };
        let (state, load_failed) = match load_selected(&path, builtin_choice) {
            Ok(state) => (state, false),
            Err(error) => {
                versioned_store::keep_if_newer(&path, "Theme", quantick_appearance::THEME_VERSION);
                tracing::warn!(%error, "appearance could not be loaded; retaining Dark");
                (Appearance::default(), true)
            }
        };
        let durable = state.source().is_some();
        Self {
            state,
            path,
            origin: if durable {
                "selected_store"
            } else {
                "bundled_dark"
            },
            durable,
            load_failed,
            inspection_revision: 0,
            choice_path,
        }
    }
    /// Source and persistence change independently of paint. Inspection keys must
    /// not clone an entire TOML document merely to compare consecutive captures.
    pub fn inspection_revision(&self) -> u64 {
        self.inspection_revision
    }
    pub fn origin(&self) -> &'static str {
        self.origin
    }
    /// Last successful load/save, not a claim to poll externally edited files.
    pub fn durable(&self) -> bool {
        self.durable
    }
    pub fn load_failed(&self) -> bool {
        self.load_failed
    }
    pub fn writes_enabled(&self) -> bool {
        quantick_workspace::write_refusal::writes_refused().is_none()
            && !versioned_store::refused(&self.path)
    }
    /// A native choice never overwrites an authored input file. Once selected,
    /// the sibling becomes the active store for subsequent explicit saves too.
    /// Refused while a newer build's file is the active one: the sibling would
    /// hide it from that build's next launch.
    pub fn apply_builtin(
        &mut self,
        builtin: quantick_appearance::Builtin,
        persist: bool,
    ) -> Result<ApplyOutcome, AppearanceError> {
        if !persist {
            return self.apply_candidate(builtin.source(), false);
        }
        versioned_store::guard(&self.path).map_err(AppearanceError::Io)?;
        let previous = std::mem::replace(&mut self.path, self.choice_path.clone());
        let result = self.apply_candidate(builtin.source(), true);
        if result.is_err() {
            self.path = previous;
        }
        result
    }
    pub fn apply_candidate(
        &mut self,
        source: &str,
        persist: bool,
    ) -> Result<ApplyOutcome, AppearanceError> {
        check_source(source)?;
        let origin = if persist { "selected_store" } else { "session" };
        let inspection_changed = self.state.source() != Some(source)
            || self.origin != origin
            || self.durable != persist
            || (persist && self.load_failed);
        let outcome = if persist {
            apply_and_save(&mut self.state, &self.path, source)?
        } else {
            self.state.apply(source).map_err(AppearanceError::Invalid)?
        };
        if inspection_changed {
            self.inspection_revision = self.inspection_revision.wrapping_add(1);
        }
        self.origin = origin;
        self.durable = persist;
        if persist {
            self.load_failed = false;
        }
        Ok(outcome)
    }
}

#[cfg(test)]
#[path = "appearance_tests.rs"]
mod appearance_tests;
