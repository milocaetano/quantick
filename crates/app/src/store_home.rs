//! Platform and captured environment inputs for the headless cockpit home.
pub(crate) use quantick_stores::home::*;
use quantick_ui_model::store_home::{StoreHome, cockpit_stores, store_path};
#[cfg(test)]
pub(crate) use quantick_workspace::write_refusal::refuse_writes_on_this_thread;
pub(crate) use quantick_workspace::write_refusal::{WritesRefused, refuse_writes, writes_refused};
use std::path::PathBuf;

static HOME: StoreHome = StoreHome::new();
pub(crate) const COCKPIT_STORES: &[CockpitStore] = &cockpit_stores(path);

fn captured(name: &str) -> Option<std::ffi::OsString> {
    #[cfg(any(feature = "scenario-harness", test))]
    {
        crate::hooks::captured::var(name).map(Into::into)
    }
    #[cfg(not(any(feature = "scenario-harness", test)))]
    {
        let _ = name;
        None
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    HOME.home(crate::paper_home::shelf_dir)
}
pub(crate) fn resolve(file: &str) -> PathBuf {
    HOME.resolve(file, crate::paper_home::shelf_dir, captured)
}
/// Where a cockpit store's `file` lives this run. Under test a scratch file
/// per thread and home epoch, never the captured environment or the home:
/// app tests mint scratch through app's own scratch module. The operator's
/// theme still wins for the appearance file, under test too.
pub(crate) fn path(file: &str) -> PathBuf {
    let theme = (file == quantick_stores::appearance::THEME_FILE)
        .then(|| crate::launch::operator_paths().theme.clone())
        .flatten()
        .map(PathBuf::from);
    if cfg!(test) {
        return store_path(file, &scratch, &|_| None, theme);
    }
    store_path(file, &resolve, &captured, theme)
}
/// The paper sidecar takes a fresh scratch file per call; see its module.
fn scratch(file: &str) -> PathBuf {
    if file == quantick_paper::state::STATE_FILE {
        return crate::paper_state::scratch_path();
    }
    test_path(file)
}
pub(crate) fn consolidate_once() -> Option<RescueSummary> {
    HOME.consolidate_once(
        cfg!(test),
        crate::paper_home::shelf_dir,
        COCKPIT_STORES,
        captured,
        || crate::launch::operator_paths().theme.is_some(),
    )
}
pub(crate) fn rescue_notice() -> Option<String> {
    HOME.rescue_notice()
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "scenario-harness", test))]
crate::hooks::declare_hooks![
    "QUANTICK_BUBBLE_ASSETS",
    "QUANTICK_CANDLE_PRESETS",
    "QUANTICK_CHART_LAYERS",
    "QUANTICK_DRAWING_PRESETS",
    "QUANTICK_FOOTPRINT_SETTINGS",
    "QUANTICK_FOOTPRINT_PRESETS",
    "QUANTICK_INDICATOR_PRESETS",
    "QUANTICK_INDICATORS_STATE",
    "QUANTICK_INSTRUMENTS",
    "QUANTICK_LAYOUTS",
    "QUANTICK_MARKET_SETTINGS",
    "QUANTICK_PAPER_STATE",
    "QUANTICK_STRATEGY_PRESETS",
    "QUANTICK_SYMBOLS",
    "QUANTICK_TRADING_LOCK",
    "QUANTICK_TRADING_LOCK_DAY",
    "QUANTICK_UI_STATE"
];
