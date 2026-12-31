//! Platform and captured environment inputs for the headless cockpit home.
//!
//! The policy lives in `quantick_stores::home` and `quantick_ui_model::store_home`;
//! this injects the documents shelf, the captured hooks and the operator's theme,
//! while letting a test build supply its own scratch path function.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use quantick_stores::config::AppConfig;
use quantick_stores::home::CockpitStore;
use quantick_ui_model::store_home::{StoreHome, store_path};

use crate::operator_home::operator_paths;

static HOME: StoreHome = StoreHome::new();

pub fn home() -> Option<PathBuf> {
    HOME.home(crate::paper_home::shelf_dir)
}

/// Take the plugins quantick ships, in `plugins` beside the executable, and
/// those of `home`, into `config` and the feed host. With no usable home the
/// shipped ones still load, their switches and data kept for this run only.
pub fn load_plugins(config: &mut AppConfig, home: Option<PathBuf>) {
    let home = home.or_else(|| {
        let run = std::env::temp_dir().join(format!("quantick-run-{}", std::process::id()));
        // One left by an earlier process of this id is not this run's.
        let _ = std::fs::remove_dir_all(&run);
        Some(run)
    });
    let beside = std::env::current_exe().ok();
    if let Some(beside) = beside.as_deref().and_then(Path::parent) {
        quantick_stores::plugins::set_shipped_root(beside.join("plugins"));
    }
    if let Some(home) = &home {
        quantick_feed::set_plugin_data_home(home.clone());
    }
    quantick_feed::plugin::configure_installed_plugins(
        config.load_installed_plugins_from_home(home),
    );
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
    // A data root reads nothing from the launch directory either.
    HOME.consolidate_once(
        has_scratch || crate::paper_home::data_root().is_some(),
        crate::paper_home::shelf_dir,
        stores,
        captured,
        || operator_paths().theme.is_some(),
    );
}

pub fn rescue_notice() -> Option<String> {
    HOME.rescue_notice()
}

/// Why this run keeps its files in the launch folder, when its home could not
/// be used.
pub fn fallback_notice() -> Option<String> {
    HOME.fallback_notice(&std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// The launch-time footprint preset: `QUANTICK_FOOTPRINT` (a capture pointing
/// at another preset; scenario harness only), else the tracked file.
pub fn footprint_preset(captured: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    quantick_stores::footprint_config::preset_path(captured("QUANTICK_FOOTPRINT"))
}

/// Whether this run writes to a scratch, and where each of the trader's
/// files lives in it: the window's one store path function.
pub type TraderFiles = (bool, fn(&str) -> PathBuf);

/// The paper settings at `path`, after telling the trader when a newer build
/// wrote them; [`quantick_paper::state::save`] never writes over that file.
#[must_use]
pub fn load_paper_state(path: &Path) -> quantick_paper::state::PaperState {
    use quantick_paper::state;
    quantick_stores::versioned_store::keep_if_newer(path, "Paper settings", state::FORMAT_VERSION);
    state::load(path)
}

/// The declared instrument money, the catalog (the shipped `instruments`
/// under the trader's own file) and the stored P&L display an account opens
/// with. A `scratch` run reads only the shipped catalog and fetches no rates:
/// no trader's file may leak in.
pub fn restore_money(
    account: &mut crate::paper_account::PaperAccount,
    state: &quantick_paper::state::PaperState,
    instruments: &str,
    (scratch, path): TraderFiles,
) {
    use quantick_paper::{pnl::PnlSettings, risk_sizing, state::INSTRUMENTS_FILE};
    let account: &mut quantick_paper::PaperAccount = std::borrow::BorrowMut::borrow_mut(account);
    account.set_instrument_money(risk_sizing::book_from_records(&state.instrument_money));
    let trader = (!scratch).then(|| path(INSTRUMENTS_FILE));
    let pnl = PnlSettings::restored(instruments, trader.as_deref(), state);
    if !scratch {
        let rates = quantick_paper::rates::store_path(account.trades_dir());
        quantick_feed::rates::refresh_in_background(rates, pnl.catalog.currencies().pairs());
    }
    account.set_pnl_settings(pnl);
}

/// The trading lock every tab's account answers to, from the trader's rules
/// and the day it saved last.
pub fn open_trading_lock(
    (_, path): TraderFiles,
) -> quantick_paper::trading_lock::store::HostedLock {
    use quantick_paper::trading_lock::store;
    let [rules, day] = [store::RULES_FILE, store::DAY_FILE].map(path);
    store::HostedLock::open(rules, day)
}

#[cfg(test)]
#[path = "store_home_tests.rs"]
mod tests;
