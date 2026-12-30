//! One chart's place at the counting locks: the door its account asks
//! ([`OrderLocks`]), the prints a lock reads bars from and the days of the
//! recordings it plays.
//!
//! Contract: the prints are the chart's as [`ChartLocks::hold`] last found them,
//! of one market and one trading lock's day; an order on another reads no bars of
//! theirs. Between two calls nothing is copied but the prints that are new, and
//! while no lock reads bars nothing at all. Whether one does is looked up once a
//! tick and after a change of the list, as are the locks of the recording it
//! plays, whose engines are begun there too, before the first order; any other
//! print ([`ChartLocks::hold`]) looks nothing up. The last two
//! recordings' days are kept, so a jump ahead goes on with its own; a jump back
//! is a new day.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use quantick_chart::state::ChartState;
use quantick_indicators::javascript::{
    JsError, LockAsk, LockReply, Missing, QUESTION_LIMIT, ask_together,
};
use quantick_paper::account::{Became, LockQuestion, OrderLocks};
use quantick_paper::plugin_api::notices::{Reply, YesNo};
use quantick_paper::plugin_api::{Answer, Failure, Question, Route};
use quantick_paper::trading_lock::LockHandle;
use quantick_trading::VenueEvent;
use rust_decimal::Decimal;

use super::day::{DayList, Held, InForce, Replies};
use super::standing::{About, StandingAnswer};
use super::{Counted, CountingLock, CountingLocks, Decided, Lists, Outcome, strictest};
use crate::lock_watch::bars::Prints;
use crate::lock_watch::facts;
use crate::lock_watch::saved::MAX_WATCHED;

/// The recordings' days kept: the one played and the one a jump left.
const RECORDINGS: usize = 2;

/// One chart's place. See the module docs.
pub struct ChartLocks {
    all: Rc<CountingLocks>,
    number: u64,
    chart: RefCell<Chart>,
    /// The one used last stands last.
    recordings: RefCell<Vec<(LockHandle, DayList)>>,
}

/// What the chart held when it was last told.
#[derive(Default)]
struct Chart {
    symbol: String,
    /// The trading lock its simulator answered to then.
    day: Option<LockHandle>,
    step: Option<Decimal>,
    /// The [`CountingLocks::changes`] it was told under.
    changes: u64,
    /// A lock read bars then.
    reads: bool,
    prints: Prints,
}

impl std::fmt::Debug for ChartLocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChartLocks").finish_non_exhaustive()
    }
}

impl ChartLocks {
    pub(super) fn new(all: Rc<CountingLocks>, number: u64) -> Self {
        Self {
            all,
            number,
            chart: RefCell::default(),
            recordings: RefCell::default(),
        }
    }

    /// Whether no lock counts; what the chart held is forgotten then, so none
    /// that counts later takes it for the present.
    pub fn idle(&self) -> bool {
        if self.any() {
            return false;
        }
        let changes = self.all.changes.get();
        let mut chart = self.chart.borrow_mut();
        if chart.day.is_some() || chart.changes != changes {
            *chart = Chart {
                changes,
                ..Chart::default()
            };
        }
        true
    }

    /// The chart holds `state` of `symbol` now, a market traded in steps of
    /// `step`, and its simulator answers to `day`.
    pub fn tell(
        &self,
        symbol: &str,
        step: Option<Decimal>,
        day: Option<&LockHandle>,
        state: &ChartState,
    ) {
        let lists = self.all.lists.borrow();
        let known = lists.live_lock.is_some();
        if let Some(day) = day.filter(|day| known && !lists.is_live(day)) {
            self.on_recording(&lists, day, |list| list.prepare(self.all.runtime));
        }
        let reads = self.reads_bars();
        let mut chart = self.chart.borrow_mut();
        (chart.changes, chart.reads) = (self.all.changes.get(), reads);
        drop(chart);
        self.hold(symbol, step, day, state);
    }

    /// Whether the list changed since [`Self::tell`].
    pub fn out_of_date(&self) -> bool {
        self.chart.borrow().changes != self.all.changes.get()
    }

    /// Whether a lock counted at the last [`Self::tell`].
    pub fn told(&self) -> bool {
        self.chart.borrow().day.is_some()
    }

    /// What the chart holds now, as [`Self::tell`] says it, for the locks it
    /// found then.
    pub fn hold(
        &self,
        symbol: &str,
        step: Option<Decimal>,
        day: Option<&LockHandle>,
        state: &ChartState,
    ) {
        let mut chart = self.chart.borrow_mut();
        if chart.symbol != symbol {
            symbol.clone_into(&mut chart.symbol);
        }
        chart.step = step;
        chart.day = day.cloned();
        if chart.reads {
            (chart.prints).follow(state.trades(), state.print_ranges());
        } else {
            chart.prints = Prints::default();
        }
    }

    /// `with` the list of the recording's day `day`, which follows `lists` first.
    fn on_recording<T>(
        &self,
        lists: &Lists,
        day: &LockHandle,
        with: impl FnOnce(&mut DayList) -> T,
    ) -> T {
        let mut recordings = self.recordings.borrow_mut();
        let known = recordings.iter().position(|(known, _)| known.same(day));
        // A jump has a day of its own until it lands: the one it left, used
        // last, outlives any number of them.
        let entry = known.map_or_else(
            || (day.clone(), DayList::default()),
            |at| recordings.remove(at),
        );
        if recordings.len() == RECORDINGS {
            recordings.remove(0);
        }
        let at = recordings.len();
        recordings.push(entry);
        let (_, list) = &mut recordings[at];
        let wanted = lists.for_recordings();
        list.follow(&wanted, &day.edit_day(), &Held::default(), None);
        list.make_room(&wanted, MAX_WATCHED);
        with(list)
    }

    /// The locks an order here is asked at on `day`, the live one or a
    /// recording's.
    #[must_use]
    pub fn in_force(&self, day: &LockHandle) -> Vec<Rc<CountingLock>> {
        let lists = self.all.lists.borrow();
        let locks = |list: &DayList| list.locks().cloned().collect();
        if lists.live_lock.is_none() || lists.is_live(day) {
            locks(&lists.live)
        } else {
            self.on_recording(&lists, day, |list| locks(list))
        }
    }

    /// Whether a lock counts on the live day, on a recording's here, or will.
    fn any(&self) -> bool {
        let recordings = self.recordings.borrow();
        let mut lists = recordings.iter();
        self.all.any() || lists.any(|(_, list)| list.locks().next().is_some())
    }

    /// Whether any of them reads bars.
    fn reads_bars(&self) -> bool {
        let recordings = self.recordings.borrow();
        let mut played = recordings.iter().flat_map(|(_, list)| list.locks());
        self.all.reads_bars() || played.any(|lock| lock.reads_bars())
    }

    /// `order` as `locks` read it on `day`, with every bar any of them reads.
    fn facts<'a>(
        &self,
        order: LockQuestion,
        day: &LockHandle,
        locks: impl Iterator<Item = &'a Rc<CountingLock>>,
    ) -> LockAsk {
        let chart = self.chart.borrow();
        let here = chart.symbol == order.symbol
            && (chart.day.as_ref()).is_some_and(|known| known.same(day));
        let mut ask = facts::ask(order, chart.step.filter(|_| here));
        for (timeframe, (interval_ms, most)) in reads(locks) {
            let bars = if here {
                chart.prints.newest(interval_ms, most)
            } else {
                Err(Missing::new("the chart's prints are read a moment later"))
            };
            ask.bars.insert(timeframe, bars);
        }
        ask
    }

    fn about(&self, day: &LockHandle) -> About {
        About {
            chart: self.number,
            symbol: self.chart.borrow().symbol.clone(),
            day: day.clone(),
        }
    }

    /// Ask the locks in force on `day` what stands against any entry, once a
    /// look is due ([`super::standing`]). `question` holds the facts, without an
    /// order; `None`, no lock is asked about this chart's orders.
    pub fn look(&self, day: &LockHandle, question: impl FnOnce() -> Option<LockQuestion>) {
        let lists = self.all.lists.borrow();
        let asked = |list: &DayList| -> (Vec<_>, Replies) {
            let stands = list.locks().filter(|lock| lock.stands());
            (stands.cloned().collect(), list.replies().clone())
        };
        let (locks, replies) = if lists.is_live(day) {
            asked(&lists.live)
        } else if lists.live_lock.is_some() {
            self.on_recording(&lists, day, |list| asked(list))
        } else {
            return;
        };
        // Asked out here: the question looks the recordings' lists up again.
        let facts = || Some(self.facts(question()?, day, locks.iter()));
        let (hints, now_ms) = (self.all.hints, self.all.now_ms.get());
        let mut standing = self.all.standing.borrow_mut();
        standing.look(hints, self.about(day), (&locks, &replies), facts, now_ms);
    }

    /// The trader answered `asked`, a question of a lock on `day`.
    pub fn replied(&self, asked: &YesNo, reply: Reply, day: &LockHandle) {
        let time = (day.told_time()).map_or_else(|_| String::new(), |time| time.to_string());
        let reply = LockReply {
            id: asked.id.clone(),
            reply,
            time,
        };
        let mut lists = self.all.lists.borrow_mut();
        if lists.is_live(day) {
            lists.live.replied(&asked.by, reply);
        } else {
            self.on_recording(&lists, day, |list| list.replied(&asked.by, reply));
        }
    }

    /// Each lock asked what stands against any entry on `day`, and what it said;
    /// `None`, nothing yet.
    pub fn stood(&self, day: &LockHandle) -> Vec<(Rc<CountingLock>, Option<StandingAnswer>)> {
        self.all.standing.borrow().said(&self.about(day))
    }

    /// Ask every lock of `list` about `order`.
    fn ask(
        &self,
        list: &mut DayList,
        question: &Question<'_>,
        order: &LockQuestion,
        day: &LockHandle,
        replay: bool,
    ) -> Answer {
        let (runtime, clock) = (self.all.runtime, self.all.clock);
        let started = clock();
        list.prepare(runtime);
        list.tell_replies();
        let replies = list.replies().clone();
        let ask = self.facts(order.clone(), day, list.locks());
        let asset = ask.asset.as_deref().ok().map(str::to_owned);
        let asked = |held: &&mut InForce| held.lock.fits(asset.as_deref());
        let mut locks: Vec<Counted> = (list.each().filter(asked))
            .map(|held| {
                let inputs = held.lock.inputs_on(asset.as_deref());
                let fault = (held.fault.clone()).or(inputs.as_ref().err().cloned());
                let replies = replies.get(&held.lock.saved.script).cloned();
                Counted {
                    lock: Rc::clone(&held.lock),
                    inputs: inputs.ok(),
                    answer: Err(fault.unwrap_or_else(not_begun)),
                    spent: None,
                    replies: replies.unwrap_or_default(),
                }
            })
            .collect();
        if locks.is_empty() {
            return Answer::Pass;
        }
        let before = clock().saturating_duration_since(started);
        let engines = (list.each().filter(asked).zip(&mut locks)).filter_map(|(held, counted)| {
            let InForce { engine, fault, .. } = held;
            let engine = engine.as_mut().filter(|_| fault.is_none())?;
            engine.set_inputs(counted.inputs.as_ref()?);
            Some((engine, counted))
        });
        let (engines, asked): (Vec<_>, Vec<_>) = engines.unzip();
        let engines = engines.into_iter().map(|engine| (engine, &ask)).collect();
        let answers = ask_together(engines, QUESTION_LIMIT.saturating_sub(before), clock);
        for (counted, (answer, spent)) in asked.into_iter().zip(answers) {
            (counted.answer, counted.spent) = (answer, Some(before + spent));
        }
        // The next order may come before the next tick.
        list.prepare(runtime);
        let answer = strictest(&locks, question.ask);
        let outcome = if matches!(answer, Answer::Refuse(_)) {
            Outcome::Refused
        } else {
            Outcome::NotSent
        };
        self.all.decided.borrow_mut().push(Decided {
            order: (self.number, order.id),
            utc_ms: self.all.now_ms.get(),
            replay,
            ask,
            locks,
            answer: answer.clone(),
            outcome,
        });
        answer
    }
}

/// The bars `locks` read between them: each timeframe once, with its
/// interval and as many as the one that reads most.
fn reads<'a>(locks: impl Iterator<Item = &'a Rc<CountingLock>>) -> BTreeMap<String, (i64, usize)> {
    let mut reads = BTreeMap::new();
    let declared = locks.filter_map(|lock| lock.loaded.as_ref().ok());
    for read in declared.flat_map(|(declaration, _)| &declaration.reads) {
        let (_, most) = (reads.entry(read.timeframe.clone())).or_insert((read.interval_ms, 0));
        *most = read.bars.max(*most);
    }
    reads
}

fn not_begun() -> JsError {
    JsError {
        code: crate::lock_watch::NOT_RUN,
        line: None,
        message: "no engine was begun for it".to_owned(),
    }
}

impl OrderLocks for ChartLocks {
    fn asks(&self, route: Route) -> bool {
        route == Route::Sim && self.any()
    }

    fn standing(&self, day: &LockHandle) -> Answer {
        self.all.standing.borrow().word(&self.about(day))
    }

    fn judge(
        &self,
        question: &Question<'_>,
        order: &LockQuestion,
        day: &LockHandle,
    ) -> Result<Answer, Failure> {
        let mut lists = self.all.lists.borrow_mut();
        if lists.is_live(day) {
            lists.follow_live(None);
            return Ok(self.ask(&mut lists.live, question, order, day, false));
        }
        Ok(self.on_recording(&lists, day, |list| {
            self.ask(list, question, order, day, true)
        }))
    }

    fn became(&self, order: u64, what: Became<'_>) {
        let mut decided = self.all.decided.borrow_mut();
        let mut newest = decided.iter_mut().rev();
        let Some(decided) = newest.find(|decided| decided.order == (self.number, order)) else {
            return;
        };
        decided.outcome = match what {
            Became::Refused(why) => Outcome::RefusedAfter(why.sentence.clone()),
            Became::Sent { quantity, events } => {
                // One rung's stop goes with the whole position's quantity.
                let quantity = quantity.min(decided.ask.quantity);
                let rejected = events.iter().find_map(|event| match event {
                    VenueEvent::Rejected(why) => Some(why.to_string()),
                    _ => None,
                });
                rejected.map_or(Outcome::Sent(quantity), |why| {
                    Outcome::Rejected(quantity, why)
                })
            }
        };
    }
}
