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
//!
//! The policy is `quantick_paper::home`; this is its environment's half. The
//! per-run override and a test build's scratch are the caller's to inject:
//! nothing here reads a `cfg(test)`, so a release build can never journal
//! under scratch.

use quantick_paper::home::{
    DOCUMENTS_SHELF, ImportSummary, LEGACY_TRADES_DIR, chosen, resolve_startup_home,
};
use quantick_platform::folders::documents_dir;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The name the journal home asks the injected scratch for.
pub const JOURNAL_SCRATCH: &str = "paper-home";

/// That shelf as a path, when the platform reports a documents folder.
///
/// The one place the shelf is named. Everything quantick keeps for a trader —
/// the journal, the replay folder, the broker clock, the cockpit stores and
/// the trading lock — hangs off this, so renaming it is one edit rather than
/// a hunt through three modules. `QUANTICK_DATA_DIR` replaces it for one run.
#[must_use]
pub fn shelf_dir() -> Option<PathBuf> {
    data_root().or_else(|| shelf_in(documents_dir()))
}

/// `QUANTICK_DATA_DIR`, read by the launch root: this run's whole shelf.
pub(crate) fn data_root() -> Option<PathBuf> {
    crate::operator_home::operator_paths()
        .data_dir
        .as_ref()
        .map(PathBuf::from)
}

/// Where a run leaves its log and crash report: `logs` in the shelf.
#[must_use]
pub fn logs_dir() -> Option<PathBuf> {
    shelf_dir().map(|shelf| shelf.join("logs"))
}

/// The indicator scripts folder: `QUANTICK_INDICATORS_DIR`, else under the
/// data root, else the launch folder's.
#[must_use]
pub fn indicators_dir() -> PathBuf {
    use quantick_stores::script_library::{DEFAULT_DIR, operator_dir};
    let explicit = crate::operator_home::operator_paths()
        .indicators_dir
        .as_deref();
    match data_root() {
        Some(root) if explicit.is_none() => root.join(DEFAULT_DIR),
        _ => operator_dir(explicit),
    }
}

/// The shelf inside `documents`: `<documents>/Quantick`.
fn shelf_in(documents: Option<PathBuf>) -> Option<PathBuf> {
    documents.map(|documents| documents.join(DOCUMENTS_SHELF))
}

/// Resolve the journal home for this run and, exactly once, consolidate
/// the reachable legacy locations into it. The one-time-ness lives as a
/// marker file in the home itself (cwd-independent, unlike this sidecar);
/// after the rescue has run, a stored in-app pick is a live choice again
/// and wins, exactly as the picker's tooltip promises.
///
/// `scratch` is the caller's test scratch, asked for [`JOURNAL_SCRATCH`]; a
/// shipped build passes `None`. `trades_dir` is `QUANTICK_TRADES_DIR`, read
/// by the launch root: it overrides the history folder for one run, and
/// nothing is consolidated or cleared under it.
#[must_use]
pub fn startup_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
    scratch: Option<fn(&str) -> PathBuf>,
    trades_dir: Option<&OsStr>,
) -> (PathBuf, Option<ImportSummary>) {
    if let Some(scratch) = scratch {
        // A scratch run never scans, consolidates into, or journals under a
        // real documents folder.
        return (scratch(JOURNAL_SCRATCH), None);
    }
    if let Some(env) = trades_dir {
        // An explicit per-run ask — a QA or autostart run must never
        // touch, or even scan, the real home.
        return (PathBuf::from(env), None);
    }
    if let Some(root) = data_root() {
        // A data root is the run's whole shelf: no pick, config or legacy
        // folder outside it is read or consolidated.
        return (root.join(LEGACY_TRADES_DIR), None);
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

#[cfg(test)]
#[path = "paper_home_tests.rs"]
mod paper_home_tests;
