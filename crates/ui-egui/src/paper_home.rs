//! Where the paper-trading journal lives by default, and the consolidation
//! that rescues history from the cwd-relative era.
//!
//! Before this module every quantick path was cwd-relative — launching the
//! app from a different folder silently switched the journal, and even the
//! sidecar remembering the user's picked folder. Trades were never deleted,
//! but they were scattered; that is the "my old trades are gone" report.
//! The durable home is the user's documents folder
//! (`Documents/Quantick/paper-trades`), the one path that does not care
//! where the app was launched from.
//!
//! Resolution keeps its spirit — an explicit ask always wins:
//! `QUANTICK_TRADES_DIR` (one run) > the folder picked in-app
//! (`paper-state.toml`) > `[paper] trades_dir` in the config > the
//! documents home. Exactly once — recorded by a `.consolidated` marker in
//! the home itself, so the one-time-ness holds from every launch
//! directory — startup also *consolidates*: copy — never move, never
//! delete — what the reachable legacy locations still hold into the home,
//! retiring the pre-rescue pick. From then on a pick made in-app is a
//! standing choice again and survives every restart. The copy skips
//! byte-identical files, so the ongoing sweep of the cwd-relative legacy
//! folder stays safe to repeat.

pub(crate) use quantick_paper::home::*;

use quantick_platform::folders::documents_dir;
use std::path::{Path, PathBuf};

/// The name the journal home asks the injected scratch for.
pub(crate) const JOURNAL_SCRATCH: &str = "paper-home";

/// That shelf as a path, when the platform reports a documents folder.
///
/// The one place the shelf is named. Everything quantick keeps for a trader —
/// the journal, the replay folder, the broker clock — hangs off this, so
/// renaming it is one edit rather than a hunt through three modules.
pub(crate) fn shelf_dir() -> Option<PathBuf> {
    documents_dir().map(|documents| documents.join(DOCUMENTS_SHELF))
}

/// Resolve the journal home for this run and, exactly once, consolidate
/// the reachable legacy locations into it. The one-time-ness lives as a
/// marker file in the home itself (cwd-independent, unlike this sidecar);
/// after the rescue has run, a stored in-app pick is a live choice again
/// and wins, exactly as the picker's tooltip promises.
pub(crate) fn startup_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
) -> (PathBuf, Option<ImportSummary>) {
    if let Some(scratch) = crate::store_home::SCRATCH {
        // A scratch run never scans, consolidates into, or journals under a
        // real documents folder.
        return (scratch(JOURNAL_SCRATCH), None);
    }
    if let Some(env) = trades_dir_override() {
        // An explicit per-run ask — a QA or autostart run must never
        // touch, or even scan, the real home.
        return (PathBuf::from(env), None);
    }
    if quantick_workspace::write_refusal::writes_refused().is_some() {
        // A session that writes no store consolidates nothing either.
        return (chosen(configured, stored, documents_dir()), None);
    }
    resolve_startup_home(
        configured,
        stored,
        state_path,
        documents_dir(),
        Path::new(LEGACY_TRADES_DIR),
    )
}

/// `QUANTICK_TRADES_DIR`, read by the launch root: overrides the history
/// folder for one run; nothing is consolidated or cleared under it.
fn trades_dir_override() -> Option<std::ffi::OsString> {
    crate::launch::operator_paths().trades_dir.clone()
}
