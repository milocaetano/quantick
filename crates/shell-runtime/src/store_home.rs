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

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// Per-asset bubble settings (look, tape mode, opening scales, flow-pane `candle_aggression`),
    /// written whenever an asset's settings change. **Use a scratchpad file.**
    "QUANTICK_BUBBLE_ASSETS",
    /// `=<toml>`: candle looks. **Always use a scratch file:** otherwise captures read and
    /// overwrite real setups when editing a knob.
    "QUANTICK_CANDLE_PRESETS",
    /// Layer visibility: a `version = 1` TOML with `[layers]` keyed by id (`heatmap`, `bubbles`,
    /// `footprint`, `candle_aggression`, `live_strip`, `depth_gaps`, `grid`,
    /// `last_price`, `crosshair`, `pointer_price`, `pointer_time`, `paper_trading`, `drawings`, …).
    /// Sets canvas chrome without clicks:
    /// `book_status = false` hides the top-right badge. `bubbles = false` with `live_strip = true`
    /// exercises the formerly blank strip. The pointer compass axis switches `pointer_price` /
    /// `pointer_time` default **on**; set them false for bare axes, or right-click each axis
    /// (`QUANTICK_CONTEXT_MENU=axis` / `=time`). `candle_aggression` is not here: it is saved per
    /// asset (`QUANTICK_BUBBLE_ASSETS`). **Use a scratchpad file**: the app writes it whenever a
    /// switch flips.
    "QUANTICK_CHART_LAYERS",
    /// `=<toml>`: the `quantick-drawing-presets.toml` store: the named presets per drawing tool and
    /// the chosen default for new objects. **Use a scratch file.**
    "QUANTICK_DRAWING_PRESETS",
    /// `=<toml>`: the **hand-written footprint preset** the app reads and must never rewrite,
    /// default `config/footprint.toml`. Distinct from `QUANTICK_FOOTPRINT_SETTINGS`, which is where
    /// in-app edits persist: point that one at a scratchpad, and point this one at a fixture when a
    /// capture needs a known ladder configuration rather than whatever the working directory
    /// happens to hold. A malformed file is logged and ignored, never fatal.
    "QUANTICK_FOOTPRINT",
    /// `=<toml>`: footprint settings, where in-app edits persist. **Always use a scratch file:**
    /// otherwise captures read and overwrite real setups when editing a knob.
    "QUANTICK_FOOTPRINT_SETTINGS",
    /// `=<toml>`: footprint presets. **Always use a scratch file:** otherwise captures read and
    /// overwrite real setups when editing a knob.
    "QUANTICK_FOOTPRINT_PRESETS",
    /// `=<toml>`: the `indicator-presets.toml` store: the named input setups saved per indicator.
    /// **Use a scratch file.**
    "QUANTICK_INDICATOR_PRESETS",
    /// `=<toml>`: the `indicators-state.toml` store: the active indicator set, loaded once at
    /// startup. **Use a scratch file.**
    "QUANTICK_INDICATORS_STATE",
    /// `=<toml>`: the trader's `instruments.toml` over the shipped catalog; point at scratch
    "QUANTICK_INSTRUMENTS",
    /// `=<toml>`: the `layouts.toml` store: the layouts and what each holds. It receives every
    /// drawing/FRVP/AVWAP/strategy demo and `QUANTICK_LAYOUT_TAB` edit after a second. Set, it also
    /// moves `alerts.toml`, the workspace list and, unless `QUANTICK_MARKET_SETTINGS` names its own
    /// file, `market-settings.toml` beside its file. **Use a scratch file.**
    "QUANTICK_LAYOUTS",
    /// `=<toml>`: the store that holds the drawings per market; left unset, a run with
    /// `QUANTICK_LAYOUTS` keeps it beside that file, so a migration on a copy never reaches the
    /// home. **Use a scratch file.**
    "QUANTICK_MARKET_SETTINGS",
    /// `=<toml>`: the paper sidecar: the picked journal folder and the cmd-trading settings.
    /// **Point at a scratchpad file** — an unhooked run reads and rewrites the trader's real
    /// `paper-state.toml`, and startup consolidation may clear their stored folder pick.
    "QUANTICK_PAPER_STATE",
    /// `=<path>`: relocates the strategy bank (`quantick-strategies.toml`), so a validation run
    /// seeds or inspects presets without touching the trader's own bank
    "QUANTICK_STRATEGY_PRESETS",
    /// `=<toml>`: the `quantick-symbols.toml` store: the instruments added from the UI, read once
    /// at startup. **Use a scratch file.**
    "QUANTICK_SYMBOLS",
    /// `=<toml>`: the trading lock's rules. **Point it at a scratchpad file**: an unhooked run
    /// counts its closes into the trader's real day.
    "QUANTICK_TRADING_LOCK",
    /// `=<toml>`: the trading lock's day ledger. **Point it at a scratchpad file**: an unhooked run
    /// counts its closes into the trader's real day.
    "QUANTICK_TRADING_LOCK_DAY",
    /// `=<toml>`: the saved workspace — the tab strip, each tab's layout/split/focus/bar specs, the
    /// dock, the rail, the timezone, the window size. **Always point this at a scratchpad file.**
    /// Without it a validation run reads the user's real `ui-state.toml` and overwrites it: the run
    /// both inherits yesterday's cockpit and destroys it. Not only on exit — the standing choices
    /// in this file are written the moment they are made, so a single click on a rail star or on a
    /// replay folder is already a write, autosave off or not. Point it at a path that does not
    /// exist to force the configured default; write one by hand to open on an exact arrangement.
    /// One of the cockpit stores, which live in `Documents/Quantick/` (`quantick_stores::home`), so a
    /// run without `QUANTICK_DATA_DIR` **reads and rewrites the trader's real cockpit**. Each store
    /// has a hook naming one file for seeding, declared in this list. Overridden stores skip
    /// startup rescue; scratch files never copy into the home. A default build that sees one saves
    /// nothing (DS7).
    "QUANTICK_UI_STATE"
];

#[cfg(test)]
#[path = "store_home_tests.rs"]
mod tests;
