//! A per-run secret published beside the instance descriptors.
//!
//! A helper process that quantick launches proves itself by reading a file
//! only the current user can read. That file lives in the same private
//! directory as the control-plane descriptor and is written and checked by
//! the same code ([`crate::discovery`]'s private-file helpers), so it has the
//! descriptor's protections: the user owns it, it carries a private mode or
//! ACL, and links are refused. Discovery reads only `*.json`, so the secret
//! file is never taken for a descriptor.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::discovery::{
    DiscoveryError, ensure_explicit_private_directory, private_new_file, remove_owned_descriptor,
    runtime_instances_dir, verify_private_file,
};

/// Extension of every secret file. Never `json`, which discovery reads.
pub const SECRET_FILE_EXTENSION: &str = "secret";

/// A published secret file, removed when dropped.
#[derive(Debug)]
pub struct PublishedSecret {
    path: PathBuf,
}

impl PublishedSecret {
    /// Where the file is, for the helper process to be pointed at.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PublishedSecret {
    fn drop(&mut self) {
        let _ = remove_owned_descriptor(&self.path);
    }
}

/// Publish `contents` as `<stem>.secret` in the private runtime directory.
///
/// # Errors
///
/// The directory cannot be made private, `stem` is not a plain file stem, or
/// the file cannot be written privately.
pub fn publish_secret(stem: &str, contents: &[u8]) -> Result<PublishedSecret, DiscoveryError> {
    publish_secret_in(&runtime_instances_dir()?, stem, contents)
}

/// [`publish_secret`] into an explicit directory.
///
/// # Errors
///
/// As [`publish_secret`].
pub fn publish_secret_in(
    directory: &Path,
    stem: &str,
    contents: &[u8],
) -> Result<PublishedSecret, DiscoveryError> {
    let plain = !stem.is_empty()
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if !plain {
        return Err(DiscoveryError::new(
            "a secret file stem is ASCII letters, digits, '-' and '_' only",
        ));
    }
    ensure_explicit_private_directory(directory)?;
    let target = directory.join(format!("{stem}.{SECRET_FILE_EXTENSION}"));
    // A file left by a crashed run whose process id this run inherited: it
    // is this user's own and private, or removing it refuses.
    remove_owned_descriptor(&target)?;
    // A file another publisher created between the removal and this open
    // fails `create_new` and is left alone; only a file this call created is
    // cleaned up when writing it fails.
    let mut file = private_new_file(&target)?;
    let written = file
        .write_all(contents)
        .and_then(|()| file.sync_all())
        .map_err(|error| DiscoveryError::io("write private secret file", error))
        .and_then(|()| verify_private_file(&target));
    if let Err(error) = written {
        drop(file);
        let _ = std::fs::remove_file(&target);
        return Err(error);
    }
    Ok(PublishedSecret { path: target })
}

#[cfg(test)]
#[path = "secret_file_tests.rs"]
mod secret_file_tests;
