//! The lock that should be on ([`super::store::REQUIRED_FILE`]) and what an order
//! is told when it cannot answer.
//!
//! Contract: a lock should be on while a rule wanted or in force is on, while the
//! day holds a lock, or while the record says so and nothing better is known. Then
//! an entry, or a stop moved away, is refused as long as there is no answer to go
//! by ([`NoAnswer`]), in warn mode too. With no lock that should be on nothing is
//! refused and no file is written. An exit is not asked about at all
//! (`account/lock.rs`).
//!
//! The record names the lock, whether a rule wanted was on, and the session date
//! while its files held something of it. The date tells a lost day from a new one:
//! files that are gone hold nothing of today unless the record says so. Two that
//! are there and do not read may be today's whatever it says: an older build, which
//! leaves no record, may have run since. The rules file wins over the record
//! whenever it reads.
//!
//! What happened on a day neither file took when it was saved is lost with the run
//! that saw it (`lost_day`); what only one took waits for that one (`only_in`).

use std::cell::Cell;
use std::rc::Rc;

use serde::{Deserialize, Deserializer, Serialize};

use super::unread_day::Each;
use super::{LockRules, LockRulesState, TradingLock};
use crate::order_gate::{self, NoAnswer};
use crate::plugin_api::{Answer, Ask, Failure, OrderGate, Question, Route};

/// Bumped on a change to the record. A later one that still parses is read, so
/// that the lock it names is not forgotten.
pub(super) const REQUIRED_VERSION: u32 = 2;
/// The trader's own lock, as the record names it.
const OWN: &str = "trading_lock";

/// The record as its file holds it. A field a later build adds is skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Required {
    pub version: u32,
    /// The lock that should be on.
    lock: String,
    /// The last session date a lock this build does not have stands for, once
    /// the trader saved the rules of his own over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lock_until: Option<String>,
    /// A rule wanted was on.
    pub rules: bool,
    /// The session date in force, once its files held something of it: activity, a
    /// lock, or rules other than the ones wanted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    active_day: Option<String>,
    /// The session date whose rules were never known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unruled_day: Option<String>,
    /// The session date some of which was lost while a lock should have been on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lost_day: Option<String>,
    /// An agent's loosening waits `active_day` out, as [`super::store::WAIT_FILE`]
    /// says.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    waits: bool,
    /// The date on which a file that may hold the day did not read: what does not
    /// read later is hardly of a later date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unread_day: Option<String>,
    /// The record before this one did not read, and a file that may say that the
    /// day was lost has not read since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    was_damaged: bool,
    /// The files of `active_day` with something of it the other did not take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only_in: Option<Each>,
    /// The rules of `active_day` while they are not the ones wanted: otherwise only
    /// the day file holds them. Ones a later build wrote may not read.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "if_they_read"
    )]
    day_rules: Option<LockRules>,
}

fn if_they_read<'de, D: Deserializer<'de>>(rules: D) -> Result<Option<LockRules>, D::Error> {
    Ok(toml::Value::deserialize(rules)?.try_into().ok())
}

/// What is known of the lock that should be on.
#[derive(Debug, Default)]
pub(super) struct MustAnswer {
    /// The rules file gave no rules though a rule should be on.
    pub rules: bool,
    /// The rules of the day in force are the fallback: no copy told which.
    pub unruled: bool,
    /// The record's `unruled_day` as the start found it.
    unruled_day: Option<String>,
    /// The record's `active_day`, as last written.
    active_day: Option<String>,
    /// The same as the start found it, which tells what the files there held;
    /// `None` when no record read.
    found: Option<Option<String>>,
    /// The date the record's `day_rules` are of, and those rules.
    day_rules: Option<(String, LockRules)>,
    /// The date the record says an agent's loosening waits out.
    wait_day: Option<String>,
    /// The record's `unread_day` as the start found it.
    unread_day: Option<String>,
    /// The session date some of which was lost while a lock should have been on:
    /// no entry goes on it. Lost without one, the day is only said not to be
    /// known, so a rule switched on afterwards counts from there.
    lost_day: Option<String>,
    /// The record's `only_in` as the start found it, less the files that gave that
    /// day since.
    only_in: Each,
    /// The record is there and does not read, or did not when `was_damaged`.
    damaged: bool,
    /// The first date told began a new day, and whether a lost file held some of
    /// it is still open.
    undecided: bool,
    /// Another lock the record names, and the last date it stands for.
    other: Option<(String, Option<String>)>,
    /// The lock crashed in this run: it is not asked again.
    crashed: Cell<bool>,
    /// Who answers in the lock's place.
    gate: Option<Rc<dyn OrderGate>>,
}

impl MustAnswer {
    /// What the record held at the start; `Err` when it is there and does not read.
    pub(super) fn new<E>(record: Result<Option<Required>, E>) -> Self {
        let mut must = Self::default();
        match record {
            Ok(None) => {}
            Err(_) => must.damaged = true,
            Ok(Some(record)) => {
                must.other = (record.lock != OWN).then_some((record.lock, record.lock_until));
                must.unread_day = record.unread_day;
                must.only_in = record.only_in.unwrap_or_default();
                must.damaged = record.was_damaged;
                must.wait_day = record.active_day.clone().filter(|_| record.waits);
                must.day_rules = record.active_day.clone().zip(record.day_rules);
                must.active_day = record.active_day.clone();
                must.found = Some(record.active_day);
                must.unruled_day = record.unruled_day;
                must.lost_day = record.lost_day;
            }
        }
        must
    }
}

impl TradingLock {
    fn date(&self) -> Option<&str> {
        self.day.as_ref().map(|day| day.kept.session_date())
    }

    /// Another lock the record names, while it stands.
    fn other_lock(&self) -> Option<&str> {
        let (name, until) = self.must.other.as_ref()?;
        let over = (until.as_deref().zip(self.date())).is_some_and(|(until, date)| until < date);
        (!over).then_some(name)
    }

    /// Whether a lock should be on now.
    fn should_be_on(&self) -> bool {
        let day = self.day.as_ref();
        // Switched off on a day with activity, it is on until the next one.
        let active = self.must.active_day.as_deref();
        self.must.rules
            || self.wanted.any_on()
            || day.is_some_and(|day| day.rules.any_on() || day.kept.shut())
            || (active.zip(self.date())).is_some_and(|(active, date)| active >= date)
            || self.other_lock().is_some()
    }

    /// The first date told began a new day: whether files that are gone held some
    /// of it is to be decided ([`Self::decide_day`]).
    pub(super) fn open_day(&mut self) {
        self.must.undecided = true;
        self.decide_day();
    }

    /// The day in force holds what a file kept of it, or no file ever did.
    pub(super) const fn day_is_known(&mut self) {
        self.must.undecided = false;
    }

    /// Whether the day in force lacks what was kept of it, as far as is known now.
    fn day_is_gone(&self) -> bool {
        let files = &self.files;
        let found = self.must.found.as_ref().and_then(Option::as_deref);
        let may_hold =
            |iso: Option<&str>| iso.zip(self.date()).is_some_and(|(iso, date)| iso >= date);
        let unread = self.must.unread_day.as_deref();
        let damaged = self.must.damaged && self.must.found.is_none();
        self.must.undecided
            && (may_hold(found)
                || (files.none_read()
                    && (may_hold(unread)
                        || ((files.any_unread() || damaged)
                            && (unread.is_none() || files.awaits())))))
    }

    /// Settle it once no file is awaited any more: a day that lacks something is
    /// said to, also after a restart.
    pub(super) fn decide_day(&mut self) {
        self.settle_files();
        if !self.must.undecided || self.files.awaits() {
            return;
        }
        let gone = self.day_is_gone();
        let unsure = self.must.found.is_none() || self.must.unread_day.as_deref() == self.date();
        self.must.undecided = false;
        // One file read as an earlier date's: today's was hardly in the other, but
        // without a record nothing says so.
        if gone || (unsure && self.files.any_unread()) {
            self.lose_day(gone);
        }
    }

    /// Whether the day in force lacks what only a file still awaited took of it. What
    /// the other holds is saved meanwhile all the same.
    pub(super) fn day_lacks_a_file(&self) -> bool {
        self.must.only_in.any() && self.found_day() == self.date()
    }

    /// The record's `active_day` as the start found it.
    fn found_day(&self) -> Option<&str> {
        self.must.found.as_ref().and_then(Option::as_deref)
    }

    /// Take from what the record says what the files read so far tell: a file that
    /// alone held some of the day in force and is no more takes it along, and a day
    /// lost is lost in both.
    pub(super) fn settle_files(&mut self) {
        if let Some(found) = self.found_day() {
            let gave = self.files.gave(found);
            self.must.only_in.day &= !gave.day;
            self.must.only_in.record &= !gave.record;
        }
        if self.day_lacks_a_file() {
            let only_in = self.must.only_in;
            self.must.only_in.day &= self.files.awaits_day();
            self.must.only_in.record &= self.files.awaits_record();
            if self.must.only_in != only_in {
                self.lose_day(true);
            }
        }
        let marked = self.day.as_ref().is_some_and(|day| day.kept.lost());
        if marked != self.day_is_lost() && (!marked || self.must.damaged) {
            self.lose_day(true);
        }
    }

    /// Some of the day in force is not known; no entry goes on it if it is `gone`
    /// while a lock should be on.
    fn lose_day(&mut self, gone: bool) {
        let refuse = gone && self.should_be_on();
        let Some(day) = self.day.as_mut() else { return };
        day.kept.lose();
        if refuse {
            self.must.lost_day = Some(day.kept.session_date().to_owned());
        }
        self.changed = true;
    }

    /// Whether the day in force lacks what a file still awaited may hold while a
    /// lock should be on: saved now, it would be taken for the whole day at the
    /// next start.
    pub(super) fn day_is_pending(&self) -> bool {
        self.day_is_gone() && self.should_be_on()
    }

    /// Whether some of the day in force was lost while a lock should have been on.
    pub(super) fn day_is_lost(&self) -> bool {
        self.must.lost_day.is_some() && self.must.lost_day.as_deref() == self.date()
    }

    /// Whether today's losses and locks may be missing while a lock should be on.
    pub(super) fn day_is_unknown(&self) -> bool {
        self.day_is_lost()
            || self.day_is_pending()
            || (self.day_lacks_a_file() && self.should_be_on())
    }

    /// The rules the record kept of the date `iso`, apart from the ones wanted.
    pub(super) fn rules_on_record(&self, iso: &str) -> Option<&LockRules> {
        let (date, rules) = self.must.day_rules.as_ref()?;
        (date == iso).then_some(rules)
    }

    /// The trader's own rules end the wait of an agent's.
    pub(super) fn end_wait_on_record(&mut self) {
        self.must.wait_day = None;
    }

    /// Whether the record says an agent's loosening waits out the date `iso`.
    pub(super) fn waits_on_record(&self, iso: &str) -> bool {
        self.must.wait_day.as_deref() == Some(iso)
    }

    /// The saved day in force may have begun while no rules were known: then it
    /// takes the ones known now.
    pub(super) fn rule_saved_day(&mut self) {
        self.settle_files();
        let unruled = self.must.unruled_day.as_deref();
        self.must.unruled = unruled.is_some() && unruled == self.date();
        if !self.must.rules {
            self.rule_the_day();
        }
    }

    /// Rules are known: a day that began without any takes them at once.
    pub(super) fn rule_the_day(&mut self) {
        if std::mem::take(&mut self.must.unruled)
            && let Some(day) = self.day.as_mut()
        {
            day.rules = self.wanted.clone();
            self.changed = true;
        }
    }

    /// The trader saved the rules now wanted over ones nobody could read. With
    /// every rule off, what stood today stays not known once the day has activity.
    pub(super) fn rule_the_day_by_hand(&mut self) {
        if self.must.unruled && !self.wanted.any_on() && !self.edits_today() {
            self.lose_day(true);
        }
        self.must.rules = false;
        self.rule_the_day();
    }

    /// Whether nobody can tell which rules an edit would replace.
    pub(super) const fn rules_unknown(&self) -> bool {
        self.must.unruled || (self.must.rules && self.last_good.is_none())
    }

    /// The trader saved the rules of his own: another lock the record named
    /// stands no more, or until the next session once the day has activity.
    pub(super) fn replace_other_lock(&mut self) {
        if self.must.other.is_none() {
            return;
        }
        let until = (!self.quiet_now()).then(|| self.date().map(str::to_owned));
        match (until.flatten(), &mut self.must.other) {
            (Some(date), Some((_, until))) => _ = until.get_or_insert(date),
            _ => self.must.other = None,
        }
    }

    /// What a recording's lock takes from the live one, `host`: whether its rules
    /// are known, and a lock this build does not have. Its day is no part of it.
    pub(super) fn follow_required(&mut self, host: &Self) {
        self.must.rules = host.must.rules;
        if self.must.other.is_some() || host.must.other.is_some() {
            let other = host.other_lock();
            self.must.other = other.map(|name| (name.to_owned(), None));
        }
        if !self.must.rules && self.must.unruled {
            self.rule_the_day();
        }
    }

    /// The record to keep now, `None` for none; `Err` while nobody can tell yet
    /// what it should say.
    pub(super) fn required(&mut self) -> Result<Option<Required>, ()> {
        let Some(day) = self.day.as_ref().filter(|_| self.dated) else {
            return Err(());
        };
        // Until a file awaited reads, what the record found says of the day stands.
        let pending = self.day_is_gone();
        // Not saved meanwhile, what happens on the day is gone if this run ends first.
        let happened = !day.kept.quiet() || day.kept.shut();
        let since = pending && (happened || self.wait);
        let missed = self.files.missed;
        let unsaved = since || (happened && missed.day && missed.record);
        if pending && !self.should_be_on() {
            return Err(());
        }
        if !self.should_be_on() {
            self.must.active_day = None;
            self.must.other = None;
            return Ok(None);
        }
        let date = day.kept.session_date().to_owned();
        // Lost, rules only the day file holds would let the looser ones in today.
        let own_rules = self.wait || day.rules != self.wanted;
        let active = !day.kept.quiet() || day.kept.killed() || own_rules || self.day_is_unknown();
        let rules = self.must.rules || self.wanted.any_on();
        let other = self.other_lock().map(str::to_owned);
        if other.is_none() {
            self.must.other = None;
        }
        let day_rules = own_rules.then(|| day.rules.clone());
        let mut active_day = active.then(|| date.clone());
        let mut day_rules = active_day.clone().zip(day_rules);
        let mut waits = self.wait;
        let mut unruled_day = self.must.unruled.then_some(date.clone());
        let mut lost_day = self.must.lost_day.clone().filter(|lost| *lost == date);
        if pending {
            unruled_day.clone_from(&self.must.unruled_day);
            let found = self.must.found.clone().flatten();
            if !since || found.as_ref().is_some_and(|found| *found >= date) {
                active_day = found;
                waits |= self.must.wait_day.is_some();
                day_rules = (self.must.day_rules.clone()).or(day_rules.filter(|_| since));
            }
        }
        if unsaved {
            lost_day = Some(date.clone());
        }
        let mut only_in = Each::default();
        if self.must.found.as_ref() == Some(&active_day) {
            only_in = self.must.only_in;
        }
        if happened && !pending {
            only_in.day |= missed.record && !missed.day;
            only_in.record |= missed.day && !missed.record;
        }
        let was_damaged = self.must.damaged && (pending || self.files.awaits());
        self.must.active_day.clone_from(&active_day);
        Ok(Some(Required {
            version: REQUIRED_VERSION,
            lock: other.unwrap_or_else(|| OWN.to_owned()),
            lock_until: (self.must.other.as_ref()).and_then(|(_, until)| until.clone()),
            rules,
            active_day,
            lost_day,
            unruled_day,
            day_rules: day_rules.map(|(_, rules)| rules),
            waits,
            unread_day: pending.then_some(date),
            only_in: only_in.any().then_some(only_in),
            was_damaged,
        }))
    }

    /// Why the lock cannot answer, by what is known without asking it.
    fn known_failure(&self) -> Option<NoAnswer> {
        if !self.should_be_on() {
            None
        } else if self.other_lock().is_some() {
            Some(NoAnswer::Gate(Failure::Missing))
        } else if self.must.rules {
            let copy = self.last_good.is_some();
            Some(NoAnswer::Rules { copy })
        } else if self.day_is_unknown() {
            let lost = !self.day_is_gone() && !self.day_lacks_a_file();
            Some(NoAnswer::Day { lost })
        } else {
            None
        }
    }

    /// Why no entry goes now for want of an answer, if it is so.
    pub(super) fn no_answer(&self) -> Option<NoAnswer> {
        self.known_failure().or_else(|| {
            let any = Question {
                route: Route::Sim,
                asset: "",
                ask: Ask::Standing,
            };
            let failure = self.ask_gate(&any).err()?;
            self.should_be_on().then_some(NoAnswer::Gate(failure))
        })
    }

    fn ask_gate(&self, question: &Question<'_>) -> Result<Answer, Failure> {
        if self.must.crashed.get() {
            return Err(Failure::Crashed);
        }
        let answer = order_gate::ask(self.must.gate.as_deref().unwrap_or(self), question);
        if answer == Err(Failure::Crashed) {
            self.must.crashed.set(true);
        }
        answer
    }

    /// The word on `question`: a kill switch tripped today first, which no lock
    /// can lift; then the lock's, or a refusal while one that should be on has none.
    pub(super) fn answer(&self, question: &Question<'_>) -> Answer {
        let entry = !matches!(question.ask, Ask::LooserStop { .. });
        if let Some(killed) = self.kill_refusal().filter(|_| entry) {
            return killed;
        }
        let failure = match self.known_failure() {
            Some(why) => why,
            None => match self.ask_gate(question) {
                Ok(answer) => return answer,
                Err(failure) if self.should_be_on() => NoAnswer::Gate(failure),
                Err(_) => return Answer::Pass,
            },
        };
        Answer::Refuse(if entry {
            failure.of_entry()
        } else {
            failure.of_stop()
        })
    }

    /// The rules file reads again, without a save.
    pub(super) fn rules_back(&mut self, rules: LockRules) {
        self.rules_file = LockRulesState::Read;
        self.must.rules = false;
        self.last_good = None;
        self.wanted = rules;
        self.rule_the_day();
        self.adopt_while_quiet();
        self.changed = true;
    }
}

impl super::LockHandle {
    /// Whether a lock should be on now, by any rule or for the day.
    pub(crate) fn should_be_on(&self) -> bool {
        self.0.borrow().should_be_on()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl super::LockHandle {
    /// Let `gate` answer in the lock's place, to see what a failure does.
    pub fn answer_by(&self, gate: Rc<dyn OrderGate>) {
        self.0.borrow_mut().must.gate = Some(gate);
    }
}
