//! The one way a store replaces its file: the store's own refusal
//! ([`crate::versioned_store::guard`]), then
//! [`quantick_workspace::durable_file::replace`] — a synced temp sibling
//! renamed over the file.

use std::path::Path;

/// Replace `path` with `bytes`, after the store write gate.
///
/// # Errors
///
/// The gate refused, or the durable replace failed; the file at `path` is
/// then untouched.
pub(crate) fn atomic_write(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    crate::versioned_store::guard(path)?;
    quantick_workspace::durable_file::replace(path, bytes)
}
