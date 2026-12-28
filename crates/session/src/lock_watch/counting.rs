//! The lock scripts that count: asked before an order goes, and heard.
//!
//! # Contract
//!
//! - **The simulator only**, live or playing a recording. A broker's orders are
//!   never held back here; there a counting lock goes on being watched.
//! - **Every counting lock is asked, all at the same time**, within
//!   [`QUESTION_LIMIT`] whatever their number, the bars they read included. The
//!   strictest answer stands: a refusal, then the smallest trim, then every
//!   warning, then nothing to say.
//! - **No answer is a refusal** that names the lock and says the way back: one
//!   that does not load, has no engine yet, is late, is stuck, throws or answers
//!   something else. One lock's failure takes no time from another's answer.
//! - **Two lists.** The wanted one is the trader's; the one in force is a day's
//!   ([`day`]), and an order is judged by the second. A lock added counts at
//!   once. One taken off, or with another text or other inputs, stays as it was
//!   until the day's next session date, unless the trading lock still takes an
//!   edit today.
//! - **Each trading lock's day has a list of its own**: the live one, shared by
//!   every chart, and one for each recording, which starts from what is wanted.
//!   While an agent's change waits on the live day, a recording takes the live
//!   list, as it does the trading lock's rules. A recording's day refuses no
//!   change, so to stay within [`super::saved::MAX_WATCHED`] it lets the ones taken off go early.
//! - **What stands against any entry** ([`standing`]) is asked apart, for the
//!   chart in view, and no order goes by it.
//! - Nothing here waits for an engine to load: a load is begun ahead, after each
//!   order and when a lock is switched on, and an order waits for what is left of
//!   it within its own limit.
//! - **A question** beside the sentence that stands goes to the trader with it. The
//!   answer changes nothing here: the lock it was given to reads it in the next
//!   question, for the rest of that day while Quantick runs.
//! - Every order asked about is kept with its question, its answers and what
//!   became of it, until [`CountingLocks::take_decided`].
//!
//! Told the time; the clock an answer is timed by is handed in.

mod chart;
mod day;
mod record;
mod standing;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quantick_indicators::InputValue;
use quantick_indicators::javascript::{JsError, LockAnswer, LockAsk, LockDeclaration, LockReply};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::account::SCRIPT_LOCK;
use quantick_paper::plugin_api::notices::YesNo;
use quantick_paper::plugin_api::{Answer, Ask, Entry, Reason};
use quantick_paper::trading_lock::{EditDay, LockHandle};
use quantick_stores::watched_locks::{CountsToday, SavedLock};
use rust_decimal::Decimal;

use super::inputs::LockInputs;
use super::saved::LOST_LIST;
use super::{LATE, NOT_ASKED, NOT_RUN, no_asset};
pub use chart::ChartLocks;
use day::DayList;
use standing::Standing;
pub use standing::StandingAnswer;

/// One counting lock: the text, the inputs, and what it declares.
#[derive(Debug, Clone)]
pub struct CountingLock {
    /// As the list keeps it.
    pub saved: SavedLock,
    pub source: Arc<str>,
    /// Its declaration and its inputs' values, or why it does not load.
    pub loaded: Result<(LockDeclaration, LockInputs), JsError>,
}

impl CountingLock {
    /// The name its sentences open with.
    fn name(&self) -> &str {
        match &self.loaded {
            Ok((declaration, _)) => &declaration.title,
            Err(_) => &self.saved.script,
        }
    }

    /// Whether it reads bars of `timeframe`.
    pub(super) fn reads(&self, timeframe: &str) -> bool {
        (self.loaded.iter()).any(|(declaration, _)| {
            (declaration.reads.iter()).any(|read| read.timeframe == timeframe)
        })
    }

    /// Whether it is asked what stands against any entry.
    fn stands(&self) -> bool {
        (self.loaded.as_ref()).is_ok_and(|(declaration, _)| declaration.standing)
    }

    /// What its inputs are for an order on `asset`, or why it cannot be asked.
    fn inputs_on(&self, asset: Option<&str>) -> Result<Vec<InputValue>, JsError> {
        let (declaration, inputs) = self.loaded.as_ref().map_err(Clone::clone)?;
        inputs.on(declaration, asset).ok_or_else(no_asset)
    }

    fn reads_bars(&self) -> bool {
        (self.loaded.as_ref()).is_ok_and(|(declaration, _)| !declaration.reads.is_empty())
    }
}

/// What one counting lock said of an order.
#[derive(Debug, Clone)]
pub struct Counted {
    pub lock: Rc<CountingLock>,
    /// The inputs it was asked with; `None` when it could not be.
    pub inputs: Option<Vec<InputValue>>,
    pub answer: Result<LockAnswer, JsError>,
    /// The time from the order's question until this answer was taken; `None`
    /// when it was not asked.
    pub spent: Option<Duration>,
    /// The answers to its earlier questions it was told.
    pub replies: Vec<LockReply>,
}

/// One order the counting locks were asked about.
#[derive(Debug, Clone)]
pub struct Decided {
    /// The chart's number and the order's, there.
    order: (u64, u64),
    /// When it was asked about, UTC milliseconds.
    pub utc_ms: i64,
    /// It was placed on a recording being played.
    pub replay: bool,
    /// The question, with every bar any of the locks reads.
    pub ask: LockAsk,
    pub locks: Vec<Counted>,
    /// What they came to together.
    pub answer: Answer,
    pub outcome: Outcome,
}

/// What became of an order that was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The counting locks refused it.
    Refused,
    /// The trading lock refused it at the size these left, for this reason.
    RefusedAfter(String),
    /// It was let go here, and then never sent.
    NotSent,
    /// Sent at this quantity.
    Sent(Decimal),
    /// Sent at this quantity, and the venue rejected it, for this reason.
    Rejected(Decimal, String),
}

/// The counting locks of every chart.
pub struct CountingLocks {
    runtime: &'static dyn ScriptRuntime,
    /// Where [`standing`] runs its scripts.
    hints: &'static dyn ScriptRuntime,
    standing: RefCell<Standing>,
    clock: fn() -> Instant,
    lists: RefCell<Lists>,
    decided: RefCell<Vec<Decided>>,
    charts: Cell<u64>,
    /// How often the wanted list was set.
    changes: Cell<u64>,
    now_ms: Cell<i64>,
}

struct Lists {
    wanted: Vec<Rc<CountingLock>>,
    /// The last change that waits is an agent's.
    by_agent: bool,
    live: DayList,
    /// The lock whose day is the live one.
    live_lock: Option<LockHandle>,
    /// A change that waited took effect, and the file does not say so yet.
    adopted: bool,
}

impl std::fmt::Debug for CountingLocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CountingLocks").finish_non_exhaustive()
    }
}

impl CountingLocks {
    /// None counts yet: scripts will run on `runtime`, timed by `clock`, and on
    /// `hints` when asked without an order, so one stuck there stops no order's.
    #[must_use]
    pub fn new(
        runtime: &'static dyn ScriptRuntime,
        hints: &'static dyn ScriptRuntime,
        clock: fn() -> Instant,
    ) -> Self {
        Self {
            runtime,
            hints,
            standing: RefCell::default(),
            clock,
            lists: RefCell::new(Lists {
                wanted: Vec::new(),
                by_agent: false,
                live: DayList::default(),
                live_lock: None,
                adopted: false,
            }),
            decided: RefCell::default(),
            charts: Cell::new(0),
            changes: Cell::new(0),
            now_ms: Cell::new(0),
        }
    }

    /// Start with `wanted`; on the date `today` names, with its locks instead.
    pub(super) fn open(
        &self,
        wanted: Vec<Rc<CountingLock>>,
        today: Option<(CountsToday, Vec<Rc<CountingLock>>)>,
    ) {
        self.changes.update(|changes| changes + 1);
        let mut lists = self.lists.borrow_mut();
        lists.live = match today {
            Some((today, locks)) => {
                lists.by_agent = today.by_agent;
                DayList::kept(today.date, locks)
            }
            None => DayList::kept(String::new(), wanted.clone()),
        };
        lists.wanted = wanted;
        lists.live.prepare(self.runtime);
    }

    /// The live day is `lock`'s, and it is `now_ms`. Call it once a tick, after
    /// `lock` was told the time.
    pub fn follow_live(&self, lock: &LockHandle, now_ms: i64) {
        self.now_ms.set(now_ms);
        let mut lists = self.lists.borrow_mut();
        if !lists.is_live(lock) {
            lists.live_lock = Some(lock.clone());
        }
        lists.follow_live();
        lists.live.prepare(self.runtime);
    }

    /// What the live day would count besides `wanted`, were that the list from
    /// now on: nothing changes yet.
    pub(super) fn today(&self, wanted: &[Rc<CountingLock>], by_agent: bool) -> Option<CountsToday> {
        let lists = self.lists.borrow();
        let day = lists.live_day();
        let locks = lists.live.after(wanted, &day);
        (!same(&locks, wanted)).then(|| CountsToday {
            date: day.date.unwrap_or_else(|| lists.live.date().to_owned()),
            by_agent,
            locks: locks.iter().map(|lock| lock.saved.clone()).collect(),
        })
    }

    /// Want `wanted` from now on, an agent's change or the trader's.
    pub(super) fn want(&self, wanted: Vec<Rc<CountingLock>>, by_agent: bool) {
        self.changes.update(|changes| changes + 1);
        let mut lists = self.lists.borrow_mut();
        lists.wanted = wanted;
        lists.by_agent = by_agent;
        lists.follow_live();
        lists.adopted = false;
        lists.live.prepare(self.runtime);
    }

    /// Whether a change that waited took effect since the last take or change.
    pub(super) fn take_adopted(&self) -> bool {
        std::mem::take(&mut self.lists.borrow_mut().adopted)
    }

    /// The locks that count on the live day now.
    #[must_use]
    pub fn in_force(&self) -> Vec<Rc<CountingLock>> {
        self.lists.borrow().live.locks().cloned().collect()
    }

    /// Each lock asked what stands against any entry on the chart in view, and
    /// what it said; `None`, nothing yet.
    #[must_use]
    pub fn standing(&self) -> Vec<(Rc<CountingLock>, Option<StandingAnswer>)> {
        self.standing.borrow().newest()
    }

    /// Whether a look at what stands is under way.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn looking(&self) -> bool {
        self.standing.borrow().looking()
    }

    /// Whether what was last asked of `script` starts with the next session date:
    /// today it counts, or does not, as it did.
    #[must_use]
    pub fn waits(&self, script: &str) -> bool {
        fn of<'a>(
            mut locks: impl Iterator<Item = &'a Rc<CountingLock>>,
            script: &str,
        ) -> Option<&'a SavedLock> {
            let lock = locks.find(|lock| lock.saved.script == script)?;
            Some(&lock.saved)
        }
        let lists = self.lists.borrow();
        match (
            of(lists.live.locks(), script),
            of(lists.wanted.iter(), script),
        ) {
            (Some(live), Some(wanted)) => !live.same(wanted),
            (live, wanted) => live.is_some() || wanted.is_some(),
        }
    }

    /// Every lock wanted or in force on the live day.
    pub(super) fn known(&self) -> Vec<Rc<CountingLock>> {
        let lists = self.lists.borrow();
        lists
            .wanted
            .iter()
            .chain(lists.live.locks())
            .cloned()
            .collect()
    }

    fn reads_bars(&self) -> bool {
        let lists = self.lists.borrow();
        let mut all = lists.wanted.iter().chain(lists.live.locks());
        all.any(|lock| lock.reads_bars())
    }

    /// Whether a lock is wanted or counts on the live day.
    fn any(&self) -> bool {
        let lists = self.lists.borrow();
        !lists.wanted.is_empty() || lists.live.locks().next().is_some()
    }

    /// The orders asked about since the last take, oldest first.
    #[must_use]
    pub fn take_decided(&self) -> Vec<Decided> {
        std::mem::take(&mut self.decided.borrow_mut())
    }

    /// A chart's place at these locks.
    #[must_use]
    pub fn chart(self: &Rc<Self>) -> ChartLocks {
        self.charts.set(self.charts.get() + 1);
        ChartLocks::new(Rc::clone(self), self.charts.get())
    }
}

impl Lists {
    /// Whether the live day counts other locks than the ones wanted.
    fn waits(&self) -> bool {
        let live: Vec<_> = self.live.locks().cloned().collect();
        !same(&live, &self.wanted)
    }

    /// What the live lock's day is to an edit.
    fn live_day(&self) -> EditDay {
        (self.live_lock.as_ref()).map_or_else(EditDay::default, LockHandle::edit_day)
    }

    fn is_live(&self, day: &LockHandle) -> bool {
        (self.live_lock.as_ref()).is_some_and(|live| live.same(day))
    }

    fn follow_live(&mut self) {
        let waited = self.waits();
        let day = self.live_day();
        self.live.follow(&self.wanted, &day);
        self.adopted |= waited && !self.waits();
    }

    /// The list a recording's day starts with.
    fn for_recordings(&self) -> Vec<Rc<CountingLock>> {
        if self.by_agent && self.waits() {
            self.live.locks().cloned().collect()
        } else {
            self.wanted.clone()
        }
    }
}

/// Whether two lists count the same locks, in whatever order.
fn same(one: &[Rc<CountingLock>], other: &[Rc<CountingLock>]) -> bool {
    let held = |lock: &Rc<CountingLock>| other.iter().any(|other| other.saved.same(&lock.saved));
    one.len() == other.len() && one.iter().all(held)
}

/// What the answers come to together on `ask`.
fn strictest(locks: &[Counted], ask: Ask) -> Answer {
    let say = |sentence, question| Reason {
        rule: SCRIPT_LOCK,
        sentence,
        question,
    };
    let entry = match ask {
        Ask::Entry(entry) => Some(entry),
        Ask::Standing | Ask::LooserStop { .. } => None,
    };
    let refused = locks.iter().find_map(|counted| {
        let name = counted.lock.name();
        match &counted.answer {
            Ok(LockAnswer::Refuse(why, asks)) => {
                Some((format!("{name}: {why}"), asked(counted, asks.as_deref())))
            }
            _ => None,
        }
    });
    let failed = || {
        (locks.iter()).find_map(|counted| {
            let fault = counted.answer.as_ref().err()?;
            let why = no_answer(counted.lock.name(), fault, entry.is_some());
            Some((why, None))
        })
    };
    if let Some((sentence, asks)) = refused.or_else(failed) {
        return Answer::Refuse(say(sentence, asks));
    }
    if let Some(entry) = entry
        && let Some((to, note)) = smallest_trim(locks, &entry)
    {
        return Answer::Trim {
            to,
            note: say(note, None),
        };
    }
    let warnings = locks.iter().filter_map(|counted| match &counted.answer {
        Ok(LockAnswer::Warn(why, asks)) => Some((
            format!("{}: {why}", counted.lock.name()),
            asked(counted, asks.as_deref()),
        )),
        _ => None,
    });
    let (warnings, asks): (Vec<_>, Vec<_>) = warnings.unzip();
    if warnings.is_empty() {
        Answer::Pass
    } else {
        // One question at a time: the first lock's that asks.
        let first = asks.into_iter().flatten().next();
        Answer::Warn(say(warnings.join("; "), first))
    }
}

/// The question of the lock that `counted` is, in its name.
fn asked(counted: &Counted, asks: Option<&YesNo>) -> Option<Box<YesNo>> {
    asks.map(|asks| {
        Box::new(YesNo {
            by: counted.lock.saved.script.clone(),
            ..asks.clone()
        })
    })
}

/// The smallest size a lock trims `entry` to, never below the part that only
/// reduces, and its sentence; `None` when that is all of it.
fn smallest_trim(locks: &[Counted], entry: &Entry) -> Option<(Decimal, String)> {
    let trims = locks.iter().filter_map(|counted| match &counted.answer {
        Ok(LockAnswer::Trim { quantity, reason }) => Some((quantity, counted.lock.name(), reason)),
        _ => None,
    });
    let (quantity, name, reason) = trims.min_by_key(|(quantity, ..)| **quantity)?;
    let to = (*quantity).max(entry.reducing);
    let sentence = format!("trimmed to {} by {name}: {reason}", to.normalize());
    (to < entry.quantity).then_some((to, sentence))
}

/// Why `name`, which gave no answer, refuses, and the way back.
fn no_answer(name: &str, fault: &JsError, entry: bool) -> String {
    let passing = [LATE, NOT_RUN, NOT_ASKED].contains(&fault.code);
    let wrong = if fault.code == LATE {
        "did not answer in time".to_owned()
    } else {
        format!("gave no answer ({fault})")
    };
    let what = if entry {
        "no new entries on the simulator; closing and reducing work"
    } else {
        "the stop stays where it is; closing and moving it closer work"
    };
    if name == LOST_LIST {
        return format!(
            "the list of lock scripts was lost while one counted - {what}. Count yours \
             again and stop {LOST_LIST} with trade.lock.script.stop, or start the newer \
             Quantick that wrote the list"
        );
    }
    let first = if passing {
        "Press again, or restart Quantick if it stays"
    } else {
        "Correct it and watch it again"
    };
    format!(
        "{name} counts, but it {wrong} - {what}. {first}, or stop it with \
         trade.lock.script.stop; a change after a trade today starts tomorrow"
    )
}

#[cfg(test)]
#[path = "counting_tests.rs"]
mod tests;
