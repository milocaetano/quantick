//! Cockpit store membership and launch path policy over captured inputs.
//! Environment lookup and the documents-folder query belong to the caller.

use quantick_stores::home::*;
use quantick_workspace::write_refusal::guard_write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The bundle writes these stores in this order. Every member belongs in the
/// durable home, including machine-local appearance and paper account state.
/// `path` is the caller's one resolver, asked with each row's `file`.
pub const fn cockpit_stores(path: fn(&str) -> PathBuf) -> [CockpitStore; 16] {
    [
        CockpitStore {
            key: "alerts",
            file: quantick_stores::alerts::ALERTS_FILE,
            validate: quantick_stores::alerts::validate,
            path,
            in_bundle: quantick_stores::alerts::BUNDLE_ENABLED,
            local_keys: &[],
        },
        CockpitStore {
            key: "appearance",
            file: quantick_stores::appearance::THEME_FILE,
            validate: quantick_stores::appearance::validate,
            path,
            in_bundle: false,
            local_keys: &[],
        },
        CockpitStore {
            key: "ui_state",
            file: quantick_stores::ui_state::UI_STATE_FILE,
            validate: quantick_stores::ui_state::validate,
            path,
            in_bundle: true,
            local_keys: quantick_stores::ui_state::LOCAL_KEYS,
        },
        CockpitStore {
            key: "indicators",
            file: quantick_stores::indicator_state::STATE_FILE,
            validate: quantick_stores::indicator_state::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "layouts",
            file: quantick_stores::layouts::LAYOUTS_FILE,
            validate: quantick_stores::layouts::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "workspaces",
            file: quantick_stores::workspaces::WORKSPACES_FILE,
            validate: quantick_stores::workspaces::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "market_settings",
            file: quantick_stores::market_settings::MARKET_SETTINGS_FILE,
            validate: quantick_stores::market_settings::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "indicator_presets",
            file: quantick_stores::indicator_presets::PRESETS_FILE,
            validate: quantick_stores::indicator_presets::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "bubble_assets",
            file: quantick_stores::bubble_assets::ASSETS_FILE,
            validate: quantick_stores::bubble_assets::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "chart_layers",
            file: quantick_layers::LAYERS_FILE,
            validate: |text| {
                quantick_layers::validate(text)
                    .map_err(|error| quantick_stores::StoreError::Invalid(error.to_string()))
            },
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "drawing_presets",
            file: quantick_drawings::presets::PRESETS_FILE,
            validate: |text| {
                quantick_drawings::presets::validate(text)
                    .map_err(|error| quantick_stores::StoreError::Invalid(error.to_string()))
            },
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "footprint_settings",
            file: quantick_stores::footprint_config::SETTINGS_FILE,
            validate: quantick_stores::footprint_config::validate_settings,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "footprint_presets",
            file: quantick_stores::footprint_presets::PRESETS_FILE,
            validate: quantick_stores::footprint_presets::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "candle_presets",
            file: quantick_stores::candle_presets::PRESETS_FILE,
            validate: quantick_stores::candle_presets::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
        CockpitStore {
            key: "paper_state",
            file: quantick_paper::state::STATE_FILE,
            validate: |text| {
                quantick_paper::state::validate(text)
                    .map_err(|error| quantick_stores::StoreError::Invalid(error.to_string()))
            },
            path,
            in_bundle: false,
            local_keys: &[],
        },
        CockpitStore {
            key: "symbols",
            file: quantick_stores::symbols_file::SYMBOLS_FILE,
            validate: quantick_stores::symbols_file::validate,
            path,
            in_bundle: true,
            local_keys: &[],
        },
    ]
}

/// Where `file` lives this run. `base` answers a plain store (its capture,
/// the home or a test scratch); this adds the rows that follow another file:
/// the operator's theme wins, workspaces sit beside the layouts, and a run
/// that captured only its layouts keeps alerts and market settings beside
/// them, so its migration never writes into the trader's home.
pub fn store_path(
    file: &str,
    base: &dyn Fn(&str) -> PathBuf,
    lookup: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    theme: Option<PathBuf>,
) -> PathBuf {
    use quantick_stores::{alerts, appearance, layouts, market_settings, workspaces};
    if file == appearance::THEME_FILE
        && let Some(theme) = theme
    {
        return theme;
    }
    match file {
        workspaces::WORKSPACES_FILE => {
            workspaces::path_beside(&store_path(layouts::LAYOUTS_FILE, base, lookup, None))
        }
        alerts::ALERTS_FILE | market_settings::MARKET_SETTINGS_FILE => {
            let own = file == market_settings::MARKET_SETTINGS_FILE
                && capture_override(file, lookup).is_some();
            match capture_override(layouts::LAYOUTS_FILE, lookup).filter(|_| !own) {
                Some(layouts) => PathBuf::from(layouts).with_file_name(file),
                None => base(file),
            }
        }
        _ => base(file),
    }
}

#[cfg(any(feature = "harness", test))]
const CAPTURE_OVERRIDES: &[(&str, &str)] = &[
    (
        quantick_stores::bubble_assets::ASSETS_FILE,
        "QUANTICK_BUBBLE_ASSETS",
    ),
    (
        quantick_stores::candle_presets::PRESETS_FILE,
        "QUANTICK_CANDLE_PRESETS",
    ),
    (quantick_layers::LAYERS_FILE, "QUANTICK_CHART_LAYERS"),
    (
        quantick_drawings::presets::PRESETS_FILE,
        "QUANTICK_DRAWING_PRESETS",
    ),
    (
        quantick_stores::footprint_config::SETTINGS_FILE,
        "QUANTICK_FOOTPRINT_SETTINGS",
    ),
    (
        quantick_stores::footprint_presets::PRESETS_FILE,
        "QUANTICK_FOOTPRINT_PRESETS",
    ),
    (
        quantick_stores::indicator_presets::PRESETS_FILE,
        "QUANTICK_INDICATOR_PRESETS",
    ),
    (
        quantick_stores::indicator_state::STATE_FILE,
        "QUANTICK_INDICATORS_STATE",
    ),
    (
        quantick_paper::state::INSTRUMENTS_FILE,
        "QUANTICK_INSTRUMENTS",
    ),
    (quantick_stores::layouts::LAYOUTS_FILE, "QUANTICK_LAYOUTS"),
    (
        quantick_stores::market_settings::MARKET_SETTINGS_FILE,
        "QUANTICK_MARKET_SETTINGS",
    ),
    (quantick_paper::state::STATE_FILE, "QUANTICK_PAPER_STATE"),
    (
        quantick_paper::trading_lock::store::RULES_FILE,
        "QUANTICK_TRADING_LOCK",
    ),
    (
        quantick_paper::trading_lock::store::DAY_FILE,
        "QUANTICK_TRADING_LOCK_DAY",
    ),
    (
        quantick_stores::strategy_bank::STRATEGIES_FILE,
        "QUANTICK_STRATEGY_PRESETS",
    ),
    (
        quantick_stores::symbols_file::SYMBOLS_FILE,
        "QUANTICK_SYMBOLS",
    ),
    (
        quantick_stores::ui_state::UI_STATE_FILE,
        "QUANTICK_UI_STATE",
    ),
];

#[cfg(any(feature = "harness", test))]
pub fn capture_override(
    file: &str,
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    CAPTURE_OVERRIDES
        .iter()
        .find(|(store, _)| *store == file)
        .and_then(|(_, env)| lookup(env))
}

#[cfg(not(any(feature = "harness", test)))]
fn capture_override(
    _: &str,
    _: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    None
}

/// Why a run has no durable home; its words open the trader's notice.
#[derive(Debug)]
enum NoHome {
    /// The platform reports no documents folder.
    NoDocuments,
    /// The shelf could not be created.
    Unusable {
        shelf: PathBuf,
        error: std::io::Error,
    },
}

impl std::fmt::Display for NoHome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDocuments => f.write_str("No Documents folder was found"),
            Self::Unusable { shelf, error } => {
                write!(f, "The folder {} cannot be used ({error})", shelf.display())
            }
        }
    }
}

impl std::error::Error for NoHome {}

/// Process-scoped home and rescue notice; a caller supplies the platform shelf.
#[derive(Default)]
pub struct StoreHome {
    /// The home, or why there is none this run.
    home: OnceLock<Result<PathBuf, NoHome>>,
    notice: OnceLock<Option<String>>,
}

impl StoreHome {
    pub const fn new() -> Self {
        Self {
            home: OnceLock::new(),
            notice: OnceLock::new(),
        }
    }

    /// Cache the platform shelf once, including failure to create it.
    pub fn home(&self, shelf: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {
        self.home.get_or_init(|| {
            let shelf = shelf().ok_or(NoHome::NoDocuments)?;
            match std::fs::create_dir_all(&shelf) {
                Ok(()) => Ok(shelf),
                Err(error) => {
                    tracing::warn!(target: "quantick::app", schema_version = 1_u8,
                        event_code = "COCKPIT_HOME_UNAVAILABLE", path = %shelf.display(), %error,
                        action = "keeping_launch_directory",
                        "the documents folder cannot hold the cockpit; falling back to the launch directory");
                    Err(NoHome::Unusable { shelf, error })
                }
            }
        }).as_ref().ok().cloned()
    }

    /// What the trader is told when the home asked for could not be used: why,
    /// and that the stores go to `launch_dir` instead. `None` with a home, and
    /// before one was asked for.
    pub fn fallback_notice(&self, launch_dir: &Path) -> Option<String> {
        let why = self.home.get()?.as_ref().err()?;
        Some(format!(
            "{why}, so your settings and workspaces go to {} instead",
            launch_dir.display()
        ))
    }

    /// A per-run override wins over the shelf, then the launch-relative path.
    pub fn resolve(
        &self,
        file: &str,
        shelf: impl FnOnce() -> Option<PathBuf>,
        lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
    ) -> PathBuf {
        if let Some(explicit) = capture_override(file, lookup) {
            return PathBuf::from(explicit);
        }
        resolve_in(self.home(shelf), file)
    }

    /// Rescue copies missing files only. A completed rescue is marked in the
    /// durable home, so changing the launch directory cannot replace a copy.
    /// Call it before the first store read, so a rescued cockpit is the one read.
    pub fn consolidate_once(
        &self,
        skip: bool,
        shelf: impl FnOnce() -> Option<PathBuf>,
        stores: &[CockpitStore],
        lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
        theme_overridden: impl Fn() -> bool,
    ) -> Option<RescueSummary> {
        // Test launches must never query, copy into or stamp a real home.
        if skip {
            return None;
        }
        let home = self.home(shelf)?;
        guard_write(&home).ok()?;
        let summary = rescue_into(&home, Path::new("."), stores, &|file| {
            capture_override(file, &lookup).is_some()
                || (file == quantick_stores::appearance::THEME_FILE && theme_overridden())
        })?;
        let _ = self.notice.set(rescue_toast(&summary, &home));
        if summary.copied > 0 {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "COCKPIT_HOME_READY",
                copied = summary.copied,
                action = "opened_on_rescued_cockpit",
                "brought the cockpit into its durable home"
            );
        }
        Some(summary)
    }

    pub fn rescue_notice(&self) -> Option<String> {
        self.notice.get().cloned().flatten()
    }
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "harness", test))]
quantick_operability::declare_hooks![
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
mod test_registry;

#[cfg(test)]
mod bundle_tests;

#[cfg(test)]
mod bundle_recovery_tests;
