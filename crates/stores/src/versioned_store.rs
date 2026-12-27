//! One load for every versioned store file: the migration that lifts an
//! older file to this build's version, and the set-aside that keeps a file
//! this build cannot use.
//!
//! A store declares its [`Format`]: the version it writes and one step per
//! older version it still reads, each taking the raw document from `N` to
//! `N + 1`; [`parse_versioned`] chains them, so an older file is migrated,
//! never discarded.
//!
//! A store opens on defaults when its file is unreadable or from an unknown
//! version, and its next save would then write over the trader's original.
//! So [`open`] first renames the original to the first free
//! `<file>.unreadable-N` (a counter, not a timestamp: this crate reads no
//! clock), and an earlier `-N` is never reused. When even that fails, the path
//! is refused for the rest of the session: [`guard`], which every store write
//! passes, stops each write to it, so nothing replaces a file that could not
//! be kept. A file a newer quantick wrote is neither migrated nor moved: the
//! store opens on defaults and its path is refused the same way, so this build
//! never writes over a file it only failed to understand. Each outcome leaves
//! one notice naming the store, read by [`notice`]. Owner: this crate; each
//! store module calls [`open`] and decides what its defaults are.

use crate::StoreError;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The highest `N` tried for `<file>.unreadable-N`. With every slot taken the
/// file is not moved and its path is refused, as for a failed rename.
const QUARANTINE_SLOTS: u32 = 999;

/// Why a file that exists cannot be used.
#[derive(Debug, PartialEq, Eq)]
pub enum Unusable {
    /// Not readable, not UTF-8 or not the store's document; the detail is logged.
    Unreadable(String),
    /// A well-formed file from an older format version no step migrates.
    Version(u32),
    /// A well-formed file from a format version newer than this build's.
    Newer(u32),
}

impl Unusable {
    /// The cause as the trader's notice states it.
    fn why(&self) -> String {
        match self {
            Self::Unreadable(_) => "the file is unreadable".to_owned(),
            Self::Version(version) => format!("the file is from format version {version}"),
            Self::Newer(version) => {
                format!("a newer quantick wrote it (format version {version})")
            }
        }
    }

    /// A refused `found` version, against the `current` one this build writes.
    #[must_use]
    pub const fn of_version(found: u32, current: u32) -> Self {
        if found > current {
            Self::Newer(found)
        } else {
            Self::Version(found)
        }
    }
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(detail) => f.write_str(detail),
            Self::Version(_) | Self::Newer(_) => f.write_str(&self.why()),
        }
    }
}

/// One step: lift the raw document from format version `from` to `from + 1`.
/// `Err` names what the older document held that the step cannot carry.
pub type Migrate = fn(from: u32, raw: &mut toml::Table) -> Result<(), StoreError>;

/// A store's format: the version it writes and how an older file reaches it.
#[derive(Clone, Copy)]
pub struct Format {
    /// The version this build writes.
    pub current: u32,
    /// The oldest version [`Format::migrate`] lifts; `current` when none.
    pub oldest: u32,
    /// Called once for each `from` in `oldest..current`, in order.
    pub migrate: Migrate,
}

impl Format {
    /// A format with no older version this build reads.
    #[must_use]
    pub const fn only(current: u32) -> Self {
        Self {
            current,
            oldest: current,
            migrate: no_step,
        }
    }
}

/// The refusal for a `from` no step of a store's [`Format::migrate`] covers.
///
/// # Errors
/// Always.
pub(crate) fn no_step(from: u32, _: &mut toml::Table) -> Result<(), StoreError> {
    Err(StoreError::Migration(format!(
        "no step migrates format version {from}"
    )))
}

/// The bundle section gate: why `text` is not a `store` file this build
/// opens, an older version migrated as [`open`] would.
///
/// # Errors
/// The parser's reason, or `<store> format version N (this build reads M)`.
pub fn validate<F: serde::de::DeserializeOwned>(
    text: &str,
    format: &Format,
    store: &str,
) -> Result<(), StoreError> {
    parse_versioned::<F>(text, format)
        .map(|_| ())
        .map_err(|unusable| match unusable {
            Unusable::Unreadable(detail) => StoreError::Parse(detail),
            Unusable::Version(found) | Unusable::Newer(found) => StoreError::Invalid(format!(
                "{store} format version {found} (this build reads {})",
                format.current
            )),
        })
}

/// What [`open`] found at a path.
#[derive(Debug, PartialEq)]
pub enum Opened<T> {
    /// This build's document.
    Loaded(T),
    /// No file: nothing to keep.
    Missing,
    /// The unusable file now lives at this path; the store's path is free.
    SetAside(PathBuf),
    /// The file stays where it is, so no write may reach its path: it could
    /// not be moved aside, or a newer quantick wrote it.
    Refused,
}

impl<T> Opened<T> {
    /// The document, or `None` for every outcome that opens on defaults.
    pub fn loaded(self) -> Option<T> {
        match self {
            Self::Loaded(document) => Some(document),
            Self::Missing | Self::SetAside(_) | Self::Refused => None,
        }
    }
}

/// Parse `text` as the TOML document `F` of `format`, migrating an older
/// version step by step. The top-level `version` key names the version; a
/// file without one is read as the current version, so `F` decides whether
/// the key is required.
///
/// # Errors
/// [`Unusable::Unreadable`] when it does not parse or a step fails,
/// [`Unusable::Version`] when it is older than every step,
/// [`Unusable::Newer`] when it is newer than this build.
pub fn parse_versioned<F: serde::de::DeserializeOwned>(
    text: &str,
    format: &Format,
) -> Result<F, Unusable> {
    let unreadable = |error: &dyn std::fmt::Display| Unusable::Unreadable(error.to_string());
    let mut raw: toml::Table = toml::from_str(text).map_err(|error| unreadable(&error))?;
    let found = match raw.get("version") {
        None => format.current,
        Some(toml::Value::Integer(found)) => u32::try_from(*found)
            .map_err(|_| Unusable::Unreadable(format!("format version {found} is out of range")))?,
        Some(other) => {
            return Err(Unusable::Unreadable(format!(
                "the format version is a {}, not a number",
                other.type_str()
            )));
        }
    };
    if found == format.current {
        return toml::from_str(text).map_err(|error| unreadable(&error));
    }
    if found > format.current || found < format.oldest {
        return Err(Unusable::of_version(found, format.current));
    }
    for from in found..format.current {
        (format.migrate)(from, &mut raw).map_err(|error| {
            Unusable::Unreadable(format!("migrating format version {from}: {error}"))
        })?;
    }
    raw.insert("version".to_owned(), i64::from(format.current).into());
    let file = toml::Value::Table(raw)
        .try_into()
        .map_err(|error| unreadable(&error))?;
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "STORE_FILE_MIGRATED",
        from = found,
        to = format.current,
        action = "opening_migrated",
        "an older store file was migrated to this build's format; the next save writes it"
    );
    Ok(file)
}

/// Read and parse `path` without touching it; `Ok(None)` when it is missing.
///
/// # Errors
/// Why the file there is unusable.
pub fn read<T>(
    path: &Path,
    parse: impl FnOnce(&str) -> Result<T, Unusable>,
) -> Result<Option<T>, Unusable> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Unusable::Unreadable(error.to_string())),
    }
}

/// Read and parse `path`; an unusable file is set aside first, so the store
/// may open on defaults, and a newer one is left in place with its path
/// refused. `store` names the file in the notice and the log.
#[must_use]
pub fn open<T>(
    path: &Path,
    store: &str,
    parse: impl FnOnce(&str) -> Result<T, Unusable>,
) -> Opened<T> {
    open_with(path, store, parse, |from, to| std::fs::rename(from, to))
}

/// [`open`] with the rename that sets an unusable file aside handed in.
pub(crate) fn open_with<T>(
    path: &Path,
    store: &str,
    parse: impl FnOnce(&str) -> Result<T, Unusable>,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Opened<T> {
    match read(path, parse) {
        Ok(Some(document)) => Opened::Loaded(document),
        Ok(None) => Opened::Missing,
        Err(Unusable::Newer(version)) => keep_newer(path, store, version),
        Err(unusable) => set_aside(path, store, &unusable, rename),
    }
}

/// Deal with `path` only when its file names a version newer than `current`:
/// it stays in place, its path is refused and the trader is told. For a store
/// whose own loader decides what every other unusable file means.
pub fn keep_if_newer(path: &Path, store: &str, current: u32) {
    let parse = |text: &str| parse_versioned::<toml::Table>(text, &Format::only(current));
    if let Err(Unusable::Newer(version)) = read(path, parse) {
        let _: Opened<()> = keep_newer(path, store, version);
    }
}

/// Leave a file a newer quantick wrote exactly where it is and refuse every
/// write to its path: moving it aside would break that build's next launch.
fn keep_newer<T>(path: &Path, store: &str, version: u32) -> Opened<T> {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "STORE_FILE_NEWER_KEPT",
        store,
        path = %path.display(),
        version,
        action = "store_writes_refused",
        "a newer quantick wrote this store file; it is left in place and never written this session"
    );
    record(
        path,
        SetAsideKind::NewerKept { version },
        format!(
            "{store} not restored: {}; {} was kept as it is, not deleted, \
             and is not saved this session",
            Unusable::Newer(version).why(),
            name_of(path)
        ),
    );
    Opened::Refused
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// What became of one store file this session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SetAsideKind {
    /// Unusable, renamed to this `.unreadable-N` path; the store opened on defaults.
    SetAside { renamed_to: PathBuf },
    /// A newer quantick wrote it (this `version`); kept in place, writes refused.
    NewerKept { version: u32 },
    /// Unusable and could not be renamed; kept in place, writes refused.
    NotMoved,
}

/// One store file this session set aside or refused, with the one-line
/// `notice` the trader's toast shows for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SetAside {
    pub path: PathBuf,
    pub kind: SetAsideKind,
    pub notice: String,
}

/// Every store path this session set aside or failed to, by path.
static SET_ASIDE: Mutex<BTreeMap<PathBuf, SetAside>> = Mutex::new(BTreeMap::new());

fn record(path: &Path, kind: SetAsideKind, notice: String) {
    let path = path.to_path_buf();
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.clone(), SetAside { path, kind, notice });
}

/// Every store file this session set aside or refused, ordered by path: the
/// one source of the notices and of the control-plane read.
#[must_use]
pub fn records() -> Vec<SetAside> {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .values()
        .cloned()
        .collect()
}

/// The one-line notice for the trader when `path`'s file was set aside (or
/// could not be) this session; `None` when its load was ordinary.
#[must_use]
pub fn notice(path: &Path) -> Option<String> {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .map(|kept| kept.notice.clone())
}

/// Every notice this session recorded, ordered by store path.
#[must_use]
pub fn notices() -> Vec<(PathBuf, String)> {
    records().into_iter().map(|r| (r.path, r.notice)).collect()
}

/// Every notice this session recorded as one line, in path order, for the one
/// toast slot: separate toasts would overwrite each other. `None` when no
/// store file was set aside.
#[must_use]
pub fn notices_line() -> Option<String> {
    let all: Vec<String> = records().into_iter().map(|r| r.notice).collect();
    (!all.is_empty()).then(|| all.join(" \u{b7} "))
}

/// Whether writes to `path` are refused: its file stays in place (it could
/// not be moved aside, or a newer quantick wrote it), so a write would destroy it.
pub(crate) fn refused(path: &Path) -> bool {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .is_some_and(|kept| !matches!(kept.kind, SetAsideKind::SetAside { .. }))
}

/// The gate before any write to a store path, a delete included: the
/// session's write refusal, then this path's own.
///
/// # Errors
/// The session writes no store, or `path` holds a file that stays in place.
pub(crate) fn guard(path: &Path) -> std::io::Result<()> {
    quantick_workspace::write_refusal::guard_write(path).map_err(std::io::Error::other)?;
    if refused(path) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "STORE_FILE_WRITE_REFUSED",
            path = %path.display(),
            action = "nothing_written",
            "the file here stays in place, so it is not overwritten"
        );
        return Err(std::io::Error::other(
            "the file here stays in place, so it is not overwritten",
        ));
    }
    Ok(())
}

/// The first `<file>.unreadable-N` that does not exist yet.
fn free_slot(path: &Path) -> Option<PathBuf> {
    let mut name = path.file_name()?.to_os_string();
    name.push(".unreadable-");
    (1..=QUARANTINE_SLOTS)
        .map(|slot| {
            let mut slot_name = name.clone();
            slot_name.push(slot.to_string());
            path.with_file_name(slot_name)
        })
        .find(|candidate| candidate.symlink_metadata().is_err())
}

/// Move `path`'s file to a free quarantine name with `rename`, logging and
/// recording the outcome. A session that writes no store moves no file either.
fn set_aside<T>(
    path: &Path,
    store: &str,
    unusable: &Unusable,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Opened<T> {
    let why = unusable.why();
    let detail = match unusable {
        Unusable::Unreadable(detail) => detail.as_str(),
        Unusable::Version(_) | Unusable::Newer(_) => "",
    };
    let moved = quantick_workspace::write_refusal::guard_write(path)
        .map_err(std::io::Error::other)
        .and_then(|()| {
            free_slot(path).ok_or_else(|| {
                std::io::Error::other(format!("all {QUARANTINE_SLOTS} quarantine names are taken"))
            })
        })
        .and_then(|kept| rename(path, &kept).map(|()| kept));
    match moved {
        Ok(kept) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "STORE_FILE_SET_ASIDE",
                store,
                path = %path.display(),
                kept = %kept.display(),
                why,
                detail,
                action = "opening_on_defaults",
                "a store file this build cannot use was set aside before opening on defaults"
            );
            record(
                path,
                SetAsideKind::SetAside {
                    renamed_to: kept.clone(),
                },
                // File names, not paths: a toast is one line, and the `-N`
                // suffix is what the trader needs; the log names the path.
                format!(
                    "{store} not restored: {why}; {} was renamed to {}, not deleted",
                    name_of(path),
                    name_of(&kept)
                ),
            );
            Opened::SetAside(kept)
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "STORE_FILE_SET_ASIDE_FAILED",
                store,
                path = %path.display(),
                %error,
                why,
                detail,
                action = "store_writes_refused",
                "a store file this build cannot use could not be set aside, so it is never written this session"
            );
            record(
                path,
                SetAsideKind::NotMoved,
                format!(
                    "{store} not restored: {why}; {} was kept where it is, not deleted, \
                     and saving it is off this session",
                    name_of(path)
                ),
            );
            Opened::Refused
        }
    }
}

/// Fixtures for the stores' wiring tests.
#[cfg(test)]
#[path = "fixture_tests.rs"]
pub(crate) mod fixture;

#[cfg(test)]
#[path = "versioned_store_inline_tests.rs"]
mod versioned_store_inline_tests;
