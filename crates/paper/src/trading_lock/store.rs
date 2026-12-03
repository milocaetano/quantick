//! The lock's two files: the trader's rules and the lock's own day ledger.
//!
//! The rules ([`RULES_FILE`]) are the trader's to write; this build only
//! reads them, so an edit made by hand is never overwritten. The day
//! ([`DAY_FILE`]) is written by the host after every change, temp file and
//! rename, so a restart resumes the same day. Anything unreadable is
//! skipped with a warning: rules fall back to all off, a day to none, which
//! starts the session date afresh under the rules wanted.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{LockDay, LockRules};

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
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return;
    }
    let file = DayFile {
        version: DAY_VERSION,
        day: day.clone(),
    };
    let written = toml::to_string_pretty(&file)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            let temp = path.with_extension("toml.tmp");
            std::fs::write(&temp, text)
                .and_then(|()| std::fs::rename(&temp, path))
                .map_err(|error| {
                    let _ = std::fs::remove_file(&temp);
                    error.to_string()
                })
        });
    if let Err(error) = written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TRADING_LOCK_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "day_not_saved",
            "could not save the trading lock's day"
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
