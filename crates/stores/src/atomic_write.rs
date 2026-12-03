//! The one way a store replaces its file: a temp sibling, then a rename.
//!
//! `std::fs::write` truncates before it writes, so a crash mid-write would
//! leave the trader a half file. Writing `<file>.tmp` and renaming it over the
//! file swaps the whole document in one step; the old file stays whole until
//! then.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Replace `path` with `bytes`, after the session's write guard.
///
/// # Errors
///
/// The session writes no store, or the temp write or the rename failed. The
/// file at `path` is then untouched and the temp sibling removed.
pub(crate) fn atomic_write(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    quantick_workspace::write_refusal::guard_write(path).map_err(std::io::Error::other)?;
    let temp = temp_sibling(path);
    std::fs::write(&temp, bytes)
        .and_then(|()| std::fs::rename(&temp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
}

/// `<file>.tmp` beside `path`: appended, so `a.toml` and `a.json` never share one.
fn temp_sibling(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(".tmp");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::ScratchDir;

    #[test]
    fn a_write_replaces_the_file_and_leaves_no_temp() {
        let dir = ScratchDir::new("atomic-write-ok");
        let path = dir.join("store.toml");
        std::fs::write(&path, "old").unwrap();
        atomic_write(&path, "new").expect("written");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!temp_sibling(&path).exists());
    }

    /// The rename fails because the destination is a folder: the bytes reached
    /// the temp sibling, which must not outlive the failure.
    #[test]
    fn a_failed_rename_removes_the_temp() {
        let dir = ScratchDir::new("atomic-write-rename");
        let path = dir.join("store.toml");
        std::fs::create_dir_all(path.join("occupied")).unwrap();
        assert!(atomic_write(&path, "new").is_err());
        assert!(
            path.join("occupied").is_dir(),
            "the destination is untouched"
        );
        assert!(!temp_sibling(&path).exists());
    }

    /// The temp write fails: the trader's file keeps its old text.
    #[test]
    fn a_failed_write_leaves_the_original_whole() {
        let dir = ScratchDir::new("atomic-write-blocked");
        let path = dir.join("store.toml");
        std::fs::write(&path, "old").unwrap();
        std::fs::create_dir_all(temp_sibling(&path)).unwrap();
        assert!(atomic_write(&path, "new").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    }

    #[test]
    fn a_session_that_writes_no_store_writes_nothing() {
        use quantick_workspace::write_refusal::{WritesRefused, refuse_writes_on_this_thread};
        let dir = ScratchDir::new("atomic-write-refused");
        let path = dir.join("store.toml");
        refuse_writes_on_this_thread(Some(WritesRefused {
            hooks: vec!["QUANTICK_UI_STATE".to_owned()],
        }));
        let refused = atomic_write(&path, "new");
        refuse_writes_on_this_thread(None);
        assert!(refused.is_err());
        assert!(!path.exists() && !temp_sibling(&path).exists());
    }
}
