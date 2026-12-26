//! The lock's two files: the trader's rules and the lock's own day ledger.
//!
//! The rules ([`RULES_FILE`]) are the trader's: written by hand or by his
//! edit (`trade.lock.set`, the Discipline window), which rewrites the whole
//! file, comments included. The day ([`DAY_FILE`]) is written by the host
//! after every change. Both are written temp file and rename, so a restart
//! resumes the same day and the same rules. Anything unreadable is skipped
//! with a warning: a day falls back to none, which starts the session date
//! afresh under the rules wanted; rules fall back to all off, and the lock
//! says so ([`super::LockRulesState::Unreadable`]). A number too large to
//! compute with reads as the shipped one, with a warning. Every load and save of
//! the rules that reads keeps a copy beside them ([`LAST_GOOD_FILE`]) to
//! restore from. A write the disk refuses leaves the lock as it stands and
//! is said ([`super::NotSaved`]) until a later one lands. The first save
//! over a file that did not read keeps it aside first, stamped with the time
//! the host told (`trading-lock.unreadable-<ms>.toml`). An agent's loosening
//! waiting for the next session date is marked beside them ([`WAIT_FILE`]),
//! for its date only, so a restart that day adopts nothing; a file of its
//! own, so a build that predates it still reads the day.

use crate::error::PaperError;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{LockDay, LockHandle, LockMode, LockRules, TradingLock};

/// The trader's rules, beside the other stores in the cockpit home.
pub const RULES_FILE: &str = "trading-lock.toml";
/// The last rules that read, beside them, to restore while they do not
/// ([`beside`] names it for rules kept elsewhere).
pub const LAST_GOOD_FILE: &str = "trading-lock.last-good.toml";
/// The lock's day ledger, beside the rules.
pub const DAY_FILE: &str = "trading-lock-day.toml";
/// Present while an agent's loosening waits, naming the date it waits out.
pub const WAIT_FILE: &str = "trading-lock-wait.toml";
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
        Ok(rules) => Ok(Some((computable(path, rules), text))),
        Err(error) => Err(PaperError::unreadable(one_line(&error.to_string()))),
    }
}

/// `rules` as read from `path`, the shipped number in the place of each the
/// lock cannot compute with; every other rule stands as written.
fn computable(path: &Path, mut rules: LockRules) -> LockRules {
    if rules.replace_too_large() {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "TRADING_LOCK_NUMBER_TOO_LARGE",
            path = %path.display(),
            action = "shipped_number_used",
            "a trading lock file holds a number too large to compute with"
        );
    }
    rules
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
        Ok(mut file) if file.version == DAY_VERSION => {
            file.day.rules = computable(path, file.day.rules);
            Some(file.day)
        }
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
///
/// # Errors
///
/// The file, and why it was not written; the saved one stands.
pub fn save_day(path: &Path, day: &LockDay) -> Result<(), PaperError> {
    let file = DayFile {
        version: DAY_VERSION,
        day: day.clone(),
    };
    write(path, &file).map(drop)
}

/// Write the trader's `rules` over the saved ones, and their copy beside
/// them once they are written.
///
/// # Errors
///
/// The file, and why it was not written; the saved one stands.
pub fn save_rules(path: &Path, rules: &LockRules) -> Result<(), PaperError> {
    let text = write(path, rules)?;
    // The copy is only for a file that breaks later; a failure is logged.
    let _ = write_text(&beside(path, "last-good"), &text);
    Ok(())
}

/// The host's one lock and the two files it is kept in.
#[derive(Debug)]
pub struct HostedLock {
    /// The lock every tab's account is handed.
    pub handle: LockHandle,
    rules: PathBuf,
    day: PathBuf,
    wait: PathBuf,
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
        let last_good = beside(&rules, "last-good");
        let mut unreadable = None;
        let mut lock = match read_rules(&rules) {
            Ok(read) => {
                let (wanted, text) = read.unzip();
                if let Some(text) = text
                    && std::fs::read_to_string(&last_good).ok() != Some(text.clone())
                {
                    let _ = write_text(&last_good, &text);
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
        let unreadable = RefCell::new(unreadable);
        Self {
            handle: LockHandle::new(lock),
            rules,
            day,
            wait,
            unreadable,
        }
    }

    /// Save what changed since the last save: the day, the rules; with
    /// either, what the disk refused before. Nothing changed writes nothing,
    /// so a disk that keeps refusing is not asked every frame.
    pub fn save(&self) {
        self.handle.0.borrow_mut().retry_with_changes();
        if let Some(day) = self.handle.take_changed() {
            let mut saved = save_day(&self.day, &day);
            if self.handle.0.borrow().wait {
                let session_date = day.session_date;
                saved = saved.and(write(&self.wait, &WaitFile { session_date }).map(drop));
            } else if self.wait.exists() {
                let _ = std::fs::remove_file(&self.wait);
            }
            self.handle.0.borrow_mut().not_saved.day = refusal(saved);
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
                Ok(()) => save_rules(&self.rules, &rules)
                    .err()
                    .map(|_| "the rules could not be written over it".to_owned()),
            };
            if let Some(failed) = failed {
                let path = self.rules.display().to_string();
                let reason = format!("{why}; {failed}");
                self.handle.0.borrow_mut().unreadable_still(path, reason);
                return;
            }
            *self.unreadable.borrow_mut() = None;
        } else {
            let saved = save_rules(&self.rules, &rules);
            self.handle.0.borrow_mut().not_saved.rules = refusal(saved);
        }
    }

    /// [`Self::save`] as the app closes: what the disk refused before is
    /// tried once more, changed since or not.
    pub fn save_at_exit(&self) {
        self.handle.0.borrow_mut().retry_not_saved();
        self.save();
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

/// Why a write did not land, as the lock keeps it.
fn refusal(saved: Result<(), PaperError>) -> Option<String> {
    saved.err().map(|error| error.to_string())
}

/// Write `value` to `path` durably, answering the text written; a failure
/// is logged and leaves the saved file as it was.
fn write<T: Serialize>(path: &Path, value: &T) -> Result<String, PaperError> {
    let text = toml::to_string_pretty(value).map_err(|error| not_saved(path, &error))?;
    write_text(path, &text).map(|()| text)
}

/// [`write`] for `text` itself.
fn write_text(path: &Path, text: &str) -> Result<(), PaperError> {
    quantick_workspace::durable_file::replace(path, text).map_err(|error| not_saved(path, &error))
}

/// Log that `path` was not written for `error`; the file and why.
fn not_saved(path: &Path, error: &dyn std::fmt::Display) -> PaperError {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "TRADING_LOCK_WRITE_FAILED",
        path = %path.display(),
        %error,
        action = "not_saved",
        "could not save a trading lock file"
    );
    PaperError::io(format!("{}: {error}", path.display()))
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
