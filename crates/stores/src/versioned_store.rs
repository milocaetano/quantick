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
        Kept {
            notice: format!(
                "{store} not restored: {}; left as it is and not saved this session",
                Unusable::Newer(version).why()
            ),
            refused: true,
        },
    );
    Opened::Refused
}

/// What happened to one path this session: the trader's notice, and whether
/// writes to the path are refused because its file is still in place.
struct Kept {
    notice: String,
    refused: bool,
}

/// Every store path this session set aside or failed to, by path.
static SET_ASIDE: Mutex<BTreeMap<PathBuf, Kept>> = Mutex::new(BTreeMap::new());

fn record(path: &Path, kept: Kept) {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf(), kept);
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

/// Whether writes to `path` are refused: its file stays in place (it could
/// not be moved aside, or a newer quantick wrote it), so a write would destroy it.
fn refused(path: &Path) -> bool {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .is_some_and(|kept| kept.refused)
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
                Kept {
                    // The file name, not the path: a toast is one line, and the
                    // `-N` suffix is what the trader needs; the log names the path.
                    notice: format!(
                        "{store} not restored: {why}; kept beside it as {}",
                        kept.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    refused: false,
                },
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
                Kept {
                    notice: format!(
                        "{store} not restored: {why}; it could not be set aside, \
                         so saving it is off this session"
                    ),
                    refused: true,
                },
            );
            Opened::Refused
        }
    }
}

/// Fixtures for the stores' wiring tests.
#[cfg(test)]
pub(crate) mod fixture {
    use std::path::{Path, PathBuf};

    /// Bytes no store parses.
    pub(crate) const CORRUPT: &[u8] = b"this is not toml {{{";

    /// `<file>.unreadable-<slot>` beside `path`.
    pub(crate) fn kept_as(path: &Path, slot: u32) -> PathBuf {
        let mut name = path.file_name().unwrap().to_os_string();
        name.push(format!(".unreadable-{slot}"));
        path.with_file_name(name)
    }

    /// Write [`CORRUPT`] at `path`, run the store's `load`, then its `save`:
    /// the bytes are kept at slot 1 and the save writes a fresh file.
    pub(crate) fn assert_kept_through_a_save(
        path: &Path,
        load: impl FnOnce(&Path),
        save: impl FnOnce(&Path),
    ) {
        std::fs::write(path, CORRUPT).unwrap();
        load(path);
        assert!(!path.exists(), "the unusable file left its path");
        save(path);
        assert_eq!(
            std::fs::read(kept_as(path, 1)).unwrap(),
            CORRUPT,
            "kept byte for byte"
        );
        assert_ne!(
            std::fs::read(path).unwrap(),
            CORRUPT,
            "the save wrote a fresh file beside it"
        );
        assert!(super::notice(path).is_some(), "the trader is told");
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{CORRUPT, kept_as};
    use super::*;

    const VERSION: u32 = 3;

    /// Version 3 reads versions 1 and 2; each step appends its `from` to
    /// `steps`, and a document holding `refuse` fails its step.
    const FORMAT: Format = Format {
        current: VERSION,
        oldest: 1,
        migrate: |from, raw| {
            if raw.contains_key("refuse") {
                return Err(StoreError::Migration(
                    "a key the step cannot carry".to_owned(),
                ));
            }
            let mut steps = raw
                .remove("steps")
                .and_then(|steps| steps.as_array().cloned())
                .unwrap_or_default();
            steps.push(i64::from(from).into());
            raw.insert("steps".to_owned(), steps.into());
            Ok(())
        },
    };

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Document {
        version: u32,
        #[serde(default)]
        steps: Vec<u32>,
    }

    fn parse(text: &str) -> Result<Document, Unusable> {
        parse_versioned(text, &FORMAT)
    }

    fn temp_path(name: &str) -> PathBuf {
        crate::scratch::thread_dir("versioned-store").join(format!("{name}.toml"))
    }

    fn files_beside(path: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(path.file_stem().unwrap().to_str().unwrap()))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn an_unusable_file_is_kept_byte_for_byte_in_the_first_free_slot() {
        // (row, original bytes, quarantine slots already taken, expected slot, notice cause)
        let rows: [(&str, &[u8], u32, u32, &str); 5] = [
            ("corrupt", CORRUPT, 0, 1, "the file is unreadable"),
            (
                "not-utf8",
                &[0xff, 0xfe, 0x00, 0x41],
                0,
                1,
                "the file is unreadable",
            ),
            ("too-old", b"version = 0\n", 0, 1, "format version 0"),
            (
                "step-fails",
                b"version = 2\nrefuse = true\n",
                0,
                1,
                "the file is unreadable",
            ),
            ("second-bad-file", CORRUPT, 1, 2, "the file is unreadable"),
        ];
        for (row, original, taken, slot, cause) in rows {
            let path = temp_path(row);
            std::fs::write(&path, original).unwrap();
            for earlier in 1..=taken {
                std::fs::write(kept_as(&path, earlier), b"an earlier one").unwrap();
            }

            let kept = kept_as(&path, slot);
            assert_eq!(
                open(&path, "Test store", parse),
                Opened::SetAside(kept.clone()),
                "{row}"
            );
            assert!(!path.exists(), "{row}: the original left its path");
            assert_eq!(
                std::fs::read(&kept).unwrap(),
                original,
                "{row}: kept byte for byte"
            );
            for earlier in 1..=taken {
                assert_eq!(
                    std::fs::read(kept_as(&path, earlier)).unwrap(),
                    b"an earlier one",
                    "{row}: an earlier quarantine is never overwritten"
                );
            }
            let notice = notice(&path).unwrap_or_else(|| panic!("{row}: a notice"));
            assert!(
                notice.starts_with("Test store not restored:"),
                "{row}: {notice}"
            );
            assert!(notice.contains(cause), "{row}: {notice}");
            assert!(
                notice.contains(&*kept.file_name().unwrap().to_string_lossy()),
                "{row}: {notice}"
            );
            assert!(!notice.contains('\n'), "{row}: one line");
            assert!(guard(&path).is_ok(), "{row}: the next save may write");
        }
    }

    #[test]
    fn a_file_that_cannot_be_moved_aside_refuses_every_write_to_its_path() {
        use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
        // (row, the session writes no store, the rename fails)
        for (row, saves_off, rename_fails) in
            [("rename-denied", false, true), ("saves-off", true, false)]
        {
            let path = temp_path(row);
            std::fs::write(&path, CORRUPT).unwrap();
            if saves_off {
                refuse_writes_on_this_thread(Some(WritesRefused {
                    hooks: vec!["QUANTICK_UI_STATE".to_owned()],
                }));
            }

            let opened = open_with(&path, "Test store", parse, |from, to| {
                if rename_fails {
                    Err(std::io::Error::other("denied"))
                } else {
                    std::fs::rename(from, to)
                }
            });
            refuse_writes_on_this_thread(None);

            assert_eq!(opened, Opened::Refused, "{row}");
            assert!(guard(&path).is_err(), "{row}: the write gate refuses");
            assert!(
                crate::atomic_write::atomic_write(&path, "version = 3\n").is_err(),
                "{row}: a store write is refused"
            );
            assert_eq!(std::fs::read(&path).unwrap(), CORRUPT, "{row}: untouched");
            assert_eq!(
                files_beside(&path),
                [format!("{row}.toml")],
                "{row}: nothing written beside it"
            );
            let notice = notice(&path).expect("a notice");
            assert!(notice.contains("saving it is off"), "{row}: {notice}");
        }
    }

    #[test]
    fn a_missing_file_is_missing_and_nothing_is_set_aside() {
        let path = temp_path("never-written");
        assert_eq!(open(&path, "Test store", parse), Opened::Missing);
        assert_eq!(notice(&path), None);
        assert!(files_beside(&path).is_empty(), "nothing renamed or written");
        assert!(guard(&path).is_ok(), "saving is not refused");
    }

    #[test]
    fn a_current_file_loads_and_stays_in_place() {
        let path = temp_path("current");
        std::fs::write(&path, "version = 3\n").unwrap();
        assert_eq!(
            open(&path, "Test store", parse),
            Opened::Loaded(Document {
                version: VERSION,
                steps: Vec::new()
            })
        );
        assert_eq!(files_beside(&path), ["current.toml"]);
        assert_eq!(notice(&path), None);
    }

    #[test]
    fn an_older_file_is_migrated_one_step_per_version_in_order() {
        // (row, file, the steps it takes)
        for (row, text, steps) in [
            ("v1", "version = 1\n", vec![1, 2]),
            ("v2", "version = 2\n", vec![2]),
            ("v3", "version = 3\n", vec![]),
        ] {
            assert_eq!(
                parse(text),
                Ok(Document {
                    version: VERSION,
                    steps
                }),
                "{row}"
            );
        }
        assert_eq!(
            parse_versioned::<Document>("version = 1\n", &Format::only(VERSION)),
            Err(Unusable::Version(1)),
            "a store that declares no step reads no older version"
        );
        // (row, file): not a version this build can read the key of.
        for (row, text) in [
            ("a string", "version = \"3\"\n"),
            ("out of range", "version = -1\n"),
            ("missing where the document requires it", ""),
        ] {
            assert!(matches!(parse(text), Err(Unusable::Unreadable(_))), "{row}");
        }
    }

    #[test]
    fn a_file_from_a_newer_build_stays_in_place_and_is_never_written() {
        let path = temp_path("newer");
        let original = b"version = 4\nfield_this_build_lacks = 1\n";
        std::fs::write(&path, original).unwrap();

        assert_eq!(open(&path, "Test store", parse), Opened::Refused);

        assert_eq!(std::fs::read(&path).unwrap(), original, "not moved");
        assert!(
            crate::atomic_write::atomic_write(&path, "version = 3\n").is_err(),
            "a store write is refused"
        );
        assert_eq!(std::fs::read(&path).unwrap(), original, "not written over");
        assert_eq!(files_beside(&path), ["newer.toml"], "nothing set aside");
        assert_eq!(
            notice(&path).as_deref(),
            Some(
                "Test store not restored: a newer quantick wrote it (format version 4); \
                 left as it is and not saved this session"
            )
        );
    }
}
