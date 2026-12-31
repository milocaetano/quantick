//! The lock scripts that count: asked before an order goes, and heard.
//!
//! # Contract
//!
//! - **Every account**: the simulator, live or playing a recording, demo and
//!   real. A refusal means nothing is sent, then or later.
//! - **Every counting lock is asked, all at the same time**, within
//!   [`QUESTION_LIMIT`] whatever their number, the bars they read included. The
//!   strictest answer stands: a refusal, then the smallest trim, then every
//!   warning, then nothing to say.
//! - **No answer is a refusal** that names the lock and says the way back: one
//!   that does not load, has no engine yet, is late, is stuck, throws or answers
//!   something else. One lock's failure takes no time from another's answer.
//! - **Two lists.** The wanted one is the trader's; the one in force is a day's
//!   ([`day`]), and an order is judged by the second. A lock added counts at
//!   once. One taken off or with another text stays as it was until the day's
//!   next session date, unless the trading lock still takes an edit today; of the
//!   values set after such a text, the tighter ones reach the one in force.
//! - **An input that is tightened counts at once, on any day.** One that is
//!   loosened, or does not say which way is looser, waits for the next session
//!   date: an agent's always, the trader's unless the trading lock still takes an
//!   edit today.
//! - **An agent takes nothing off a day.** A lock it stops, has count no more or
//!   gives another text goes on as it was until the next session date, on a quiet
//!   day too, unless the trader changes it by hand. Another time zone, told on that
//!   day or after, brings its end no nearer. What else waits goes by the trading
//!   lock's day, which turns with the time zone.
//! - **Each trading lock's day has a list of its own**: the live one, shared by
//!   every chart, and one for each recording, which starts from what is wanted.
//!   While an agent's change waits on the live day, a recording takes the live
//!   list, as it does the trading lock's rules, and what an agent loosened waits
//!   there too. A recording's day refuses no change, so to stay within
//!   [`super::saved::MAX_WATCHED`] it lets the ones taken off go early.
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

use quantick_engine::civil::{TzOffset, parse_iso_date};
use quantick_indicators::InputValue;
use quantick_indicators::javascript::{JsError, LockAnswer, LockAsk, LockDeclaration, LockReply};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::account::SCRIPT_LOCK;
use quantick_paper::plugin_api::notices::YesNo;
use quantick_paper::plugin_api::{Answer, Ask, Entry, Reason, Route};
use quantick_paper::trading_lock::{EditDay, LockHandle};
use quantick_stores::watched_locks::{AgentInput, CountsToday, DayEnd, SavedLock};
use rust_decimal::Decimal;

use super::inputs::{InputChange, LockInputs, renamed};
use super::saved::LOST_LIST;
use super::{LATE, NOT_ASKED, NOT_RUN, no_asset};
pub use chart::ChartLocks;
use day::{DayList, Free, Held};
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
    fn name(&self) -> String {
        let title = match &self.loaded {
            Ok((declaration, _)) => &declaration.title,
            Err(_) => &self.saved.script,
        };
        let asset = self.saved.asset.as_ref();
        asset.map_or_else(|| title.clone(), |asset| format!("{title} ({asset})"))
    }

    /// Whether both are one row on the same asset with the same script.
    fn same_row(&self, other: &Self) -> bool {
        let of = |lock: &Self| {
            (
                lock.saved.id.clone(),
                lock.saved.script.clone(),
                lock.saved.asset.clone(),
            )
        };
        of(self) == of(other)
    }

    /// Whether it is asked about an order on `asset`, which may not be known.
    fn fits(&self, asset: Option<&str>) -> bool {
        fits(self.saved.asset.as_deref(), asset)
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
        let (_, inputs) = self.loaded.as_ref().map_err(Clone::clone)?;
        match (&self.saved.asset, asset) {
            (Some(_), None) => Err(no_asset()),
            _ => Ok(inputs.values.clone()),
        }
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
    /// The account it was for.
    pub route: Route,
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

/// A change of the list.
#[derive(Default)]
pub(super) struct Edit<'a> {
    /// An agent's, not the trader's.
    pub by_agent: bool,
    /// The row it stops, has count or no more, or gives a text.
    pub lock: Option<&'a str>,
    /// The inputs it sets, and of which row.
    pub inputs: Option<(&'a str, &'a [InputChange])>,
}

impl<'a> Edit<'a> {
    /// One of the whole lock `script`.
    pub const fn of(script: &'a str, by_agent: bool) -> Self {
        Self {
            by_agent,
            lock: Some(script),
            inputs: None,
        }
    }

    /// The lock it changes.
    pub fn script(&self) -> Option<&'a str> {
        self.lock.or(self.inputs.map(|(script, _)| script))
    }

    /// The inputs the trader sets.
    fn free(&self) -> Free<'a> {
        self.inputs.filter(|_| !self.by_agent)
    }
}

struct Lists {
    wanted: Vec<Rc<CountingLock>>,
    /// The last change that waits is an agent's.
    by_agent: bool,
    /// What an agent changed last, on the live date.
    agent: Held,
    live: DayList,
    /// The lock whose day is the live one.
    live_lock: Option<LockHandle>,
    now_ms: i64,
    /// Where the live date ends, in the latest of the time zones told on it.
    day_end: Option<DayEnd>,
    /// The zone told now ends it sooner than that.
    zone_moved: bool,
    /// A change that waited took effect, or the time zone moved, and the file does
    /// not say so yet.
    unsaved: bool,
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
                agent: Held::default(),
                live: DayList::default(),
                live_lock: None,
                now_ms: 0,
                day_end: None,
                zone_moved: false,
                unsaved: false,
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
                for input in today.agent {
                    let of = lists.agent.inputs.entry(input.script).or_default();
                    of.insert(input.name);
                }
                lists.agent.locks = today.agent_locks.into_iter().collect();
                // A list from before it was kept waits for a later date alone.
                let date = &today.date;
                let before = (!date.is_empty()).then(|| DayEnd {
                    date: date.clone(),
                    ms: i64::MIN,
                });
                lists.day_end.clone_from(&today.agent_until);
                lists.agent.until = today.agent_until.or(before);
                DayList::kept(today.date, locks)
            }
            None => DayList::kept(String::new(), wanted.clone()),
        };
        lists.wanted = wanted;
        lists.live.prepare(self.runtime);
    }

    /// The live day is `lock`'s, and it is `now_ms` in the time zone `zone`. Call it
    /// once a tick, after `lock` was told the time.
    pub fn follow_live(&self, lock: &LockHandle, now_ms: i64, zone: TzOffset) {
        self.now_ms.set(now_ms);
        let mut lists = self.lists.borrow_mut();
        if !lists.is_live(lock) {
            lists.live_lock = Some(lock.clone());
        }
        lists.tell(now_ms, zone);
        lists.follow_live(None);
        lists.live.prepare(self.runtime);
    }

    /// What the live day would count besides `wanted`, were that the list from
    /// now on: nothing changes yet.
    pub(super) fn today(
        &self,
        wanted: &[Rc<CountingLock>],
        edit: &Edit<'_>,
    ) -> Option<CountsToday> {
        let lists = self.lists.borrow();
        let day = lists.live_day();
        let agent = lists.held_after(wanted, edit);
        let locks = lists.live.after(wanted, &day, &agent, edit.free());
        let zone_moved = lists.zone_moved && !locks.is_empty();
        (zone_moved || !same(&locks, wanted)).then(|| CountsToday {
            date: day.date.unwrap_or_else(|| lists.live.date().to_owned()),
            by_agent: edit.script().map_or(lists.by_agent, |_| edit.by_agent),
            // Without it an older build can still read the list.
            agent_until: (zone_moved || !agent.is_empty())
                .then(|| later(agent.until, lists.day_end.clone()))
                .flatten(),
            agent_locks: agent.locks.into_iter().collect(),
            agent: (agent.inputs.into_iter())
                .flat_map(|(script, inputs)| {
                    inputs.into_iter().map(move |name| AgentInput {
                        script: script.clone(),
                        name,
                    })
                })
                .collect(),
            locks: locks.iter().map(|lock| lock.saved.clone()).collect(),
        })
    }

    /// Whether the live day's session date was told in this run.
    pub(super) fn dated(&self) -> bool {
        self.lists.borrow().live_day().date.is_some()
    }

    /// Where the live date ends, once it was told in this run.
    pub(super) fn day_end(&self) -> Option<DayEnd> {
        let lists = self.lists.borrow();
        let date = lists.live_day().date?;
        lists.day_end.clone().filter(|end| end.date == date)
    }

    /// Whether the session date ending at `end` is over on the live day.
    pub(super) fn over(&self, end: &DayEnd) -> bool {
        let lists = self.lists.borrow();
        day::over(end, &lists.live_day(), lists.now_ms)
    }

    /// Want `wanted` from now on, which `edit` made of the last list.
    pub(super) fn want(&self, wanted: Vec<Rc<CountingLock>>, edit: &Edit<'_>) {
        self.changes.update(|changes| changes + 1);
        let mut lists = self.lists.borrow_mut();
        lists.agent = lists.held_after(&wanted, edit);
        lists.wanted = wanted;
        if edit.script().is_some() {
            lists.by_agent = edit.by_agent;
        }
        lists.follow_live(edit.free());
        lists.unsaved = false;
        lists.live.prepare(self.runtime);
    }

    /// Whether the file misses what the day did since the last take or change.
    pub(super) fn take_unsaved(&self) -> bool {
        std::mem::take(&mut self.lists.borrow_mut().unsaved)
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

    /// The meter the row `id` answered in that look.
    #[must_use]
    pub fn meter(&self, id: &str) -> Option<[f64; 2]> {
        self.standing.borrow().meter(id)
    }

    /// Whether a look at what stands is under way.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn looking(&self) -> bool {
        self.standing.borrow().looking()
    }

    /// Whether what was last asked of the row `id` starts with the next session
    /// date: today it counts, or does not, as it did.
    #[must_use]
    pub fn waits(&self, id: &str) -> bool {
        let lists = self.lists.borrow();
        let live = lists.live.locks().filter(|lock| lock.saved.id == id);
        let mut live = live.map(|lock| &lock.saved);
        let wanted = (lists.wanted.iter()).find(|lock| lock.saved.id == id);
        match (live.next(), wanted) {
            (Some(one), Some(wanted)) => !one.same(&wanted.saved) || live.next().is_some(),
            (one, wanted) => one.is_some() || wanted.is_some(),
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

    fn follow_live(&mut self, free: Free<'_>) {
        let waited = self.waits();
        let day = self.live_day();
        if self.agent.over(&day, self.now_ms) {
            self.agent = Held::default();
        }
        if !self.agent.is_empty() && self.agent.until.is_none() {
            self.agent.until.clone_from(&self.day_end);
        }
        self.live.follow(&self.wanted, &day, &self.agent, free);
        self.unsaved |= waited && !self.waits();
    }

    /// It is `now_ms`, in the time zone `zone`.
    fn tell(&mut self, now_ms: i64, zone: TzOffset) {
        self.now_ms = now_ms;
        let date = self.live_day().date;
        let Some((date, day)) = date.and_then(|date| {
            let day = parse_iso_date(&date)?;
            Some((date, day))
        }) else {
            return;
        };
        let ms = day.end_ms(zone);
        let latest = (self.day_end.as_ref()).map_or(ms, |end| end.ms.max(ms));
        self.day_end = Some(DayEnd { date, ms: latest });
        let moved = latest > ms;
        // Kept at once, for a restart before anything else is.
        self.unsaved |= moved && !self.zone_moved && self.live.locks().next().is_some();
        self.zone_moved = moved;
    }

    /// What an agent changed last, once `edit` made `wanted` the list. What the
    /// trader changes is his again, and a lock that neither counts nor is wanted
    /// is forgotten. Each input goes by the name `wanted`'s text gives it.
    fn held_after(&self, wanted: &[Rc<CountingLock>], edit: &Edit<'_>) -> Held {
        let mut agent = self.agent.clone();
        let counts = |script: &str| self.live.locks().any(|lock| lock.saved.id == script);
        if let Some(script) = edit.lock {
            if edit.by_agent {
                agent.locks.insert(script.to_owned());
            } else {
                agent.locks.remove(script);
            }
        }
        agent.locks.retain(|script| counts(script));
        let held = &mut agent.inputs;
        for lock in wanted {
            if let Some(inputs) = held.get_mut(&lock.saved.id)
                && let Ok((declaration, _)) = &lock.loaded
            {
                let named = std::mem::take(inputs).into_iter();
                inputs.extend(named.map(|name| renamed(declaration, &name)));
            }
        }
        if let Some((script, changes)) = edit.inputs {
            let of = held.entry(script.to_owned()).or_default();
            for change in changes {
                if edit.by_agent {
                    of.insert(change.name.clone());
                } else {
                    of.remove(&change.name);
                }
            }
        }
        held.retain(|script, inputs| {
            let wanted = || wanted.iter().any(|lock| lock.saved.id == *script);
            !inputs.is_empty() && (counts(script) || wanted())
        });
        if agent.is_empty() {
            agent.until = None;
        } else if edit.by_agent {
            // The later of two: the time zone may have changed in between.
            agent.until = later(agent.until, self.day_end.clone());
        }
        agent
    }

    /// The list a recording's day starts with.
    fn for_recordings(&self) -> Vec<Rc<CountingLock>> {
        if self.by_agent && self.waits() {
            self.live.locks().cloned().collect()
        } else {
            let quiet = EditDay {
                date: None,
                takes_edits: true,
            };
            (self.live).after(&self.wanted, &quiet, &self.agent, None)
        }
    }
}

fn later(one: Option<DayEnd>, other: Option<DayEnd>) -> Option<DayEnd> {
    one.into_iter().chain(other).max_by_key(|end| end.ms)
}

/// Whether a row on `own` is asked about an order on `asset`: one for every
/// asset always, and one of an asset also while the order's is not known.
pub(super) fn fits(own: Option<&str>, asset: Option<&str>) -> bool {
    own.is_none_or(|own| asset.is_none_or(|asset| own == asset))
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
            let why = no_answer(&counted.lock.name(), fault, entry.is_some());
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
        "no new entries; closing and reducing work"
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
         trade.lock.script.stop; a change after a trade today, or by an agent, starts tomorrow"
    )
}

#[cfg(test)]
#[path = "counting_tests.rs"]
mod tests;
