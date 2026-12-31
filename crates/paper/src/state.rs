//! The paper-trading sidecar: in-app choices that must survive a restart.
//!
//! The config holds the shipped base and env vars the per-run overrides; this
//! sidecar records in-app changes without rewriting the user's commented `quantick.toml`.
//! A versioned TOML (override with `QUANTICK_PAPER_STATE`), read at startup and written
//! by temp-file-and-rename; anything unreadable is ignored entirely. A file a newer
//! build wrote is never written over.

use crate::error::PaperError;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// The paper-trading settings sidecar in the durable cockpit home.
pub const STATE_FILE: &str = "paper-state.toml";
/// The trader's instrument catalog, applied over the shipped catalog.
pub const INSTRUMENTS_FILE: &str = "instruments.toml";

/// Bumped on breaking layout changes; unknown versions are ignored.
/// Adding an optional field is not breaking — absent keys stay `None`.
pub const FORMAT_VERSION: u32 = 1;

/// Everything the sidecar remembers. Every field is optional: `None`
/// always means "never touched in-app", so defaults stay the resolver's
/// business, not this file's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperState {
    /// The folder the user picked for the trade journal, when they did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trades_dir: Option<String>,
    /// Cmd trading on/off; `None` has never been toggled (default on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd_trading_enabled: Option<bool>,
    /// Modifier token (`shift`/`ctrl`/`alt`) for the buy gesture; an
    /// unknown token falls back to the default at read time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd_buy_modifier: Option<String>,
    /// See [`Self::cmd_buy_modifier`]; the sell side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd_sell_modifier: Option<String>,
    /// How the risk per trade is expressed: `off`, `amount` or `percent`.
    /// An unknown token falls back to the default at read time.
    ///
    /// "Risk per trade", never a bare "risk": a position ceiling may join it later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_per_trade_basis: Option<String>,
    /// The fixed amount one trade may lose, as a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_per_trade_amount: Option<String>,
    /// The currency that amount was entered in. Stored beside it so the
    /// number cannot come to mean different money on a different tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_per_trade_currency: Option<String>,
    /// The percentage of the declared capital one trade may lose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_per_trade_percent: Option<String>,
    /// Retired: whether an entry over the risk per trade was refused. Still
    /// read so an older file loads, and turned into the trading lock's mode
    /// once ([`crate::trading_lock::store::HostedLock::adopt_retired_risk_lock`]);
    /// never written again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_per_trade_lock: Option<bool>,
    /// Which figure P&L readouts lead with (`money`, `points_per_contract`
    /// or `points_times_qty`); `None` defers to the instrument catalog's
    /// default, and an unknown token reads the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pnl_primary: Option<String>,
    /// The currency code the report's Merge all last read in; `None` until
    /// one is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_merge_currency: Option<String>,
    /// Which named exit strategy the ticket is set to; an unknown name selects nothing.
    ///
    /// Declared before `order_strategies` on purpose: TOML wants a table's scalars
    /// before its tables. Keep new scalar fields above this line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_order_strategy: Option<String>,
    /// Whether the exit selector says None. Absent: a named plan, else the
    /// typed offsets. Kept in the plans' own file, never in this one.
    #[serde(skip)]
    pub exit_plan_none: Option<bool>,
    /// The plans' own file exists and could not be read. Never written.
    #[serde(skip)]
    pub plans_unread: bool,
    /// How far one wheel notch walks the aim's ruler, in points, per
    /// instrument.
    ///
    /// Keyed by the bare symbol: the step describes the instrument, not who streams it.
    /// A `BTreeMap` so the file writes in the same order every time.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ruler_steps: std::collections::BTreeMap<String, String>,
    /// The practice capital, one amount per currency code.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub paper_capital: std::collections::BTreeMap<String, String>,
    /// What one point of each instrument is worth, keyed by the bare symbol.
    ///
    /// Declared by the trader: a wrong point value is a wrong position size, invisible
    /// until it fills, so nothing derives it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub instrument_money:
        std::collections::BTreeMap<String, crate::risk_sizing::InstrumentMoneyRecord>,
    /// The named exit strategies the trader built, in their own order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_strategies: Option<Vec<crate::order_strategies::OrderStrategy>>,
    /// Which entry kind the aim places (`auto`/`limit`/`stop`); an unknown
    /// token falls back to the default at read time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cmd_entry_kind: Option<String>,
    /// How the trading lock's price-axis marks are drawn; `None` has never
    /// been changed and draws the shipped look.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_mark: Option<crate::trading_lock::MarkDisplay>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PaperStateFile {
    version: u32,
    #[serde(flatten)]
    state: PaperState,
}

/// Parse a paper-state file, reporting why it is not one.
///
/// This store shares the durable home with the cockpit but never travels in a
/// workspace bundle: a simulated account is a result, not a screen arrangement.
pub fn validate(text: &str) -> Result<(), PaperError> {
    let file: PaperStateFile = toml::from_str(text).map_err(PaperError::unreadable)?;
    if file.version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(PaperError::unreadable(format!(
            "paper-state format version {} (this build reads {FORMAT_VERSION})",
            file.version
        )))
    }
}

/// The stored state; default (all `None`) when the file is missing,
/// unreadable or from an unknown version. A blank `trades_dir` is no
/// choice.
#[must_use]
pub fn load(path: &Path) -> PaperState {
    let Ok(text) = std::fs::read_to_string(path) else {
        return PaperState::default();
    };
    match toml::from_str::<PaperStateFile>(&text) {
        Ok(file) if file.version == FORMAT_VERSION => {
            let mut state = file.state;
            state.trades_dir = state.trades_dir.filter(|dir| !dir.trim().is_empty());
            state
        }
        Ok(file) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_STATE_VERSION",
                path = %path.display(),
                version = file.version,
                action = "keeping_defaults",
                "paper state file is from an unknown version"
            );
            PaperState::default()
        }
        Err(error) => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "PAPER_STATE_UNREADABLE",
                path = %path.display(),
                %error,
                action = "keeping_defaults",
                "paper state file is unreadable"
            );
            PaperState::default()
        }
    }
}

/// Whether the file at `path` names a format version newer than this build's,
/// whatever else it holds.
fn newer_on_disk(path: &Path) -> bool {
    #[derive(Deserialize)]
    struct Stamp {
        version: u32,
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<Stamp>(&text).ok())
        .is_some_and(|stamp| stamp.version > FORMAT_VERSION)
}

/// Write the whole state back, unless a newer build wrote the file there.
/// Callers read-modify-write, so one changed choice never erases another.
pub fn save(path: &Path, state: &PaperState) {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return;
    }
    if newer_on_disk(path) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_STATE_NEWER_KEPT",
            path = %path.display(),
            action = "choice_not_saved",
            "a newer quantick wrote the paper state file, so it is not overwritten"
        );
        return;
    }
    let file = PaperStateFile {
        version: FORMAT_VERSION,
        state: state.clone(),
    };
    let Ok(text) = toml::to_string_pretty(&file) else {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_STATE_WRITE_FAILED",
            action = "choice_not_saved",
            "could not serialize the paper state"
        );
        return;
    };
    if let Err(error) = quantick_workspace::durable_file::replace(path, text) {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "PAPER_STATE_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "choice_not_saved",
            "could not save the paper state"
        );
    }
}

/// Forget the picked folder, keeping every other choice — the
/// consolidation's closing step: once the legacy pick's files are copied
/// into the documents home, the resolver's own default *is* the home.
pub fn clear_trades_dir(path: &Path) {
    let mut state = load(path);
    state.trades_dir = None;
    save(path, &state);
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;
