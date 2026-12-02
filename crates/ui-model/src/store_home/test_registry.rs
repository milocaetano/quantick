//! The cockpit registry the bundle tests share: the window's stores, in its
//! order, over paths no test resolves.

use super::*;

/// Where a store of the test registry would live. Never resolved: every test
/// points `capture`/`apply` at a scratch folder of its own.
fn unresolved_path() -> PathBuf {
    crate::scratch::thread_dir("cockpit-stores").join("unresolved-store.toml")
}

/// The cockpit registry the window assembles, over paths no test resolves.
pub(super) const COCKPIT_STORES: &[CockpitStore] = &cockpit_stores(StorePaths {
    alerts: unresolved_path,
    appearance: unresolved_path,
    ui_state: unresolved_path,
    indicators: unresolved_path,
    layouts: unresolved_path,
    workspaces: unresolved_path,
    market_settings: unresolved_path,
    indicator_presets: unresolved_path,
    bubble_assets: unresolved_path,
    chart_layers: unresolved_path,
    drawing_presets: unresolved_path,
    footprint_settings: unresolved_path,
    footprint_presets: unresolved_path,
    candle_presets: unresolved_path,
    paper_state: unresolved_path,
    symbols: unresolved_path,
});
