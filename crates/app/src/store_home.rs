//! Platform and captured environment inputs for the headless cockpit home.
pub(crate) use quantick_stores::home::*;
use quantick_ui_model::store_home::{StoreHome, StorePaths, cockpit_stores};
#[cfg(test)]
pub(crate) use quantick_workspace::write_refusal::refuse_writes_on_this_thread;
pub(crate) use quantick_workspace::write_refusal::{
    WritesRefused, guard_write, refuse_writes, writes_refused,
};
use std::path::PathBuf;

static HOME: StoreHome = StoreHome::new();
pub(crate) const COCKPIT_STORES: &[CockpitStore] = &cockpit_stores(StorePaths {
    alerts: crate::app::alerts_runtime::path,
    appearance: crate::theme::store::path,
    ui_state: crate::ui_state::default_path,
    indicators: crate::indicators::state_file::default_path,
    layouts: crate::layouts::default_path,
    workspaces: crate::layouts::workspaces_path,
    market_settings: crate::layouts::market_settings_path,
    indicator_presets: crate::indicators::preset_file::default_path,
    bubble_assets: crate::bubble_presets::assets_path,
    chart_layers: crate::chart_layers::default_path,
    drawing_presets: crate::drawings::presets::default_path,
    footprint_settings: crate::footprint_config::settings_path,
    footprint_presets: crate::footprint_presets::default_path,
    candle_presets: crate::candle_presets::default_path,
    paper_state: crate::paper_state::default_path,
    symbols: crate::symbols_file::default_path,
});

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
