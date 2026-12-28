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

#[cfg(test)]
mod test_registry;

#[cfg(test)]
mod bundle_tests;

#[cfg(test)]
mod bundle_recovery_tests;
