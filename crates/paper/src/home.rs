//! Where the paper-trading journal lives by default, and the consolidation
//! that rescues history from the cwd-relative era.
//!
//! Resolution, explicit ask first: `QUANTICK_TRADES_DIR` > the in-app pick >
//! `[paper] trades_dir` > `Documents/Quantick/paper-trades`. Once (a `.consolidated`
//! marker in the home), startup copies legacy history in: never moves, never deletes.

use std::ffi::OsStr;

use std::path::{Path, PathBuf};

use quantick_sim::history;

/// The cwd-relative folder of the legacy era: still the final fallback
/// when the platform reports no documents folder, and always a
/// consolidation source when it exists.
pub const LEGACY_TRADES_DIR: &str = "paper-trades";

/// The shelf inside the documents folder — one recognizable place for
/// everything quantick may keep there.
pub const DOCUMENTS_SHELF: &str = "Quantick";

/// The file that marks the home as already consolidated. It lives in the
/// home itself so the one-time rescue stays one-time from every launch
/// directory — a flag in the cwd-relative sidecar would not.
pub const CONSOLIDATED_MARKER: &str = ".consolidated";

/// How many `.imported-N` names a clash may try before giving up — far
/// beyond any real journal, a backstop against a pathological folder.
pub const MAX_IMPORT_RENAMES: usize = 99;

/// The default journal home given a documents folder — and the legacy
/// cwd-relative folder when the platform reports none (headless CI, bare
/// setups): the old behaviour is honest there, inventing a home the user
/// cannot find is not.
pub fn default_trades_dir(documents: Option<PathBuf>) -> PathBuf {
    documents.map_or_else(
        || PathBuf::from(LEGACY_TRADES_DIR),
        |documents| documents.join(DOCUMENTS_SHELF).join(LEGACY_TRADES_DIR),
    )
}

/// The journal folder before the environment has its say: the user's own
/// in-app pick when one is stored, else the configured base, else the
/// documents home.
pub fn chosen(
    configured: Option<&str>,
    stored: Option<&str>,
    documents: Option<PathBuf>,
) -> PathBuf {
    stored
        .map(PathBuf::from)
        .or_else(|| configured.map(PathBuf::from))
        .unwrap_or_else(|| default_trades_dir(documents))
}

/// [`startup_home`] with its environment injected, so the whole decision
/// tree is testable against scratch folders.
pub fn resolve_startup_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
    documents: Option<PathBuf>,
    legacy_dir: &Path,
) -> (PathBuf, Option<ImportSummary>) {
    if configured.is_some() {
        // An explicit `[paper] trades_dir` keeps the legacy chain whole:
        // whoever wrote the key chose a home on purpose.
        return (chosen(configured, stored, documents), None);
    }
    let dest = default_trades_dir(documents);
    let marker = dest.join(CONSOLIDATED_MARKER);
    if marker.exists() {
        // The rescue already ran. A pick made since is the user's own
        // standing choice — it must survive every restart.
        if let Some(stored) = stored {
            return (PathBuf::from(stored), None);
        }
        // Still sweep the cwd-relative legacy folder: it is the one
        // source a home-side marker cannot see, and the pass is
        // copies-only and idempotent.
        let summary = consolidate_into(&dest, std::slice::from_ref(&legacy_dir.to_path_buf()));
        return (dest, Some(summary));
    }
    let mut sources = Vec::new();
    if let Some(stored) = stored {
        sources.push(PathBuf::from(stored));
    }
    sources.push(legacy_dir.to_path_buf());
    let summary = consolidate_into(&dest, &sources);
    if summary.failed == 0 && summary.source_unreadable == 0 {
        // Only a clean pass may retire the pick and declare the rescue
        // done: clearing after a failed or unreadable copy would orphan
        // the very files the rescue exists to keep reachable.
        if stored.is_some() {
            crate::state::clear_trades_dir(state_path);
        }
        write_consolidated_marker(&marker);
    }
    (dest, Some(summary))
}

/// Stamp the home as consolidated. A failed write only means the rescue
/// re-runs next launch — idempotent, so that is safe.
pub fn write_consolidated_marker(marker: &Path) {
    let written = marker
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| {
            std::fs::write(
                marker,
                "quantick wrote this after consolidating legacy paper-trading history \
                 into this folder; deleting it re-runs that one-time import.\n",
            )
        });
    if let Err(error) = written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_HISTORY_MARKER_FAILED",
            path = %marker.display(),
            %error,
            action = "rescue_reruns_next_launch",
            "could not stamp the journal home as consolidated"
        );
    }
}

/// What one consolidation pass did. Copies only — the sources keep every
/// file, which is what makes running the pass again safe.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    /// Files newly copied into the home.
    pub copied: usize,
    /// Files already in the home, byte-identical — skipped.
    pub identical: usize,
    /// Files whose name was taken by different content — copied under an
    /// `.imported-N` suffix so neither version is lost.
    pub renamed: usize,
    /// Files that are not readable quantick-trades history — left in
    /// place and logged, never guessed at.
    pub ignored: usize,
    /// Copies that failed with an I/O error (logged, file left in place).
    pub failed: usize,
    /// Sources that exist but could not be listed — a pass that could not
    /// see everything must not be treated as complete.
    pub source_unreadable: usize,
}

impl ImportSummary {
    /// How many files landed in the home this pass.
    pub fn imported(&self) -> usize {
        self.copied + self.renamed
    }
}

/// The toast's account of a consolidation pass — counts only, and it says
/// "copies" out loud so the move is trustworthy.
pub fn import_toast(summary: &ImportSummary) -> String {
    if summary.imported() == 0 && summary.failed == 0 {
        return "SIM: nothing new to import - every file is already in the journal.".to_owned();
    }
    let mut text = format!(
        "SIM: imported {} trade file(s) into the journal (copies - originals untouched)",
        summary.imported(),
    );
    if summary.identical > 0 {
        text.push_str(&format!(", {} already present", summary.identical));
    }
    if summary.ignored > 0 {
        text.push_str(&format!(
            ", {} not trade history - skipped",
            summary.ignored
        ));
    }
    if summary.failed > 0 {
        text.push_str(&format!(", {} failed - see the log", summary.failed));
    }
    if summary.source_unreadable > 0 {
        text.push_str(&format!(
            ", {} folder(s) unreadable - see the log",
            summary.source_unreadable,
        ));
    }
    text
}

/// Copy every trade-history file under each of `sources` into `dest`,
/// preserving the `<SYMBOL>/<session>.csv` layout. A loose file at a
/// source's root travels by its `# symbol=` header; one with no readable
/// symbol stays put (a symbol is never guessed). A source that is, holds,
/// or lives inside `dest` is left alone.
pub fn consolidate_into(dest: &Path, sources: &[PathBuf]) -> ImportSummary {
    let mut summary = ImportSummary::default();
    for source in sources {
        if source.as_path() == dest || dest.starts_with(source) || source.starts_with(dest) {
            continue;
        }
        if !source.exists() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(source) else {
            // Existing but unlistable is different from empty: the pass
            // did not see everything and must not claim it did.
            summary.source_unreadable += 1;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_HISTORY_SOURCE_UNREADABLE",
                path = %source.display(),
                action = "source_skipped",
                "could not list a consolidation source"
            );
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                if path == dest || dest.starts_with(&path) {
                    continue;
                }
                copy_symbol_folder(&path, dest, &mut summary);
            } else if is_history_file(&path) {
                copy_loose_file(&path, dest, &mut summary);
            }
        }
    }
    if summary != ImportSummary::default() {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_HISTORY_CONSOLIDATED",
            dest = %dest.display(),
            copied = summary.copied,
            identical = summary.identical,
            renamed = summary.renamed,
            ignored = summary.ignored,
            failed = summary.failed,
            source_unreadable = summary.source_unreadable,
            "paper-trading history consolidated into the journal home"
        );
    }
    summary
}

pub fn is_history_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == history::FILE_EXTENSION)
}

/// One `<SYMBOL>/` folder: every readable history file inside goes to the
/// same folder name under the home. A foreign `.csv` is never planted there.
pub fn copy_symbol_folder(folder: &Path, dest: &Path, summary: &mut ImportSummary) {
    let Some(name) = folder.file_name() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_history_file(path))
        .collect();
    paths.sort();
    for path in paths {
        let is_history =
            std::fs::read_to_string(&path).is_ok_and(|text| history::parse(&text).is_ok());
        if !is_history {
            summary.ignored += 1;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_HISTORY_IMPORT_SKIPPED",
                path = %path.display(),
                action = "file_left_in_place",
                "csv is not quantick-trades history - not planting it in the journal"
            );
            continue;
        }
        copy_one(&path, &dest.join(name), summary);
    }
}

/// A loose root-level file: its symbol comes from the `# symbol=` header,
/// or it stays behind.
pub fn copy_loose_file(path: &Path, dest: &Path, summary: &mut ImportSummary) {
    let symbol = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| history::parse(&text).ok())
        .and_then(|parsed| parsed.symbol);
    match symbol {
        Some(symbol) => {
            let folder = dest.join(quantick_engine::civil::sanitize_symbol(&symbol));
            copy_one(path, &folder, summary);
        }
        None => {
            summary.ignored += 1;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_HISTORY_IMPORT_SKIPPED",
                path = %path.display(),
                action = "file_left_in_place",
                "history file carries no readable symbol - not guessing a folder for it"
            );
        }
    }
}

pub fn copy_one(file: &Path, folder: &Path, summary: &mut ImportSummary) {
    match try_copy_one(file, folder) {
        Ok(Outcome::Copied) => summary.copied += 1,
        Ok(Outcome::Identical) => summary.identical += 1,
        Ok(Outcome::Renamed) => summary.renamed += 1,
        Err(error) => {
            summary.failed += 1;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_HISTORY_IMPORT_FAILED",
                path = %file.display(),
                %error,
                action = "file_left_in_place",
                "could not copy a history file into the journal home"
            );
        }
    }
}

pub enum Outcome {
    Copied,
    Identical,
    Renamed,
}

/// Copy `file` into `folder`: keep the name when free, skip when the same
/// bytes are already there (under any candidate name — that is what makes
/// a re-run change nothing), suffix `.imported-N` when the name is taken
/// by different content.
pub fn try_copy_one(file: &Path, folder: &Path) -> std::io::Result<Outcome> {
    let Some(name) = file.file_name() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "history file has no name",
        ));
    };
    let source_bytes = std::fs::read(file)?;
    let mut target = folder.join(name);
    let mut suffix = 0usize;
    loop {
        if !target.exists() {
            std::fs::create_dir_all(folder)?;
            // Durable replace: a crash mid-copy must not leave a torn
            // journal that parses as a shorter session and double-counts
            // after the next pass.
            quantick_workspace::durable_file::replace(&target, &source_bytes)?;
            return Ok(if suffix == 0 {
                Outcome::Copied
            } else {
                Outcome::Renamed
            });
        }
        if std::fs::read(&target)? == source_bytes {
            return Ok(Outcome::Identical);
        }
        suffix += 1;
        if suffix > MAX_IMPORT_RENAMES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "too many name clashes for one history file",
            ));
        }
        target = folder.join(import_name(name, suffix));
    }
}

/// `20260101-000000.csv` → `20260101-000000.imported-1.csv`: the session
/// stamp stays the sort key, the suffix says where the file came from, and
/// the kept extension keeps the ledger reading it.
pub fn import_name(name: &OsStr, suffix: usize) -> PathBuf {
    let name = Path::new(name);
    let stem = name
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = name
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned())
        .unwrap_or_else(|| history::FILE_EXTENSION.to_owned());
    PathBuf::from(format!("{stem}.imported-{suffix}.{extension}"))
}

#[cfg(test)]
#[path = "home_tests.rs"]
mod home_tests;
