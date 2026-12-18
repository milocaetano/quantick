//! Platform and captured environment inputs for the headless cockpit home.
//!
//! The policy lives in `quantick_stores::home` and `quantick_ui_model::store_home`;
//! this injects the documents shelf, the captured hooks and the operator's theme,
//! while letting a test build supply its own scratch path function.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use quantick_stores::home::CockpitStore;
use quantick_ui_model::store_home::{StoreHome, store_path};

use crate::operator_home::operator_paths;

static HOME: StoreHome = StoreHome::new();

pub fn home() -> Option<PathBuf> {
    HOME.home(crate::paper_home::shelf_dir)
}

pub fn resolve(file: &str, captured: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    HOME.resolve(file, crate::paper_home::shelf_dir, captured)
}

/// Where a cockpit store's `file` lives this run: the home and the captured
/// environment, or the injected `scratch` with nothing captured. The
/// operator's theme still wins for the appearance file, in every build.
pub fn path(
    file: &str,
    scratch: Option<fn(&str) -> PathBuf>,
    captured: fn(&str) -> Option<OsString>,
) -> PathBuf {
    let theme = (file == quantick_stores::appearance::THEME_FILE)
        .then(|| operator_paths().theme.clone())
        .flatten()
        .map(PathBuf::from);
    match scratch {
        Some(scratch) => store_path(file, &scratch, &|_| None, theme),
        None => store_path(file, &|name| resolve(name, captured), &captured, theme),
    }
}

/// This run's journal home, resolved by [`crate::paper_home::startup_home`]
/// with the caller's `scratch` and the operator's `QUANTICK_TRADES_DIR`.
pub fn journal_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
    scratch: Option<fn(&str) -> PathBuf>,
) -> (PathBuf, Option<quantick_paper::home::ImportSummary>) {
    crate::paper_home::startup_home(
        configured,
        stored,
        state_path,
        scratch,
        operator_paths().trades_dir.as_deref(),
    )
}

pub fn consolidate_once(
    has_scratch: bool,
    stores: &[CockpitStore],
    captured: impl Fn(&str) -> Option<OsString>,
) {
    HOME.consolidate_once(
        has_scratch,
        crate::paper_home::shelf_dir,
        stores,
        captured,
        || operator_paths().theme.is_some(),
    );
}

pub fn rescue_notice() -> Option<String> {
    HOME.rescue_notice()
}

/// The launch-time footprint preset: `QUANTICK_FOOTPRINT` (a capture pointing
/// at another preset; scenario harness only), else the tracked file.
pub fn footprint_preset(captured: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    quantick_stores::footprint_config::preset_path(captured("QUANTICK_FOOTPRINT"))
}
