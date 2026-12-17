//! Platform and captured environment inputs for the headless cockpit home.
//! The policy is `quantick_stores::home` and `quantick_ui_model::store_home`;
//! this injects the documents shelf, the captured hooks, the operator's theme
//! and a test build's scratch.
use quantick_shell_runtime::operator_home::operator_paths;
use quantick_shell_runtime::workspace_bundle::CockpitHome;
use quantick_stores::home::CockpitStore;
use quantick_stores::workspaces::WorkspaceBookStore;
use quantick_ui_model::store_home::{StoreHome, cockpit_stores, store_path};
use std::path::{Path, PathBuf};

static HOME: StoreHome = StoreHome::new();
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
        crate::hooks::captured::var(name).map(Into::into)
    }
    #[cfg(not(any(feature = "scenario-harness", test)))]
    {
        let _ = name;
        None
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    HOME.home(quantick_shell_runtime::paper_home::shelf_dir)
}
pub(crate) fn resolve(file: &str) -> PathBuf {
    HOME.resolve(
        file,
        quantick_shell_runtime::paper_home::shelf_dir,
        captured,
    )
}
/// Where a cockpit store's `file` lives this run: the home and the captured
/// environment, or the injected [`SCRATCH`] with nothing captured. The
/// operator's theme still wins for the appearance file, in every build.
pub(crate) fn path(file: &str) -> PathBuf {
    let theme = (file == quantick_stores::appearance::THEME_FILE)
        .then(|| operator_paths().theme.clone())
        .flatten()
        .map(PathBuf::from);
    match SCRATCH {
        Some(scratch) => store_path(file, &scratch, &|_| None, theme),
        None => store_path(file, &resolve, &captured, theme),
    }
}
/// The scratch a build swaps in for every trader path the window resolves
/// (stores, deals, journal, lock), asked by name. A shipped build injects
/// none, so it compiles no test path; a test build injects [`scratch`].
#[cfg(not(test))]
pub(crate) const SCRATCH: Option<fn(&str) -> PathBuf> = None;
#[cfg(test)]
pub(crate) const SCRATCH: Option<fn(&str) -> PathBuf> = Some(scratch);
#[cfg(test)]
/// A test's scratch for `file`: per thread and home epoch, except the paper
/// sidecar and the lock (a fresh file per call; see `paper_state`) and the
/// journal home (the thread's own folder, created).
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
/// This run's journal home, resolved by
/// [`quantick_shell_runtime::paper_home::startup_home`] with this build's
/// [`SCRATCH`] and the operator's `QUANTICK_TRADES_DIR` injected.
pub(crate) fn journal_home(
    configured: Option<&str>,
    stored: Option<&str>,
    state_path: &Path,
) -> (PathBuf, Option<quantick_paper::home::ImportSummary>) {
    quantick_shell_runtime::paper_home::startup_home(
        configured,
        stored,
        state_path,
        SCRATCH,
        operator_paths().trades_dir.as_deref(),
    )
}
/// The workspace book beside the layouts file. Under test every app holds a
/// file of its own: the tests of one process share a scratch home, and one
/// test's seeded workspaces must not decide how another test's tabs open.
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
    HOME.consolidate_once(
        SCRATCH.is_some(),
        quantick_shell_runtime::paper_home::shelf_dir,
        COCKPIT_STORES,
        captured,
        || operator_paths().theme.is_some(),
    );
}
pub(crate) fn rescue_notice() -> Option<String> {
    HOME.rescue_notice()
}
/// The launch-time footprint preset: `QUANTICK_FOOTPRINT` (a capture pointing
/// at another preset; scenario harness only), else the tracked file.
pub(crate) fn footprint_preset() -> PathBuf {
    quantick_stores::footprint_config::preset_path(captured("QUANTICK_FOOTPRINT"))
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "scenario-harness", test))]
crate::hooks::declare_hooks![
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
