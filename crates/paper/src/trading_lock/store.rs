//! The lock's files: the trader's rules, and the day.
//!
//! The rules ([`RULES_FILE`]) are the trader's: written by hand or by his
//! edit (`trade.lock.set`, the Discipline window), which rewrites the whole
//! file, comments included. The day ([`DAY_FILE`]) is written by the host
//! after every change. Beside it goes the day's own record ([`RECORD_FILE`],
//! [`crate::kept_day`]), with what the day file has no place for: an older
//! build reads the day file and refuses a field it does not know, so that file
//! never gains one. The day file goes first, so a crash between the two leaves
//! a lock where either build finds it. All are written temp file and rename,
//! so a restart resumes the same day and the same rules. Anything unreadable is
//! skipped with a warning: a day is the other file's, or none until one reads
//! (`unread_day.rs`); rules are the last ones that read, else all off, and the
//! lock says so ([`super::LockRulesState::Unreadable`]). That a lock should be on is
//! kept apart ([`REQUIRED_FILE`], `required.rs`): entries wait while it cannot
//! answer. A number too large to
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
use crate::kept_day::KeptDay;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::required::{MustAnswer, Required};
use super::unread_day::Each;
use super::{
    DayRead, DayRetry, LockDay, LockHandle, LockMode, LockRules, LockRulesState, TradingLock,
};

/// The trader's rules, beside the other stores in the cockpit home.
pub const RULES_FILE: &str = "trading-lock.toml";
/// The last rules that read, beside them, to restore while they do not
/// ([`beside`] names it for rules kept elsewhere).
pub const LAST_GOOD_FILE: &str = "trading-lock.last-good.toml";
/// The lock's day ledger, beside the rules.
pub const DAY_FILE: &str = "trading-lock-day.toml";
/// The day's own record, beside the day file ([`beside`] names it for a day
/// kept elsewhere).
pub const RECORD_FILE: &str = "trading-lock-day.record.toml";
/// That a lock should be on (`required.rs`), beside the rules ([`beside`] names it
/// for rules kept elsewhere); no file while none should.
pub const REQUIRED_FILE: &str = "trading-lock.required.toml";
/// Present while an agent's loosening waits, naming the date it waits out.
pub const WAIT_FILE: &str = "trading-lock-wait.toml";
/// The MetaTrader execution bridge's kill-switch latch, beside the rules
/// unless `[broker.metatrader] halt_file` names another. The bridge writes
/// and removes it; nothing here reads it.
pub const HALT_FILE: &str = "kill-switch.halt";
/// Bumped on a breaking change to the day file; another version is skipped.
pub const DAY_VERSION: u32 = 1;
/// How long after one read of a day that does not read the next is due.
const DAY_RETRY_MS: u64 = 5_000;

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

/// The day saved last; `None` without a file.
///
/// # Errors
///
/// A file that is there is damaged or another version's
/// ([`PaperError::Unreadable`]), or it cannot be opened now
/// ([`PaperError::Io`]).
pub fn read_day(path: &Path) -> Result<Option<LockDay>, PaperError> {
    let Some(text) = read_text(path)? else {
        return Ok(None);
    };
    match toml::from_str::<DayFile>(&text) {
        Ok(mut file) if file.version == DAY_VERSION => {
            file.day.rules = computable(path, file.day.rules);
            Ok(Some(file.day))
        }
        Ok(file) => Err(PaperError::unreadable(format!(
            "day file version {}",
            file.version
        ))),
        Err(error) => Err(PaperError::unreadable(one_line(&error.to_string()))),
    }
}

/// The day's record; `None` without a file.
///
/// # Errors
///
/// As [`read_day`].
pub fn read_record(path: &Path) -> Result<Option<KeptDay>, PaperError> {
    let Some(text) = read_text(path)? else {
        return Ok(None);
    };
    match KeptDay::from_text(&text) {
        Ok(kept) => Ok(Some(kept)),
        Err(error) => Err(PaperError::unreadable(one_line(error.message()))),
    }
}

/// The record of the lock that should be on; `None` without a file.
fn read_required(path: &Path) -> Result<Option<Required>, PaperError> {
    let Some(text) = read_text(path)? else {
        return Ok(None);
    };
    match toml::from_str::<Required>(&text) {
        Ok(record) => Ok(Some(record)),
        Err(error) => Err(PaperError::unreadable(one_line(&error.to_string()))),
    }
}

/// The text of a file; `None` without one.
fn read_text(path: &Path) -> Result<Option<String>, PaperError> {
    use std::io::ErrorKind::{InvalidData, NotFound};
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == NotFound => Ok(None),
        Err(error) if error.kind() == InvalidData => Err(PaperError::unreadable(error)),
        Err(error) => Err(PaperError::io(error)),
    }
}

/// Whether the file at `path` marks an agent's loosening waiting out the
/// date `session_date`.
pub(super) fn waits(path: &Path, session_date: &str) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str::<WaitFile>(&text).ok())
        .is_some_and(|file| session_date == file.session_date)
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

/// The host's one lock and the files it is kept in.
#[derive(Debug)]
pub struct HostedLock {
    /// The lock every tab's account is handed.
    pub handle: LockHandle,
    rules: PathBuf,
    day: PathBuf,
    record: PathBuf,
    required: PathBuf,
    /// The record of the lock that should be on, as written or tried last.
    required_tried: RefCell<Option<Required>>,
    /// Its file does not hold it: the write was refused, or it did not read.
    required_behind: Cell<bool>,
    wait: PathBuf,
    /// The text of rules that read again, until a second read finds the same: a
    /// file being written may read half way.
    rules_text: RefCell<Option<String>>,
    /// Why the rules file did not read, while it is still there: kept
    /// aside before a save replaces it.
    unreadable: RefCell<Option<String>>,
    /// It was kept aside, and only its replacement is still to land.
    kept_aside: Cell<bool>,
    /// The saved day did not read and is still there: kept aside before a
    /// new date's day replaces it.
    day_to_keep: Cell<bool>,
    /// The same of its record.
    record_to_keep: Cell<bool>,
    /// The time told when the day that does not read was last read again.
    day_read_ms: Cell<Option<i64>>,
}

impl HostedLock {
    /// The lock as its files left it: the rules wanted and the day saved.
    #[must_use]
    pub fn open(rules: PathBuf, day: PathBuf) -> Self {
        let record = beside(&day, "record");
        let (saved, day_fault) = or_fault(&day, read_day(&day));
        let (kept, record_fault) = or_fault(&record, read_record(&record));
        let wait = day.with_file_name(WAIT_FILE);
        let last_good = beside(&rules, "last-good");
        let required = beside(&rules, "required");
        let should = read_required(&required);
        if let Err(error) = &should {
            warn_unreadable(&required, &error.to_string());
        }
        let ruled = (should.as_ref()).map_or(true, |record| {
            record.as_ref().is_some_and(|record| record.rules)
        });
        let read = match read_rules(&rules) {
            Ok(None) if ruled => Err(PaperError::unreadable("the file is not there")),
            Ok(Some((_, text))) if ruled && text.trim().is_empty() => {
                Err(PaperError::unreadable("the file is empty"))
            }
            read => read,
        };
        let (mut unreadable, mut waits_for_rules) = (None, false);
        let mut lock = match read {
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
                    .map(|(rules, _)| rules)
                    // One with no rule on is older than a record of one that was.
                    .filter(|copy| copy.any_on() || !ruled);
                // Without a copy or a record nothing says that no rule was on.
                let unknown = ruled || matches!(should, Ok(None));
                waits_for_rules = copy.as_ref().map_or(unknown, LockRules::any_on);
                lock.unreadable(rules.display().to_string(), reason.to_string(), copy);
                unreadable = Some(reason.to_string());
                lock
            }
        };
        let required_tried = RefCell::new(should.as_ref().ok().cloned().flatten());
        let required_behind = Cell::new(should.is_err());
        lock.must = MustAnswer::new(should);
        lock.must.rules = waits_for_rules;
        lock.files.name(&day, &record);
        lock.start(kept, [day_fault.as_ref(), record_fault.as_ref()]);
        lock.rule_saved_day();
        lock.wait = (lock.kept_day()).is_some_and(|day| {
            let date = day.session_date();
            waits(&wait, date) || lock.waits_on_record(date)
        });
        let unreadable = RefCell::new(unreadable);
        Self {
            handle: LockHandle::new(lock),
            rules,
            day,
            record,
            required,
            required_tried,
            required_behind,
            wait,
            rules_text: RefCell::new(None),
            unreadable,
            kept_aside: Cell::new(false),
            day_to_keep: Cell::new(day_fault.is_some()),
            record_to_keep: Cell::new(record_fault.is_some()),
            day_read_ms: Cell::new(None),
        }
    }

    /// The next read of a saved day that does not read, when one is due: at
    /// once, then every few seconds told. The host runs it beside the frame
    /// and hands what it found to [`Self::join_day`].
    pub fn day_to_read(&self) -> Option<DayRetry> {
        let retry = self.day_retry()?;
        let last = self.day_read_ms.get();
        if last.is_some_and(|last| retry.now_ms.abs_diff(last) < DAY_RETRY_MS) {
            return None;
        }
        self.day_read_ms.set(Some(retry.now_ms));
        Some(retry)
    }

    fn day_retry(&self) -> Option<DayRetry> {
        let lock = self.handle.0.borrow();
        let (day, record) = (lock.files.awaits_day(), lock.files.awaits_record());
        let rules = lock.rules_file != LockRulesState::Read;
        (day || record || rules).then(|| DayRetry {
            rules: rules.then(|| self.rules.clone()),
            day: day.then(|| self.day.clone()),
            record: record.then(|| self.record.clone()),
            wait: self.wait.clone(),
            now_ms: lock.now_ms,
        })
    }

    /// Take what a [`DayRetry`] found.
    pub fn join_day(&self, mut read: DayRead) {
        self.rules_read(read.rules.take());
        if let Some(day) = &read.day {
            self.day_to_keep.set(day.unread());
        }
        if let Some(record) = &read.record {
            self.record_to_keep.set(record.unread());
        }
        self.handle.0.borrow_mut().join_day(read);
    }

    /// The rules read again, unless the trader saved others meanwhile: once two
    /// reads agree they are in use, as at a start.
    fn rules_read(&self, read: Option<(LockRules, String)>) {
        let found = read.filter(|(_, text)| {
            !text.trim().is_empty() && self.handle.rules_file() != LockRulesState::Read
        });
        let (rules, text) = found.unzip();
        let same = text.is_some() && *self.rules_text.borrow() == text;
        if let (true, Some(rules), Some(text)) = (same, rules, &text) {
            let _ = write_text(&beside(&self.rules, "last-good"), text);
            *self.unreadable.borrow_mut() = None;
            self.kept_aside.set(false);
            self.handle.0.borrow_mut().rules_back(rules);
        }
        *self.rules_text.borrow_mut() = text;
    }

    /// Save what changed since the last save: the day, the rules; with
    /// either, what the disk refused before. Nothing changed writes nothing,
    /// so a disk that keeps refusing is not asked every frame.
    pub fn save(&self) {
        self.save_all(false);
    }

    fn save_all(&self, at_exit: bool) {
        self.handle.0.borrow_mut().retry_with_changes();
        let stood_later = self.handle.0.borrow_mut().take_stood_later(at_exit);
        let changed = {
            let lock = self.handle.0.borrow();
            lock.changed || lock.rules_changed
        };
        if let Some(day) = self.handle.take_changed() {
            // A day not written here is saved once the file's place is free:
            // that counts as a change.
            let held = {
                let lock = self.handle.0.borrow();
                lock.files.holds_day() || lock.day_is_pending()
            };
            let day_saved = if held { Ok(()) } else { self.replace_day(&day) };
            let record_saved = self.replace_record();
            self.handle.0.borrow_mut().files.missed = Each {
                day: held || day_saved.is_err(),
                record: !matches!(record_saved, Ok(true)),
            };
            let mut saved = day_saved.and(record_saved.map(drop));
            if self.handle.0.borrow().wait {
                let session_date = day.session_date;
                saved = saved.and(write(&self.wait, &WaitFile { session_date }).map(drop));
            } else if !held && self.wait.exists() {
                let _ = std::fs::remove_file(&self.wait);
            }
            self.handle.0.borrow_mut().not_saved.day = refusal(saved);
        } else if stood_later && let Some(why) = refusal(self.replace_record()) {
            self.handle.0.borrow_mut().not_saved.day = Some(why);
        }
        self.save_required(changed);
        let Some(rules) = self.handle.take_rules_changed() else {
            return;
        };
        let mut refused = refusal(self.replace_rules(&rules));
        let mut broken = self.unreadable.borrow_mut();
        match (&mut refused, &*broken) {
            (Some(refused), Some(why)) => {
                refused.push_str(&format!("; the file there does not read: {why}"));
            }
            _ => *broken = None,
        }
        self.handle.0.borrow_mut().not_saved.rules = refused;
    }

    /// Keep that a lock should be on, or that none should. What the disk refused
    /// is tried again once something else `changed`.
    fn save_required(&self, changed: bool) {
        let Ok(record) = self.handle.0.borrow_mut().required() else {
            return;
        };
        let same = *self.required_tried.borrow() == record;
        if same && !(changed && self.required_behind.get()) {
            return;
        }
        let saved = match &record {
            Some(record) => write(&self.required, record).map(drop),
            None => match std::fs::remove_file(&self.required) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(not_saved(&self.required, &error))
                }
                _ => Ok(()),
            },
        };
        *self.required_tried.borrow_mut() = record;
        self.required_behind.set(saved.is_err());
        if let Some(why) = refusal(saved) {
            self.handle.0.borrow_mut().not_saved.day.get_or_insert(why);
        }
    }

    /// Write `day` over the saved one, an earlier date's that never read
    /// kept aside first.
    fn replace_day(&self, day: &LockDay) -> Result<(), PaperError> {
        if self.day_to_keep.get() {
            keep_aside(&self.day, self.handle.0.borrow().now_ms)?;
            self.day_to_keep.set(false);
        }
        save_day(&self.day, day)
    }

    /// Write the day's record over the saved one, as [`Self::replace_day`]
    /// does, unless it waits: whether it was written.
    fn replace_record(&self) -> Result<bool, PaperError> {
        let (text, now_ms) = {
            let lock = self.handle.0.borrow();
            let day = lock.kept_day().filter(|_| !lock.files.holds_record());
            let Some(day) = day else { return Ok(false) };
            let text = day
                .to_text()
                .map_err(|error| not_saved(&self.record, &error))?;
            (text, lock.now_ms)
        };
        if self.record_to_keep.get() {
            keep_aside(&self.record, now_ms)?;
            self.record_to_keep.set(false);
        }
        write_text(&self.record, &text).map(|()| true)
    }

    /// Write `rules` over the saved ones; a file that did not read is kept
    /// aside first, once.
    fn replace_rules(&self, rules: &LockRules) -> Result<(), PaperError> {
        if self.unreadable.borrow().is_some() && !self.kept_aside.get() {
            let now_ms = self.handle.0.borrow().now_ms;
            keep_aside(&self.rules, now_ms)?;
            self.kept_aside.set(true);
        }
        save_rules(&self.rules, rules)
    }

    /// [`Self::save`] as the app closes: what the disk refused before is
    /// tried once more, changed since or not, and so is a day that does not
    /// read.
    pub fn save_at_exit(&self) {
        if let Some(retry) = self.day_retry() {
            self.join_day(retry.read());
        }
        self.handle.0.borrow_mut().retry_not_saved();
        self.save_all(true);
    }

    /// Read a sidecar's retired risk-per-trade switch, `refused`, into this
    /// lock's mode once: while no rules file exists yet, a switch the trader
    /// took down becomes warn mode, saved at once so it is never read again.
    /// A rules file already written wins, whatever its mode says.
    pub fn adopt_retired_risk_lock(&self, refused: Option<bool>) {
        let read = self.handle.rules_file() == LockRulesState::Read;
        if refused != Some(false) || self.rules.exists() || !read {
            return;
        }
        let mut rules = self.handle.report().wanted().clone();
        rules.mode = LockMode::Warn;
        if self.handle.set_rules(rules).is_ok() {
            self.save();
        }
    }
}

/// Copy the file at `path` that did not read aside, stamped with the time
/// the host told and never over a copy kept before; an error while it could
/// not be, so it is not replaced.
pub(super) fn keep_aside(path: &Path, now_ms: i64) -> Result<(), PaperError> {
    let not_kept = |error: &std::io::Error| {
        not_kept_aside(path, &error.to_string());
        PaperError::io(format!(
            "{}: it could not be kept aside to be replaced: {error}",
            path.display()
        ))
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(not_kept(&error)),
    };
    let mut aside = beside(path, &format!("unreadable-{now_ms}"));
    let mut again = 1_u32;
    while aside.exists() {
        aside = beside(path, &format!("unreadable-{now_ms}-{again}"));
        again += 1;
    }
    quantick_workspace::durable_file::replace(&aside, bytes).map_err(|error| not_kept(&error))
}

/// The file beside `path` that `tag` names: `trading-lock.<tag>.toml`
/// beside `trading-lock.toml`.
#[must_use]
pub fn beside(path: &Path, tag: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}.{tag}.toml"))
}

fn not_kept_aside(path: &Path, error: &str) {
    tracing::warn!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "TRADING_LOCK_UNREADABLE_NOT_KEPT",
        path = %path.display(),
        %error,
        action = "not_saved",
        "could not keep an unreadable trading lock file aside, so it was not replaced"
    );
}

/// What a file of the day held, or why it did not read, logged.
fn or_fault<T>(
    path: &Path,
    read: Result<Option<T>, PaperError>,
) -> (Option<T>, Option<PaperError>) {
    match read {
        Ok(value) => (value, None),
        Err(error) => {
            warn_unreadable(path, &error.to_string());
            (None, Some(error))
        }
    }
}

/// Why a write did not land, as the lock keeps it.
fn refusal<T>(saved: Result<T, PaperError>) -> Option<String> {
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
