//! Why a session writes no store, and the one gate every store write asks
//! (decision DS7). Headless, so the refusal is a value a caller matches on,
//! not a sentence it parses.
//!
//! The launch root decides the refusal once ([`refuse_writes`]); every
//! writer below it — the cockpit stores, the paper sidecar, the strategy
//! bank, the window's own files — asks [`guard_write`] before it touches the
//! disk, so a refused session writes nothing rather than some files.

use std::path::Path;
use std::sync::OnceLock;

/// Why a session writes no store (decision DS7): the `QUANTICK_*` names set
/// at launch that this build does not read. Typed, so a caller tells a
/// refusal from an I/O failure and a reader lists the names rather than
/// parsing a sentence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "saving is off: {} set, which this build does not read \
     (capture hooks need a --features harness build)",
    .hooks.join(", ")
)]
pub struct WritesRefused {
    /// The unread names, sorted and unique.
    pub hooks: Vec<String>,
}

impl From<WritesRefused> for String {
    fn from(refused: WritesRefused) -> Self {
        refused.to_string()
    }
}

impl WritesRefused {
    /// Why a session must write no store: `Some` when `unread`, the `QUANTICK_*`
    /// names set at launch that this build does not read, has any, all of them
    /// logged in one line. The launch root asks before any store is read or
    /// written.
    ///
    /// A capture run points each store at scratch through a harness hook; against
    /// a build without that hook, the run would otherwise save over the trader's
    /// real cockpit. Refusing the session's writes, rather than guessing which
    /// variable meant what, is the one answer that cannot write half of it.
    #[must_use]
    pub fn of(unread: Vec<String>) -> Option<Self> {
        if unread.is_empty() {
            return None;
        }
        let names = unread.join(", ");
        tracing::warn!(
            target: "quantick::app",
            event_code = "UNKNOWN_HOOK",
            hooks = %names,
            action = "store_writes_refused",
            "this build reads none of these; nothing is saved this session. \
             Check the spelling against a `--features harness` build's \
             `--dump-hook-registry`; harness hooks need such a build"
        );
        Some(Self { hooks: unread })
    }
}

/// This session's refusal, set once by the launch root.
static WRITES_REFUSED: OnceLock<WritesRefused> = OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// The same refusal for one test thread only.
    static THREAD_WRITES_REFUSED: std::cell::RefCell<Option<WritesRefused>> =
        const { std::cell::RefCell::new(None) };
}

/// Refuse every store write for the rest of this session.
pub fn refuse_writes(refused: WritesRefused) {
    let _ = WRITES_REFUSED.set(refused);
}

/// [`refuse_writes`] for the calling test thread only; `None` lifts it.
#[cfg(any(test, feature = "test-support"))]
pub fn refuse_writes_on_this_thread(refused: Option<WritesRefused>) {
    THREAD_WRITES_REFUSED.with(|slot| *slot.borrow_mut() = refused);
}

/// A refusal of every store write on one test thread, lifted when dropped.
#[cfg(any(test, feature = "test-support"))]
#[must_use = "the refusal lifts when the guard drops"]
pub struct ThreadWritesRefused(());

/// Refuse every store write on the calling test thread, as a session
/// launched with an unread hook does, until the guard drops.
#[cfg(any(test, feature = "test-support"))]
pub fn refuse_test_writes() -> ThreadWritesRefused {
    refuse_writes_on_this_thread(Some(WritesRefused {
        hooks: vec!["QUANTICK_TEST_HOOK".to_owned()],
    }));
    ThreadWritesRefused(())
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for ThreadWritesRefused {
    fn drop(&mut self) {
        refuse_writes_on_this_thread(None);
    }
}

/// Why store writes are refused this session, if they are.
#[must_use]
pub fn writes_refused() -> Option<WritesRefused> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(reason) = THREAD_WRITES_REFUSED.with(|refused| refused.borrow().clone()) {
        return Some(reason);
    }
    WRITES_REFUSED.get().cloned()
}

/// Ask before writing `path`: `Err` with the reason, logged, when this
/// session writes no store.
///
/// # Errors
///
/// The session's [`WritesRefused`], when it has one.
pub fn guard_write(path: &Path) -> Result<(), WritesRefused> {
    guard_writes(&path.display())
}

/// [`guard_write`] for a write that touches several stores, named by
/// `target` rather than by one path.
///
/// # Errors
///
/// The session's [`WritesRefused`], when it has one.
pub fn guard_writes(target: &dyn std::fmt::Display) -> Result<(), WritesRefused> {
    match writes_refused() {
        None => Ok(()),
        Some(reason) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "STORE_WRITE_REFUSED",
                path = %target,
                reason = %reason,
                action = "nothing_written",
                "this session writes no store"
            );
            Err(reason)
        }
    }
}

#[cfg(test)]
#[path = "write_refusal_tests.rs"]
mod write_refusal_tests;
