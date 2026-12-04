//! Resolved workspace store locations supplied by the process shell.
use std::path::PathBuf;

/// Where the cockpit's stores live this run, each resolved by its own module.
/// A carrier without behaviour; the layouts path lives on
/// [`quantick_workspace::layout_store::LayoutStore`], beside its write rule.
pub struct ResolvedStorePaths {
    /// The picker's added instruments ([`crate::symbols_file`]).
    pub symbols: PathBuf,
    pub chart_layers: PathBuf,
    /// The footprint's live edits.
    pub footprint_settings: PathBuf,
    pub indicator_presets: PathBuf,
    pub ui_state: PathBuf,
    pub bubble_assets: PathBuf,
}
