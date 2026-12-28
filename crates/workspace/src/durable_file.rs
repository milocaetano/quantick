//! The one way a user-state file is replaced: a temp sibling, synced to the
//! disk, then renamed over the file — after the session write gate
//! ([`crate::write_refusal::guard_write`]). Owned here, below `stores` and
//! `paper`, so every writer of the trader's files shares it.
//!
//! `std::fs::write` truncates before it writes, so a crash mid-write would
//! leave a half file; a rename without a sync first can, after a power loss,
//! leave the renamed file empty. Syncing the temp before the rename keeps
//! either the old document or the new one whole.
//!
//! A folder of the trader's is moved into place the same way
//! ([`rename_folder`]): after the gate, its files already synced.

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

/// Move the folder `from` to `to`, unless this session writes no store. The
/// caller syncs the files inside first and keeps `to` free.
///
/// # Errors
///
/// The gate refused or the rename failed: both folders are then as they were.
pub fn rename_folder(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::write_refusal::guard_write(to).map_err(std::io::Error::other)?;
    std::fs::rename(from, to)?;
    sync_parent(to);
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
fn temp_sibling(path: &Path) -> PathBuf {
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
#[path = "durable_file_tests.rs"]
mod durable_file_tests;
