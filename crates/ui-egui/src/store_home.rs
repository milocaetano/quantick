//! Platform and captured environment inputs for the headless cockpit home.
//! The policy is `quantick_stores::home`, `quantick_ui_model::store_home` and
//! `quantick_shell_runtime::store_home`; this binds the test scratch and hooks.
use quantick_shell_runtime::store_home as runtime;
use quantick_shell_runtime::workspace_bundle::CockpitHome;
use quantick_stores::home::CockpitStore;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::store_home::cockpit_stores;
use std::path::{Path, PathBuf};

pub(crate) const COCKPIT_STORES: &[CockpitStore] = &cockpit_stores(path);
/// This run's cockpit, as the workspace file owner reads and writes it.
pub(crate) const COCKPIT_HOME: CockpitHome = CockpitHome {
    stores: COCKPIT_STORES,
    path,
    home,
    footprint_preset,
};

fn captured(name: &str) -> Option<std::ffi::OsString> {
    #[cfg(any(feature = "scenario-harness", test))]
    {
        quantick_feed::hooks::captured::var(name).map(Into::into)
    }
    #[cfg(not(any(feature = "scenario-harness", test)))]
    {
        let _ = name;
        None
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    runtime::home()
}
pub(crate) fn resolve(file: &str) -> PathBuf {
    runtime::resolve(file, captured)
}
pub(crate) fn path(file: &str) -> PathBuf {
    runtime::path(file, SCRATCH, captured)
}

/// Where the trader's own files live this run: the scratch, else the home.
pub(crate) const TRADER_FILES: runtime::TraderFiles = (SCRATCH, resolve);

#[cfg(not(test))]
pub(crate) const SCRATCH: Option<fn(&str) -> PathBuf> = None;
#[cfg(test)]
pub(crate) const SCRATCH: Option<fn(&str) -> PathBuf> = Some(scratch);
#[cfg(test)]
fn scratch(file: &str) -> PathBuf {
    use quantick_paper::trading_lock::store::{DAY_FILE, RULES_FILE};
    match file {
        quantick_paper::state::STATE_FILE | RULES_FILE | DAY_FILE => {
            crate::paper_state::scratch_path()
        }
        quantick_shell_runtime::paper_home::JOURNAL_SCRATCH => crate::scratch::thread_dir(file),
        _ => quantick_stores::home::test_path(file, crate::scratch::thread_dir),
    }
}

pub(crate) fn journal_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
) -> (PathBuf, Option<quantick_paper::home::ImportSummary>) {
    runtime::journal_home(configured, stored, state_path, SCRATCH)
}

#[cfg(not(test))]
pub(crate) fn open_book(layouts: &Path) -> WorkspaceBookStore {
    WorkspaceBookStore::open_beside(layouts)
}
#[cfg(test)]
pub(crate) fn open_book(layouts: &Path) -> WorkspaceBookStore {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = layouts.with_file_name(format!("workspaces-{index}.toml"));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).expect("a scratch folder");
    }
    WorkspaceBookStore::open_at(path)
}
pub(crate) fn consolidate_once() {
    runtime::consolidate_once(SCRATCH.is_some(), COCKPIT_STORES, captured);
}
pub(crate) fn rescue_notice() -> Option<String> {
    runtime::rescue_notice()
}
pub(crate) fn footprint_preset() -> PathBuf {
    runtime::footprint_preset(captured)
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "scenario-harness", test))]
quantick_feed::hooks::declare_hooks![
    "QUANTICK_BUBBLE_ASSETS",
    "QUANTICK_CANDLE_PRESETS",
    "QUANTICK_CHART_LAYERS",
    "QUANTICK_DRAWING_PRESETS",
    "QUANTICK_FOOTPRINT",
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
