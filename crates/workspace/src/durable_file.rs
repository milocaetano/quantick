//! The one way a user-state file is replaced: a temp sibling, synced to the
//! disk, then renamed over the file — after the session write gate
//! ([`crate::write_refusal::guard_write`]). Owned here, below `stores` and
//! `paper`, so every writer of the trader's files shares it.
//!
//! `std::fs::write` truncates before it writes, so a crash mid-write would
//! leave a half file; a rename without a sync first can, after a power loss,
//! leave the renamed file empty. Syncing the temp before the rename keeps
//! either the old document or the new one whole.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Replace `path` with `bytes`, durably, unless this session writes no store.
///
/// # Errors
///
/// The gate refused (nothing is written), or the temp write, sync or rename
/// failed: the file at `path` is then untouched and the temp sibling removed.
pub fn replace(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    crate::write_refusal::guard_write(path).map_err(std::io::Error::other)?;
    let temp = temp_sibling(path);
    write_synced(&temp, bytes.as_ref())
        .and_then(|()| std::fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })?;
    sync_parent(path);
    Ok(())
}

/// Create or truncate `path`, write `bytes` and sync them to the disk. For a
/// staged file a later rename installs; the caller owns the gate.
///
/// # Errors
///
/// The create, write or sync failed.
pub fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// `<file>.tmp` beside `path`: appended, so `a.toml` and `a.json` never share one.
#[must_use]
pub fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(".tmp");
    PathBuf::from(name)
}

/// Best effort: sync the folder so the rename itself survives a power loss.
/// Windows opens no folder as a file, and its renames carry no such step.
fn sync_parent(path: &Path) {
    #[cfg(unix)]
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let _ = std::fs::File::open(parent).and_then(|folder| folder.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::ScratchDir;
    use crate::write_refusal::{WritesRefused, refuse_writes_on_this_thread};

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temp() {
        let dir = ScratchDir::new("durable-file-ok");
        let path = dir.join("store.toml");
        std::fs::write(&path, "old").unwrap();
        replace(&path, "new").expect("written");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!temp_sibling(&path).exists());
    }

    /// The rename fails because the destination is a folder: the bytes reached
    /// the temp sibling, which must not outlive the failure.
    #[test]
    fn a_failed_rename_removes_the_temp() {
        let dir = ScratchDir::new("durable-file-rename");
        let path = dir.join("store.toml");
        std::fs::create_dir_all(path.join("occupied")).unwrap();
        assert!(replace(&path, "new").is_err());
        assert!(
            path.join("occupied").is_dir(),
            "the destination is untouched"
        );
        assert!(!temp_sibling(&path).exists());
    }

    /// The temp write fails: the trader's file keeps its old text.
    #[test]
    fn a_failed_write_leaves_the_original_whole() {
        let dir = ScratchDir::new("durable-file-blocked");
        let path = dir.join("store.toml");
        std::fs::write(&path, "old").unwrap();
        std::fs::create_dir_all(temp_sibling(&path)).unwrap();
        assert!(replace(&path, "new").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    }

    #[test]
    fn a_session_that_writes_no_store_writes_nothing() {
        let dir = ScratchDir::new("durable-file-refused");
        let path = dir.join("store.toml");
        refuse_writes_on_this_thread(Some(WritesRefused {
            hooks: vec!["QUANTICK_UI_STATE".to_owned()],
        }));
        let refused = replace(&path, "new");
        refuse_writes_on_this_thread(None);
        assert!(refused.is_err());
        assert!(!path.exists() && !temp_sibling(&path).exists());
    }
}
