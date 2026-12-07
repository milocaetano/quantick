//! The lock's two files: the trader's rules and the lock's own day ledger.
//!
//! The rules ([`RULES_FILE`]) are the trader's: written by hand or by his
//! edit (`trade.lock.set`, the Discipline window), which rewrites the whole
//! file, comments included. The day ([`DAY_FILE`]) is written by the host
//! after every change. Both are written temp file and rename, so a restart
//! resumes the same day and the same rules. Anything unreadable is skipped
//! with a warning: rules fall back to all off, a day to none, which starts
//! the session date afresh under the rules wanted. An agent's loosening
//! waiting for the next session date is marked beside them ([`WAIT_FILE`]),
//! for its date only, so a restart that day adopts nothing; a file of its
//! own, so a build that predates it still reads the day.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{LockDay, LockHandle, LockRules, TradingLock};

/// The trader's rules, beside the other stores in the cockpit home.
pub const RULES_FILE: &str = "trading-lock.toml";
/// The lock's day ledger, beside the rules.
pub const DAY_FILE: &str = "trading-lock-day.toml";
/// Present while an agent's loosening waits, naming the date it waits out.
pub const WAIT_FILE: &str = "trading-lock-wait.toml";
/// Bumped on a breaking change to the day file; another version is skipped.
pub const DAY_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DayFile {
    version: u32,
    day: LockDay,
}

/// The session date an agent's loosening waits out (`TradingLock::wait`).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitFile {
    session_date: String,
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
    let text = std::fs::read_to_string(path).ok()?;
    match toml::from_str::<DayFile>(&text) {
        Ok(file) if file.version == DAY_VERSION => Some(file.day),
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
    let file = DayFile {
        version: DAY_VERSION,
        day: day.clone(),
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
    wait: PathBuf,
}

impl HostedLock {
    /// The lock as its files left it: the rules wanted and the day saved.
    #[must_use]
    pub fn open(rules: PathBuf, day: PathBuf) -> Self {
        let saved = load_day(&day);
        let wait = day.with_file_name(WAIT_FILE);
        let waits = std::fs::read_to_string(&wait)
            .ok()
            .and_then(|text| toml::from_str::<WaitFile>(&text).ok())
            .is_some_and(|file| {
                saved
                    .as_ref()
                    .is_some_and(|day| day.session_date == file.session_date)
            });
        let mut lock = TradingLock::new(load_rules(&rules), saved);
        lock.wait = waits;
        Self {
            handle: LockHandle::new(lock),
            rules,
            day,
            wait,
        }
    }

    /// Save what changed since the last save: the day, the rules.
    pub fn save(&self) {
        if let Some(day) = self.handle.take_changed() {
            save_day(&self.day, &day);
            if self.handle.0.borrow().wait {
                let session_date = day.session_date;
                write(&self.wait, &WaitFile { session_date });
            } else if self.wait.exists() {
                let _ = std::fs::remove_file(&self.wait);
            }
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
