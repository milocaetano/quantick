//! The lock's files: the trader's rules, the lock's own day ledger, and the
//! small ones beside them.
//!
//! The rules ([`RULES_FILE`]) are the trader's: written by hand or by his
//! edit (`trade.lock.set`, the Discipline window), which rewrites the whole
//! file, comments included. The day ([`DAY_FILE`]) is written by the host
//! after every change. Both are written temp file and rename, so a restart
//! resumes the same day and the same rules. Anything unreadable is skipped
//! with a warning: a day falls back to none, which starts the session date
//! afresh under the rules wanted; rules fall back to all off, and the lock
//! says so ([`super::LockRulesState::Unreadable`]). Every load and save of
//! the rules that reads keeps a copy beside them ([`LAST_GOOD_FILE`]) to
//! restore from, and the first save over a file that did not read keeps it
//! aside first, stamped with the time the host told
//! (`trading-lock.unreadable-<ms>.toml`). An agent's loosening
//! waiting for the next session date is marked beside them ([`WAIT_FILE`]),
//! for its date only, so a restart that day adopts nothing; a file of its
//! own, so a build that predates it still reads the day. So are the contract
//! ledgers folded into their family's ([`FOLDED_FILE`]), written after the
//! day: stopped between the two, the next launch counts a loss again, never
//! not at all, and a gain once.

use crate::error::PaperError;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{LockDay, LockHandle, LockMode, LockRules, RouteDay, TradingLock};

/// The trader's rules, beside the other stores in the cockpit home.
pub const RULES_FILE: &str = "trading-lock.toml";
/// The last rules that read, beside them, to restore while they do not
/// ([`beside`] names it for rules kept elsewhere).
pub const LAST_GOOD_FILE: &str = "trading-lock.last-good.toml";
/// The lock's day ledger, beside the rules.
pub const DAY_FILE: &str = "trading-lock-day.toml";
/// Present while an agent's loosening waits, naming the date it waits out.
pub const WAIT_FILE: &str = "trading-lock-wait.toml";
/// What `super::family` folded today, so a restart folds it once.
pub const FOLDED_FILE: &str = "trading-lock-folded.toml";
/// The MetaTrader execution bridge's kill-switch latch, beside the rules
/// unless `[broker.metatrader] halt_file` names another. The bridge writes
/// and removes it; nothing here reads it.
pub const HALT_FILE: &str = "kill-switch.halt";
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

/// The contract ledgers folded into a family's on a session date.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FoldedFile {
    session_date: String,
    ledgers: BTreeMap<String, BTreeMap<String, RouteDay>>,
}

/// The rules the trader wrote; all off when there is no file or it does
/// not read.
#[must_use]
pub fn load_rules(path: &Path) -> LockRules {
    read_rules(path).ok().flatten().unwrap_or_default().0
}

/// The rules at `path` and the text they read from; `None` without a file.
///
/// # Errors
///
/// Why a file that is there does not read, on one line.
pub fn read_rules(path: &Path) -> Result<Option<(LockRules, String)>, PaperError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(PaperError::io(error)),
    };
    match toml::from_str(&text) {
        Ok(rules) => Ok(Some((rules, text))),
        Err(error) => Err(PaperError::unreadable(one_line(&error.to_string()))),
    }
}

/// A parse error's first and last lines: where, and what.
fn one_line(error: &str) -> String {
    let mut lines = error.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    match lines.next_back() {
        Some(last) if last != first => format!("{first}: {last}"),
        _ => first.to_owned(),
    }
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

/// Write `day` over the saved one: whether it was.
pub fn save_day(path: &Path, day: &LockDay) -> bool {
    let file = DayFile {
        version: DAY_VERSION,
        day: day.clone(),
    };
    write(path, &file).is_some()
}

/// Write the trader's `rules` over the saved ones, and their copy beside
/// them once they are written: whether they were.
pub fn save_rules(path: &Path, rules: &LockRules) -> bool {
    let text = write(path, rules);
    if let Some(text) = &text {
        write_text(&beside(path, "last-good"), text);
    }
    text.is_some()
}

/// The host's one lock and the two files it is kept in.
#[derive(Debug)]
pub struct HostedLock {
    /// The lock every tab's account is handed.
    pub handle: LockHandle,
    rules: PathBuf,
    day: PathBuf,
    wait: PathBuf,
    folded: PathBuf,
    /// Why the rules file did not read, while it is still there: kept
    /// aside before a save replaces it.
    unreadable: RefCell<Option<String>>,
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
        let folded = day.with_file_name(FOLDED_FILE);
        let ledgers = std::fs::read_to_string(&folded)
            .ok()
            .and_then(|text| {
                toml::from_str::<FoldedFile>(&text)
                    .map_err(|error| warn_unreadable(&folded, &error.to_string()))
                    .ok()
            })
            .filter(|file| {
                saved
                    .as_ref()
                    .is_some_and(|day| day.session_date == file.session_date)
            })
            .map(|file| file.ledgers);
        let last_good = beside(&rules, "last-good");
        let mut unreadable = None;
        let mut lock = match read_rules(&rules) {
            Ok(read) => {
                let (wanted, text) = read.unzip();
                if let Some(text) = text
                    && std::fs::read_to_string(&last_good).ok() != Some(text.clone())
                {
                    write_text(&last_good, &text);
                }
                TradingLock::new(wanted.unwrap_or_default(), saved)
            }
            Err(reason) => {
                warn_unreadable(&rules, &reason.to_string());
                let mut lock = TradingLock::new(LockRules::default(), saved);
                let copy = read_rules(&last_good)
                    .ok()
                    .flatten()
                    .map(|(rules, _)| rules);
                lock.unreadable(rules.display().to_string(), reason.to_string(), copy);
                unreadable = Some(reason.to_string());
                lock
            }
        };
        lock.wait = waits;
        lock.folded = ledgers.unwrap_or_default();
        let unreadable = RefCell::new(unreadable);
        Self {
            handle: LockHandle::new(lock),
            rules,
            day,
            wait,
            folded,
            unreadable,
        }
    }

    /// Save what changed since the last save: the day, the rules.
    pub fn save(&self) {
        if let Some(day) = self.handle.take_changed() {
            if save_day(&self.day, &day) {
                self.save_folded(&day.session_date);
            }
            if self.handle.0.borrow().wait {
                let session_date = day.session_date;
                write(&self.wait, &WaitFile { session_date });
            } else if self.wait.exists() {
                let _ = std::fs::remove_file(&self.wait);
            }
        }
        let Some(rules) = self.handle.take_rules_changed() else {
            return;
        };
        let broken = self.unreadable.borrow().clone();
        if let Some(why) = broken {
            let failed = match self.keep_unreadable_aside() {
                Err(error) => {
                    not_kept_aside(&self.rules, &error.to_string());
                    Some(format!(
                        "it could not be kept aside to be replaced: {error}"
                    ))
                }
                Ok(()) => (!save_rules(&self.rules, &rules))
                    .then(|| "the rules could not be written over it".to_owned()),
            };
            if let Some(failed) = failed {
                let path = self.rules.display().to_string();
                let reason = format!("{why}; {failed}");
                self.handle.0.borrow_mut().unreadable_still(path, reason);
                return;
            }
            *self.unreadable.borrow_mut() = None;
        } else {
            save_rules(&self.rules, &rules);
        }
    }

    /// Save what was folded today, or drop an earlier date's file.
    fn save_folded(&self, session_date: &str) {
        let ledgers = self.handle.0.borrow().folded.clone();
        if !ledgers.is_empty() {
            let session_date = session_date.to_owned();
            let file = FoldedFile {
                session_date,
                ledgers,
            };
            write(&self.folded, &file);
        } else if self.folded.exists() {
            let _ = std::fs::remove_file(&self.folded);
        }
    }

    /// Read a sidecar's retired risk-per-trade switch, `refused`, into this
    /// lock's mode once: while no rules file exists yet, a switch the trader
    /// took down becomes warn mode, saved at once so it is never read again.
    /// A rules file already written wins, whatever its mode says.
    pub fn adopt_retired_risk_lock(&self, refused: Option<bool>) {
        if refused != Some(false) || self.rules.exists() {
            return;
        }
        let mut rules = self.handle.report().wanted().clone();
        rules.mode = LockMode::Warn;
        if self.handle.set_rules(rules).is_ok() {
            self.save();
        }
    }

    /// Copy the rules file that did not read aside, stamped with the time
    /// the host told and never over a copy kept before; an error while it
    /// could not be, so it is not replaced.
    fn keep_unreadable_aside(&self) -> Result<(), PaperError> {
        let bytes = match std::fs::read(&self.rules) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(PaperError::io(error)),
        };
        let now_ms = self.handle.0.borrow().now_ms;
        let mut aside = beside(&self.rules, &format!("unreadable-{now_ms}"));
        let mut again = 1_u32;
        while aside.exists() {
            aside = beside(&self.rules, &format!("unreadable-{now_ms}-{again}"));
            again += 1;
        }
        quantick_workspace::write_refusal::guard_write(&aside).map_err(PaperError::io)?;
        quantick_workspace::durable_file::replace(&aside, bytes).map_err(PaperError::io)
    }
}

/// The file beside the rules at `rules` that `tag` names:
/// `trading-lock.<tag>.toml` beside `trading-lock.toml`.
#[must_use]
pub fn beside(rules: &Path, tag: &str) -> PathBuf {
    let stem = rules.file_stem().unwrap_or_default().to_string_lossy();
    rules.with_file_name(format!("{stem}.{tag}.toml"))
}

fn not_kept_aside(path: &Path, error: &str) {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "TRADING_LOCK_UNREADABLE_NOT_KEPT",
        path = %path.display(),
        %error,
        action = "rules_not_saved",
        "could not keep the unreadable trading lock rules aside, so they were not replaced"
    );
}

/// Write `value` to `path` durably, answering the text written; a failure
/// is logged and leaves the saved file as it was.
fn write<T: Serialize>(path: &Path, value: &T) -> Option<String> {
    let text =
        toml::to_string_pretty(value).map_err(|error| warn_not_saved(path, &error.to_string()));
    let text = text.ok()?;
    write_text(path, &text).then_some(text)
}

/// Write `text` to `path` durably; `false`, logged, when it was not.
fn write_text(path: &Path, text: &str) -> bool {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return false;
    }
    let written = quantick_workspace::durable_file::replace(path, text);
    if let Err(error) = &written {
        warn_not_saved(path, &error.to_string());
    }
    written.is_ok()
}

fn warn_not_saved(path: &Path, error: &str) {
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
