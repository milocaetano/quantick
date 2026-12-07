//! The lock's two files: the trader's rules and the lock's own day ledger.
//!
//! The rules ([`RULES_FILE`]) are the trader's: written by hand or by his
//! edit (`trade.lock.set`, the Discipline window), which rewrites the whole
//! file, comments included. The day ([`DAY_FILE`]) is written by the host
//! after every change. Both are written temp file and rename, so a restart
//! resumes the same day and the same rules. Anything unreadable is skipped
//! with a warning: rules fall back to all off, a day to none, which starts
//! the session date afresh under the rules wanted.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{LockDay, LockHandle, LockRules, TradingLock};

/// The trader's rules, beside the other stores in the cockpit home.
pub const RULES_FILE: &str = "trading-lock.toml";
/// The lock's day ledger, beside the rules.
pub const DAY_FILE: &str = "trading-lock-day.toml";
/// Bumped on a breaking change to the day file; another version is skipped.
pub const DAY_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DayFile {
    version: u32,
    day: LockDay,
    /// The rules wanted are an agent's loosening, waiting for the next
    /// session date (`TradingLock::set_rules_by`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    agent_loosening_waits: bool,
}

/// The rules the trader wrote; all off when there is no file or it does
/// not read.
#[must_use]
pub fn load_rules(path: &Path) -> LockRules {
    let Ok(text) = std::fs::read_to_string(path) else {
        return LockRules::default();
    };
    toml::from_str(&text).unwrap_or_else(|error| {
        warn_unreadable(path, &error.to_string());
        LockRules::default()
    })
}

/// The day saved last, if one reads.
#[must_use]
pub fn load_day(path: &Path) -> Option<LockDay> {
    load_file(path).map(|file| file.day)
}

fn load_file(path: &Path) -> Option<DayFile> {
    let text = std::fs::read_to_string(path).ok()?;
    match toml::from_str::<DayFile>(&text) {
        Ok(file) if file.version == DAY_VERSION => Some(file),
        Ok(file) => {
            warn_unreadable(path, &format!("day file version {}", file.version));
            None
        }
        Err(error) => {
            warn_unreadable(path, &error.to_string());
            None
        }
    }
}

/// Write `day` over the saved one.
pub fn save_day(path: &Path, day: &LockDay) {
    save_file(path, day, false);
}

fn save_file(path: &Path, day: &LockDay, agent_loosening_waits: bool) {
    let file = DayFile {
        version: DAY_VERSION,
        day: day.clone(),
        agent_loosening_waits,
    };
    write(path, &file);
}

/// Write the trader's `rules` over the saved ones.
pub fn save_rules(path: &Path, rules: &LockRules) {
    write(path, rules);
}

/// The host's one lock and the two files it is kept in.
#[derive(Debug)]
pub struct HostedLock {
    /// The lock every tab's account is handed.
    pub handle: LockHandle,
    rules: PathBuf,
    day: PathBuf,
}

impl HostedLock {
    /// The lock as its files left it: the rules wanted and the day saved.
    #[must_use]
    pub fn open(rules: PathBuf, day: PathBuf) -> Self {
        let file = load_file(&day);
        let wait = file.as_ref().is_some_and(|file| file.agent_loosening_waits);
        let mut lock = TradingLock::new(load_rules(&rules), file.map(|file| file.day));
        lock.wait = wait;
        Self {
            handle: LockHandle::new(lock),
            rules,
            day,
        }
    }

    /// Save what changed since the last save: the day, the rules.
    pub fn save(&self) {
        if let Some(day) = self.handle.take_changed() {
            save_file(&self.day, &day, self.handle.0.borrow().wait);
        }
        if let Some(rules) = self.handle.take_rules_changed() {
            save_rules(&self.rules, &rules);
        }
    }
}

/// Write `value` to `path` durably; a failure is logged and leaves the saved
/// file as it was.
fn write<T: Serialize>(path: &Path, value: &T) {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return;
    }
    let written = toml::to_string_pretty(value)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            quantick_workspace::durable_file::replace(path, text).map_err(|error| error.to_string())
        });
    if let Err(error) = written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TRADING_LOCK_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "not_saved",
            "could not save a trading lock file"
        );
    }
}

fn warn_unreadable(path: &Path, error: &str) {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "TRADING_LOCK_UNREADABLE",
        path = %path.display(),
        %error,
        action = "skipped",
        "a trading lock file is unreadable"
    );
}
