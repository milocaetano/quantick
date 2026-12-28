//! The paper-trading sidecar ([`quantick_paper::state`]) and the catalog this
//! build ships.

pub(crate) use quantick_paper::state::*;

/// The instrument catalog this build ships.
pub(crate) const INSTRUMENTS: &str = include_str!("../config/instruments.toml");

#[cfg(test)]
/// A store of its own per call, for tests: tests must not restore one
/// another's paper state, nor rewrite the repo's copy.
pub(crate) fn scratch_path() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Inside the thread's own directory rather than beside it: the file is
    // then removed with the directory when the test's thread ends, and the
    // counter only has to separate this thread's files from each other.
    crate::scratch::thread_dir("paper-state")
        .join(format!("{}.toml", NEXT.fetch_add(1, Ordering::Relaxed)))
}
