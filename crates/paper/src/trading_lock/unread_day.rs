//! The two files a saved day is read from ([`super::store::DAY_FILE`] and
//! [`super::store::RECORD_FILE`]) when they are missing, do not read, or
//! differ.
//!
//! Contract: a lock either file holds stands. Only one there:
//! it is the day; that is said if it was the record, and nothing is said of a
//! missing record, which an older build never wrote.
//! Both read and differ: the stricter of each answer stands, said
//! ([`super::LockReport::day_disagreement`]). One that does not read is said
//! and never written over while it may still read; if the other gave no day
//! either, losses and locks may be missing
//! ([`super::LockReport::day_unread`]). The host reads it again beside the
//! frame ([`super::store::HostedLock::day_to_read`]) and hands back what it
//! found ([`DayRead`]): a day that reads takes the closes counted meanwhile
//! in order, as if it had read at the start, and joins the one in force. A
//! damaged one is kept aside first and its place is free. From the next
//! session date a file that never read is an earlier day's: nothing waits on
//! it, and it is kept aside too. Whether an order goes while they gave no day is
//! `required.rs`'s to say.

use std::path::{Path, PathBuf};

use quantick_trading::ClosedTrade;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{ClockTime, LockDay, LockRules, Today, TradingLock, store};
use crate::error::PaperError;
use crate::kept_day::KeptDay;

/// What a route's ledger counts.
#[derive(Debug, Clone)]
pub(super) enum Counted {
    Close(ClosedTrade),
    /// Points no round trip carries.
    Points(Decimal),
}

/// Counted while a file did not read: the ledger's key, what, the time and
/// local time of day told then, and the latest local time told before it.
type Since = Vec<(String, Counted, i64, ClockTime, Option<ClockTime>)>;

/// Something true of either of the day's two files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Each {
    pub day: bool,
    pub record: bool,
}

impl Each {
    pub(super) const fn any(self) -> bool {
        self.day || self.record
    }
}

/// One of the day's two files.
#[derive(Debug, Default)]
struct DaySource {
    path: String,
    /// Why it gave no day, until it does or the date moves on.
    fault: Option<String>,
    /// It may still read.
    awaited: bool,
}

/// What the day's two files gave.
#[derive(Debug, Default)]
pub(super) struct DayFiles {
    day: DaySource,
    record: DaySource,
    /// Counted while one is awaited.
    since: Since,
    /// The latest local time told after the last of them, while one is awaited.
    latest: Option<ClockTime>,
    /// The day in force began with what one of them held.
    resumed: bool,
    /// They held different answers.
    differ: bool,
    /// The date of the day the day file gave, today's or an earlier one.
    day_read: Option<String>,
    /// The same of the record.
    record_read: Option<String>,
    /// Which the day in force did not get into when it was saved last.
    pub missed: Each,
    /// The day in force while the record's is a later date's, until the
    /// first date told says which is today's.
    earlier: Option<Today>,
}

impl DayFiles {
    /// The files' names, to be said.
    pub(super) fn name(&mut self, day: &Path, record: &Path) {
        self.day.path = day.display().to_string();
        self.record.path = record.display().to_string();
    }

    pub(super) const fn awaits_day(&self) -> bool {
        self.day.awaited
    }

    /// The day file is not written over while it may still read, nor while
    /// its day may be today's.
    pub(super) const fn holds_day(&self) -> bool {
        self.day.awaited || self.earlier.is_some()
    }

    pub(super) const fn awaits_record(&self) -> bool {
        self.record.awaited
    }

    /// The record is not written over while it may still read; nor started
    /// while the day file may, with nothing but what came since the start.
    pub(super) const fn holds_record(&self) -> bool {
        self.record.awaited || (self.day.awaited && !self.resumed)
    }

    /// Either did not read, so far or for good.
    pub(super) const fn any_unread(&self) -> bool {
        self.day.fault.is_some() || self.record.fault.is_some()
    }

    /// Neither gave a day, not even an earlier one's.
    pub(super) const fn none_read(&self) -> bool {
        self.day_read.is_none() && self.record_read.is_none()
    }

    /// Which gave the day `iso`, or a later one's.
    pub(super) fn gave(&self, iso: &str) -> Each {
        let gave = |read: &Option<String>| read.as_deref().is_some_and(|read| read >= iso);
        Each {
            day: gave(&self.day_read),
            record: gave(&self.record_read),
        }
    }

    pub(super) const fn awaits(&self) -> bool {
        self.day.awaited || self.record.awaited
    }

    /// Keep what is counted while a file is awaited.
    pub(super) fn count(&mut self, key: String, counted: Counted, now_ms: i64, time: ClockTime) {
        if self.awaits() {
            let latest = self.latest.take();
            self.since.push((key, counted, now_ms, time, latest));
        }
    }

    /// The local time told now, kept while a file is awaited: its closes stood
    /// until then too.
    pub(super) fn tell(&mut self, time: ClockTime) {
        if self.awaits() {
            self.latest = self.latest.max(Some(time));
        }
    }

    /// A new session date starts. After one `was_dated` in this run, the
    /// files are an earlier date's. At the first, the day they gave was, and
    /// one still awaited may be this date's.
    pub(super) fn new_date(&mut self, was_dated: bool) {
        for file in [&mut self.day, &mut self.record] {
            file.awaited &= !was_dated;
            if !file.awaited {
                file.fault = None;
            }
        }
        self.since.clear();
        self.latest = None;
        self.resumed = false;
        self.differ = false;
    }

    /// The day file may hold closes the day in force has not: an older build
    /// writes them there alone.
    pub(super) const fn may_miss_closes(&self) -> bool {
        self.day.fault.is_some()
    }

    pub(super) const fn fault(&self) -> bool {
        self.differ || self.any_unread()
    }

    pub(super) fn faults(&self) -> Option<String> {
        let faults = [&self.day.fault, &self.record.fault];
        let faults: Vec<&str> = (faults.into_iter().flatten()).map(String::as_str).collect();
        (!faults.is_empty()).then(|| faults.join("; "))
    }

    /// Either file gave a day to go by. An earlier date's day file does: the
    /// record is written after it.
    const fn one_read(&self) -> bool {
        self.resumed || self.day_read.is_some()
    }

    /// Why today's earlier losses and locks may be missing.
    /// `held`: the day in force is not saved meanwhile.
    pub(super) fn unread(&self, held: bool) -> Option<String> {
        let why = (self.faults()).filter(|_| held || !self.one_read())?;
        Some(if self.day.awaited || held {
            format!(
                "{why}; Quantick tries again every few seconds, and until it reads \
                 no loss or lock since the start is saved"
            )
        } else {
            why
        })
    }

    /// Why the stricter of the two answers stands.
    pub(super) fn disagreement(&self) -> Option<String> {
        if !self.one_read() {
            return None;
        }
        if self.differ {
            let (day, record) = (&self.day.path, &self.record.path);
            return Some(format!("{day} and {record} differ"));
        }
        let why = self.faults()?;
        Some(if self.day.awaited {
            format!(
                "{why}; Quantick tries again every few seconds, and until it reads \
                 what an older build saved there is missing"
            )
        } else {
            why
        })
    }
}

/// One more read of the files awaited, holding all it needs to run on any
/// thread.
#[derive(Debug)]
pub struct DayRetry {
    /// The trader's rules, while they do not read.
    pub(super) rules: Option<PathBuf>,
    pub(super) day: Option<PathBuf>,
    pub(super) record: Option<PathBuf>,
    pub(super) wait: PathBuf,
    /// Stamps the copy of a damaged file.
    pub(super) now_ms: i64,
}

/// What a [`DayRetry`] found in each file it read.
#[derive(Debug)]
pub struct DayRead {
    /// The rules, and the text they read from.
    pub(super) rules: Option<(LockRules, String)>,
    /// The day, and whether an agent's loosening waits on it.
    pub(super) day: Option<Found<(LockDay, bool)>>,
    pub(super) record: Option<Found<(KeptDay, bool)>>,
}

/// What a file awaited held.
#[derive(Debug)]
pub(super) enum Found<T> {
    Read(T),
    /// It will never read: gone, or damaged and kept aside. Its place is free.
    Lost(String),
    /// It is still there and does not read.
    Unread(String),
}

impl<T> Found<T> {
    /// What `read` of the file at `path` found; a damaged one is kept aside
    /// first, stamped `now_ms`.
    fn of(path: &Path, read: Result<Option<T>, PaperError>, now_ms: i64) -> Self {
        let name = path.display();
        match read {
            Ok(Some(value)) => Self::Read(value),
            Ok(None) => Self::Lost(format!("{name}: it is no longer there")),
            Err(PaperError::Unreadable(why)) => match store::keep_aside(path, now_ms) {
                Ok(()) => Self::Lost(format!("{name}: {why}; a copy was kept beside it")),
                Err(error) => Self::Unread(format!("{name}: {why}; {error}")),
            },
            Err(error) => Self::Unread(format!("{name}: {error}")),
        }
    }

    pub(super) const fn unread(&self) -> bool {
        matches!(self, Self::Unread(_))
    }
}

impl DayRetry {
    /// Read the files awaited; a damaged one is kept aside first.
    #[must_use]
    pub fn read(&self) -> DayRead {
        let day = self.day.as_deref().map(|path| {
            let read = store::read_day(path).map(|day| {
                day.map(|day| {
                    let waits = store::waits(&self.wait, &day.session_date);
                    (day, waits)
                })
            });
            Found::of(path, read, self.now_ms)
        });
        let record = self.record.as_deref().map(|path| {
            let read = store::read_record(path).map(|kept| {
                kept.map(|kept| {
                    let waits = store::waits(&self.wait, kept.session_date());
                    (kept, waits)
                })
            });
            Found::of(path, read, self.now_ms)
        });
        let rules = (self.rules.as_deref()).and_then(|path| store::read_rules(path).ok().flatten());
        DayRead { rules, day, record }
    }
}

impl DaySource {
    /// Take what a read found, unless nothing awaits it: the day it held.
    fn take<T>(&mut self, found: Option<Found<T>>) -> Option<T> {
        let found = found.filter(|_| self.awaited)?;
        self.awaited = found.unread();
        let (read, fault) = match found {
            Found::Read(value) => (Some(value), None),
            Found::Lost(why) | Found::Unread(why) => (None, Some(why)),
        };
        self.fault = fault;
        read
    }
}

impl TradingLock {
    /// Take what the record held at the start, and why either file did not
    /// read then, `day` the day file and `record` the record; those are
    /// awaited.
    pub(super) fn start(&mut self, kept: Option<KeptDay>, [day, record]: [Option<&PaperError>; 2]) {
        self.files.resumed = self.day.is_some();
        let day_read = self.day.as_ref().map(|day| day.kept.session_date());
        self.files.day_read = day_read.map(str::to_owned);
        self.files.record_read = kept.as_ref().map(|kept| kept.session_date().to_owned());
        for (file, error) in [(&mut self.files.day, day), (&mut self.files.record, record)] {
            file.awaited = error.is_some();
            file.fault = error.map(|error| format!("{}: {error}", file.path));
        }
        let Some(kept) = kept else {
            // A day from an older build gets its record now, not at its next
            // change: the day file may be lost before that. So does one
            // whose record is an earlier date's.
            self.changed = self.day.is_some();
            return;
        };
        if self.day.is_none() && self.files.day.fault.is_none() {
            if kept.quiet() && !kept.killed() && !kept.lost() {
                return;
            }
            let path = &self.files.day.path;
            self.files.day.fault = Some(format!("{path}: it is not there"));
        }
        let alone = self.day.is_none();
        let todays = self.join(self.recorded(kept));
        self.keep_doubt();
        self.changed = alone || !todays || self.files.differ;
    }

    /// Take what another read of the files found, unless a new session date
    /// made them yesterday's meanwhile.
    pub(super) fn join_day(&mut self, read: DayRead) {
        if !self.files.awaits() {
            return;
        }
        if let Some((day, waits)) = self.files.day.take(read.day) {
            self.files.day_read = Some(day.session_date.clone());
            let waits = waits || self.waits_on_record(&day.session_date);
            let todays = self.join(Today::from(day));
            self.wait |= todays && waits;
            if todays {
                self.day_is_known();
            }
        }
        if let Some((kept, waits)) = self.files.record.take(read.record) {
            self.files.record_read = Some(kept.session_date().to_owned());
            let waits = waits || self.waits_on_record(kept.session_date());
            let todays = self.join(self.recorded(kept));
            self.wait |= todays && waits;
            if todays {
                self.day_is_known();
            }
        }
        if !self.files.awaits() {
            self.files.since.clear();
            self.files.latest = None;
        }
        self.decide_day();
        self.keep_doubt();
        self.changed = true;
        self.trip_cutoff();
    }

    /// Keep with the day that a lost day file may have held more closes: a new
    /// one takes its place, and the next start finds nothing wrong.
    fn keep_doubt(&mut self) {
        let lost = self.files.may_miss_closes() && !self.files.awaits_day();
        if let Some(day) = self.day.as_mut().filter(|_| lost) {
            day.kept.lose_closes();
        }
    }

    /// The day `kept` in the record, under the rules in force on its date.
    fn recorded(&self, kept: KeptDay) -> Today {
        let date = kept.session_date();
        let day = (self.day.as_ref()).filter(|day| day.kept.session_date() == date);
        let own = self.files.day_read.as_deref() == Some(date);
        let on_record = self.rules_on_record(date).filter(|_| !own);
        let rules = on_record
            .or(day.map(|day| &day.rules))
            .unwrap_or(&self.wanted);
        let rules = rules.clone();
        Today { rules, kept }
    }

    /// Join `saved`, read from one of the files, to the day in force: with
    /// what was counted since the start, the stricter of each rule and, if
    /// that day began with the other file, of each answer; else its locks.
    /// `false` if it is an earlier date's, which adds nothing.
    fn join(&mut self, mut saved: Today) -> bool {
        let Some(day) = self.day.take() else {
            self.files.resumed = true;
            self.day = Some(saved);
            return true;
        };
        match saved.kept.session_date().cmp(day.kept.session_date()) {
            std::cmp::Ordering::Less => {
                self.day = Some(day);
                return false;
            }
            std::cmp::Ordering::Greater if !self.dated => {
                // The other file missed a date's first write.
                self.files.differ = true;
                self.files.earlier = Some(day);
                self.day = Some(saved);
                return true;
            }
            _ => {}
        }
        saved.rules = saved.rules.strictest(&day.rules);
        for (key, counted, now_ms, time, latest) in &self.files.since {
            if let Some(latest) = latest {
                saved.kept.tell(*latest);
            }
            // The cutoff was judged at every tell before this.
            saved.trip_cutoff(*time, *now_ms);
            saved.count(key, counted, *now_ms, *time);
        }
        if let Some(latest) = self.files.latest {
            saved.kept.tell(latest);
        }
        if self.files.resumed {
            if self.dated {
                // Locks taken since the start are no difference.
                saved.trip_cutoff(self.time, self.now_ms);
                saved.kept.keep_locks_of(day.kept.clone());
            }
            self.files.differ |= !saved.kept.agrees(&day.kept);
            saved.kept.strictest(day.kept);
        } else {
            saved.kept.keep_locks_of(day.kept);
        }
        self.files.resumed = true;
        self.day = Some(saved);
        true
    }

    /// The first date told is `iso`: a day file's day set aside for a later
    /// one of the record is in force again if it is not over, with the locks
    /// of both.
    pub(super) fn choose_day(&mut self, iso: &str) {
        let Some(mut day) = self.files.earlier.take() else {
            return;
        };
        self.changed = true;
        if day.kept.session_date() < iso {
            return;
        }
        if let Some(later) = self.day.take() {
            day.kept.keep_locks_of(later.kept);
        }
        self.day = Some(day);
    }
}
