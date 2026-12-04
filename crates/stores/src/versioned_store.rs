//! One load for every versioned store file, and the set-aside that keeps a
//! file this build cannot use.
//!
//! A store opens on defaults when its file is unreadable or from an unknown
//! version, and its next save would then write over the trader's original.
//! So [`open`] first renames the original to the first free
//! `<file>.unreadable-N` (a counter, not a timestamp: this crate reads no
//! clock), and an earlier `-N` is never reused. When even that fails, the path
//! is refused for the rest of the session: [`guard`], which every store write
//! passes, stops each write to it, so nothing replaces a file that could not
//! be kept. Either outcome leaves one notice naming the store, read by
//! [`notice`]. Owner: this crate; each store module calls [`open`] and
//! decides what its defaults are.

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
    /// A well-formed file from another format version.
    Version(u32),
}

impl Unusable {
    /// The cause as the trader's notice states it.
    fn why(&self) -> String {
        match self {
            Self::Unreadable(_) => "the file is unreadable".to_owned(),
            Self::Version(version) => format!("the file is from format version {version}"),
        }
    }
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
    /// The unusable file could not be moved, so no write may reach its path.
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

/// Parse `text` as the TOML document `F`, refusing any version but `expected`.
///
/// # Errors
/// [`Unusable::Unreadable`] when it does not parse, [`Unusable::Version`] when
/// it is another version's.
pub fn parse_versioned<F: serde::de::DeserializeOwned>(
    text: &str,
    expected: u32,
    version: impl FnOnce(&F) -> u32,
) -> Result<F, Unusable> {
    let file: F = toml::from_str(text).map_err(|error| Unusable::Unreadable(error.to_string()))?;
    match version(&file) {
        found if found == expected => Ok(file),
        found => Err(Unusable::Version(found)),
    }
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
/// may open on defaults. `store` names the file in the notice and the log.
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
        Err(unusable) => set_aside(path, store, &unusable, rename),
    }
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

/// Whether writes to `path` are refused: its unusable file could not be
/// moved aside, so a write would destroy it.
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
/// The session writes no store, or `path` holds a file that could not be kept.
pub(crate) fn guard(path: &Path) -> std::io::Result<()> {
    quantick_workspace::write_refusal::guard_write(path).map_err(std::io::Error::other)?;
    if refused(path) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "STORE_FILE_WRITE_REFUSED",
            path = %path.display(),
            action = "nothing_written",
            "the unusable file here could not be set aside, so it is not overwritten"
        );
        return Err(std::io::Error::other(
            "the unusable file here could not be set aside, so it is not overwritten",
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
        Unusable::Version(_) => "",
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

    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct Document {
        version: u32,
    }

    fn parse(text: &str) -> Result<Document, Unusable> {
        parse_versioned(text, VERSION, |document: &Document| document.version)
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
        let rows: [(&str, &[u8], u32, u32, &str); 4] = [
            ("corrupt", CORRUPT, 0, 1, "the file is unreadable"),
            (
                "not-utf8",
                &[0xff, 0xfe, 0x00, 0x41],
                0,
                1,
                "the file is unreadable",
            ),
            ("future", b"version = 99\n", 0, 1, "format version 99"),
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
            Opened::Loaded(Document { version: VERSION })
        );
        assert_eq!(files_beside(&path), ["current.toml"]);
        assert_eq!(notice(&path), None);
    }
}
