//! The smallest temporary directory that removes itself, so these tests stay
//! inside the no-dependency rule the whole crate is built on.
//!
//! [`run_token`] is a pid *and* the nanosecond the process started, which neither a later run nor a
//! concurrent one can reproduce, so two worktrees running the suite at once never share a fixture
//! directory, and `Drop` leaves nothing to inherit.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, process};

/// A token no other run of this crate can produce. Read once per process.
fn run_token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        format!("{}-{nanos}", process::id())
    })
}

/// A directory that removes itself, with everything under it, when dropped.
pub struct ScratchDir(PathBuf);

impl ScratchDir {
    /// A fresh directory, unique to this run and this call.
    pub fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "quantick-guards-{}-{}-{label}",
            run_token(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("temp dir is creatable");
        Self(path)
    }

    /// The directory itself.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// So a `ScratchDir` stands where a `PathBuf` root would: `root.join(..)`, `check(&root)`.
impl std::ops::Deref for ScratchDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ScratchDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
#[path = "scratch_dir_tests.rs"]
mod scratch_dir_tests;
