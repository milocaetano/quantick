//! Platform and captured environment inputs for the headless cockpit home.
//! The policy is `quantick_stores::home`, `quantick_ui_model::store_home` and
//! `quantick_shell_runtime::store_home`; this binds the test scratch and hooks.
use quantick_shell_runtime::store_home as runtime;
use quantick_shell_runtime::workspace_bundle::CockpitHome;
use quantick_stores::home::CockpitStore;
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
    #[cfg(any(feature = "harness", test))]
    {
        quantick_feed::hooks::captured::var(name).map(Into::into)
    }
    #[cfg(not(any(feature = "harness", test)))]
    {
        let _ = name;
        None
    }
}

pub(crate) fn home() -> Option<PathBuf> {
    runtime::home()
}
pub(crate) fn path(file: &str) -> PathBuf {
    runtime::path(file, SCRATCH, captured)
}

/// The trader's own files follow [`path`], like every store.
pub(crate) const TRADER_FILES: runtime::TraderFiles = (SCRATCH.is_some(), path);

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
pub(crate) use quantick_shell_runtime::workspace_store::open_live_book as open_book;
#[cfg(test)]
pub(crate) fn open_book(layouts: &Path) -> quantick_stores::workspaces::WorkspaceBookStore {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let index = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = layouts.with_file_name(format!("workspaces-{index}.toml"));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).expect("a scratch folder");
    }
    quantick_stores::workspaces::WorkspaceBookStore::open_at(path)
}
pub(crate) fn consolidate_once() {
    runtime::consolidate_once(SCRATCH.is_some(), COCKPIT_STORES, captured);
}
pub(crate) fn footprint_preset() -> PathBuf {
    runtime::footprint_preset(captured)
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "harness", test))]
quantick_feed::hooks::declare_hooks![
    /// Per-asset bubble settings (look, tape mode, opening scales, flow-pane `candle_aggression`),
    /// written whenever an asset's settings change. **Use a scratchpad file.**
    "QUANTICK_BUBBLE_ASSETS",
    /// `=<toml>`: candle looks. **Always use a scratch file:** otherwise captures read and
    /// overwrite real setups when editing a knob.
    "QUANTICK_CANDLE_PRESETS",
    /// Layer visibility: a `version = 1` TOML with `[layers]` keyed by id (`heatmap`, `bubbles`,
    /// `footprint`, `candle_aggression`, `live_strip`, `flow_legend`, `depth_gaps`, `grid`,
    /// `last_price`, `crosshair`, `pointer_price`, `pointer_time`, `paper_trading`, `drawings`, …).
    /// Sets canvas chrome without clicks: `flow_legend = false` hides the top-left key;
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
    /// One of the cockpit stores, which live in `Documents/Quantick/` (`crate::store_home`), so a
    /// run without `QUANTICK_DATA_DIR` **reads and rewrites the trader's real cockpit**. Each store
    /// has a hook naming one file for seeding, declared in this list. Overridden stores skip
    /// startup rescue; scratch files never copy into the home. A default build that sees one saves
    /// nothing (DS7).
    "QUANTICK_UI_STATE"
];
