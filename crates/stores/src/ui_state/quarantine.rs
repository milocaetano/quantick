//! Set aside a workspace file this build cannot read, before defaults replace it.
//!
//! [`super::load`] opens on defaults when the file is unreadable or from an
//! unknown version, and the next save — at the latest the exit save — would
//! then write over the trader's original. So the original is first renamed to
//! the first free `<file>.unreadable-N` (a counter, not a timestamp: this crate
//! reads no clock). When even that fails, the path is refused for the rest of
//! the session: [`refused`] stops every write to it, so nothing replaces a file
//! that could not be kept. Either outcome leaves one notice for the trader,
//! read by [`notice`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The highest `N` tried for `<file>.unreadable-N`. With every slot taken the
/// file is not moved and its path is refused, as for a failed rename.
const QUARANTINE_SLOTS: u32 = 999;

/// What happened to one path this session: the trader's notice, and whether
/// writes to the path are refused because its file is still in place.
struct SetAside {
    notice: String,
    refused: bool,
}

/// Every workspace path this session set aside or failed to, by path.
static SET_ASIDE: Mutex<BTreeMap<PathBuf, SetAside>> = Mutex::new(BTreeMap::new());

fn record(path: &Path, set_aside: SetAside) {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf(), set_aside);
}

/// The one-line notice for the trader when `path`'s file was set aside (or
/// could not be) this session; `None` when its load was ordinary.
#[must_use]
pub fn notice(path: &Path) -> Option<String> {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .map(|set_aside| set_aside.notice.clone())
}

/// Whether writes to `path` are refused: its unreadable file could not be
/// moved aside, so a write would destroy it.
#[must_use]
pub(super) fn refused(path: &Path) -> bool {
    SET_ASIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .is_some_and(|set_aside| set_aside.refused)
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
/// recording the outcome. `why` says what was wrong with it, for the notice.
pub(super) fn set_aside(
    path: &Path,
    why: &str,
    rename: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) {
    let moved = free_slot(path)
        .ok_or_else(|| {
            std::io::Error::other(format!("all {QUARANTINE_SLOTS} quarantine names are taken"))
        })
        .and_then(|kept| rename(path, &kept).map(|()| kept));
    match moved {
        Ok(kept) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_QUARANTINED",
                path = %path.display(),
                kept = %kept.display(),
                why,
                action = "opening_on_defaults",
                "the workspace file was set aside before opening on defaults"
            );
            record(
                path,
                SetAside {
                    // The file name, not the path: a toast is one line, and the
                    // `-N` suffix is what the trader needs; the log names the path.
                    notice: format!(
                        "Workspace not restored: {why}; kept beside it as {}",
                        kept.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    refused: false,
                },
            );
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "UI_STATE_QUARANTINE_FAILED",
                path = %path.display(),
                %error,
                why,
                action = "workspace_writes_refused",
                "the workspace file could not be set aside, so it is never written this session"
            );
            record(
                path,
                SetAside {
                    notice: format!(
                        "Workspace not restored: {why}; it could not be set aside, \
                         so saving the workspace is off this session"
                    ),
                    refused: true,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Workspace, forget, load, load_with, save};
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        crate::scratch::thread_dir("ui-state-quarantine").join(format!("{name}.toml"))
    }

    fn kept_as(path: &Path, slot: u32) -> PathBuf {
        let mut name = path.file_name().unwrap().to_os_string();
        name.push(format!(".unreadable-{slot}"));
        path.with_file_name(name)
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
    fn an_unusable_file_is_kept_byte_for_byte_and_the_next_save_writes_beside_it() {
        // (row, original bytes, quarantine slots already taken, expected slot, notice cause)
        let rows: [(&str, &[u8], u32, u32, &str); 3] = [
            ("corrupt", b"this is not toml {{{", 0, 1, "unreadable"),
            ("not-utf8", &[0xff, 0xfe, 0x00, 0x41], 0, 1, "unreadable"),
            (
                "future",
                b"version = 99\ntabs = []\n",
                1,
                2,
                "format version 99",
            ),
        ];
        for (row, original, taken, slot, cause) in rows {
            let path = temp_path(row);
            std::fs::write(&path, original).unwrap();
            for earlier in 1..=taken {
                std::fs::write(kept_as(&path, earlier), b"an earlier one").unwrap();
            }

            assert_eq!(
                load(&path),
                Workspace::default(),
                "{row}: opens on defaults"
            );
            assert!(!path.exists(), "{row}: the original left its path");
            let kept = kept_as(&path, slot);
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
                notice.starts_with("Workspace not restored:"),
                "{row}: {notice}"
            );
            assert!(notice.contains(cause), "{row}: {notice}");
            assert!(
                notice.contains(&*kept.file_name().unwrap().to_string_lossy()),
                "{row}: {notice}"
            );
            assert!(!notice.contains('\n'), "{row}: one line");

            assert!(
                save(&path, &Workspace::default()),
                "{row}: the next save writes"
            );
            assert_eq!(
                load(&path),
                Workspace::default(),
                "{row}: a fresh, readable file"
            );
            assert_eq!(std::fs::read(&kept).unwrap(), original, "{row}: still kept");
        }
    }

    #[test]
    fn a_file_that_cannot_be_moved_aside_is_never_written_this_session() {
        let path = temp_path("stuck");
        let original = b"this is not toml {{{";
        std::fs::write(&path, original).unwrap();

        let workspace = load_with(&path, |_, _| Err(std::io::Error::other("denied")));

        assert_eq!(workspace, Workspace::default());
        assert!(!save(&path, &Workspace::default()), "the save is refused");
        assert!(!forget(&path), "deleting is a write too");
        assert_eq!(std::fs::read(&path).unwrap(), original, "untouched");
        assert_eq!(
            files_beside(&path),
            ["stuck.toml"],
            "nothing written beside it"
        );
        let notice = notice(&path).expect("a notice");
        assert!(notice.contains("saving the workspace is off"), "{notice}");
    }

    #[test]
    fn a_missing_file_opens_on_defaults_and_nothing_is_set_aside() {
        let path = temp_path("never-written");
        let workspace = load(&path);
        assert_eq!(workspace, Workspace::default());
        assert!(workspace.is_empty());
        assert!(!workspace.save_on_exit);
        assert!(!workspace.auto_save);
        assert_eq!(notice(&path), None);
        assert!(files_beside(&path).is_empty(), "nothing renamed or written");
        assert!(save(&path, &Workspace::default()), "saving is not refused");
    }
}
