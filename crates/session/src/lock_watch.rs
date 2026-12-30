//! The lock scripts being watched: each is asked about every new order and
//! loosened stop after it went, and what it would have answered is kept.
//!
//! # Contract
//!
//! - **It only reads.** An order is judged, sent and answered before its
//!   question gets here; nothing here holds an account, a venue or a lock, so
//!   no answer, fault or delay reaches one.
//! - **Asked elsewhere.** The script is loaded and asked on a job the engine
//!   detaches, one at a time; [`LockWatch::tick`] starts it and takes what it
//!   answered, and never waits. Only `load` runs it on the
//!   caller's thread, as every call that takes a script does, to refuse one
//!   that is no lock.
//! - **As it stood.** [`LockAsks::take`] runs before the next print is folded
//!   in and keeps the chart's prints as they are then ([`bars::Prints`]), so
//!   no script sees what came after the order.
//! - **Every question heard leaves an answer**, one that could not be asked
//!   included: it says why. [`MAX_WAITING`] orders wait at most. A tab closed
//!   before the next tick takes its last questions with it.
//! - **A change of the list holds from the next tick**: an order sent before it,
//!   in the same tick or still waiting to be asked about, may be asked about or
//!   not.
//! - **One order, one time limit** ([`QUESTION_LIMIT`]): the locks are asked
//!   about it at the same time, and an answer that is late is dropped and reads
//!   as a fault. So a stuck lock takes nothing from the others.
//! - **A lock that keeps running out of time is no longer asked**
//!   ([`MAX_TIMEOUTS`]) until it is watched again: a script stuck inside the
//!   engine holds a core. One that is only late ([`QUESTION_LIMIT`]) is not
//!   counted, as a busy machine makes any lock late.
//! - **A lock that counts** ([`counting`]) is asked about a simulator order
//!   before it goes, so the watch does not ask it again and keeps that answer
//!   ([`LockWatch::keep_counted`]). A broker's order it only watches.
//! - No lock watched, nothing here runs: the accounts record no question.
//!
//! Told the time; the clock an answer is timed by is handed in.

pub mod bars;
pub mod counting;
pub mod facts;
pub mod inputs;
pub mod saved;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use quantick_chart::state::ChartState;
use quantick_indicators::javascript::{
    Detached, JsError, LockAnswer, LockAsk, LockDeclaration, LockScript, Missing, QUESTION_LIMIT,
    ask_together,
};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::PaperAccount;
use quantick_paper::route::Route;

use bars::Prints;
use counting::{Decided, Outcome};
use inputs::LockInputs;

/// The answers kept; the oldest goes first.
pub const ANSWERS_KEPT: usize = 256;

/// The orders waiting to be asked about; each holds the chart's newest prints.
pub const MAX_WAITING: usize = 16;

/// The time-outs in a row after which a lock is no longer asked.
pub const MAX_TIMEOUTS: u32 = 3;

/// One order asked about, and what was known before it went.
#[derive(Debug, Clone)]
pub struct Asked {
    /// The question without its bars, which each lock names for itself.
    pub ask: LockAsk,
    pub route: Route,
    /// It was placed on a recording being played, not on a live market.
    pub replay: bool,
    prints: Prints,
}

/// The questions a tab took from its account, until the watch takes them.
#[derive(Debug, Default)]
pub struct LockAsks {
    waiting: Vec<Asked>,
    /// Questions the account dropped before they could be taken.
    lost: u64,
}

impl LockAsks {
    /// Take what `account` was asked since the last take, with the prints
    /// `chart` holds now. Call it before the next print is folded in.
    pub fn take(&mut self, account: &mut PaperAccount, chart: &ChartState, replay: bool) {
        let (questions, lost) = account.take_lock_questions();
        self.lost += lost;
        if questions.is_empty() {
            return;
        }
        let before = self.waiting.len();
        let step = account.symbol_money().map(|money| money.size_step);
        let prints = Prints::of(chart.trades(), chart.print_ranges());
        self.waiting
            .extend(questions.into_iter().map(|question| Asked {
                route: question.route,
                ask: facts::ask(question, step),
                replay,
                prints: prints.clone(),
            }));
        // The watch says of these that they were not asked, and never reads
        // their prints.
        let spare = self.waiting.len().saturating_sub(MAX_WAITING);
        for asked in &mut self.waiting[before.saturating_sub(MAX_WAITING)..spare] {
            asked.prints = Prints::default();
        }
    }
}

/// One lock script being watched: the text it had when it was enabled.
#[derive(Debug, Clone)]
pub struct WatchedLock {
    /// The row's own name.
    pub id: String,
    /// The file name of its script.
    pub script: String,
    /// The one asset it is on; `None`, every asset.
    pub asset: Option<String>,
    pub source: Arc<str>,
    pub declaration: LockDeclaration,
    pub inputs: LockInputs,
    /// Time-outs in a row; [`MAX_TIMEOUTS`] of them and it is no longer asked.
    pub timeouts: u32,
    /// Orders on the simulator are asked about before they go, not here.
    pub counts: bool,
}

impl WatchedLock {
    /// Whether the watch asks it about the order `asked`.
    fn asked_on(&self, asked: &Asked) -> bool {
        let asset = asked.ask.asset.as_deref().ok();
        !(self.counts && asked.route == Route::Sim) && counting::fits(self.asset.as_deref(), asset)
    }
}

/// What one lock would have answered about one order.
#[derive(Debug, Clone)]
pub struct Answered {
    /// Increasing from 1 for the session; never reused.
    pub sequence: u64,
    /// When the answer was taken, UTC milliseconds.
    pub utc_ms: i64,
    /// The row asked.
    pub row: String,
    /// The text it was watched with.
    pub source: Arc<str>,
    /// The question, with the bars this lock reads.
    pub ask: LockAsk,
    pub route: Route,
    pub replay: bool,
    /// The facts of it that were not known, each with its reason.
    pub missing: Vec<(String, Missing)>,
    pub answer: Result<LockAnswer, JsError>,
    /// The time from the order's question to every watched lock until this
    /// answer was taken, without loading; `None` when it did not load or was
    /// not asked.
    pub spent: Option<Duration>,
    /// What became of the order it counted for; `None` for one only watched.
    pub outcome: Option<Outcome>,
}

/// The watched locks, the questions waiting for them and their answers.
pub struct LockWatch {
    runtime: &'static dyn ScriptRuntime,
    clock: fn() -> Instant,
    locks: Vec<WatchedLock>,
    waiting: VecDeque<Asked>,
    running: Option<Detached<Vec<Answered>>>,
    answers: VecDeque<Answered>,
    last_sequence: u64,
    lost: u64,
}

impl LockWatch {
    /// Nothing watched yet: scripts will run on `runtime`, timed by `clock`.
    #[must_use]
    pub fn new(runtime: &'static dyn ScriptRuntime, clock: fn() -> Instant) -> Self {
        Self {
            runtime,
            clock,
            locks: Vec::new(),
            waiting: VecDeque::new(),
            running: None,
            answers: VecDeque::new(),
            last_sequence: 0,
            lost: 0,
        }
    }

    /// Whether an account should record its questions.
    #[must_use]
    pub fn watching(&self) -> bool {
        !self.locks.is_empty()
    }

    /// The watched locks, in the order they were enabled.
    #[must_use]
    pub fn locks(&self) -> &[WatchedLock] {
        &self.locks
    }

    /// `source`, to be known as `script`, with every input at its default; not
    /// watched yet.
    ///
    /// # Errors
    ///
    /// Why it does not load as a `lock()`.
    fn load(&self, script: &str, source: &str) -> Result<WatchedLock, JsError> {
        let declaration = LockScript::load(self.runtime, source)?
            .declaration()
            .clone();
        Ok(WatchedLock {
            id: script.to_owned(),
            script: script.to_owned(),
            asset: None,
            source: source.into(),
            inputs: LockInputs::defaults(&declaration),
            declaration,
            timeouts: 0,
            counts: false,
        })
    }

    /// Watch `lock` from the next tick on; the row of its id is replaced.
    fn put(&mut self, lock: WatchedLock) -> &WatchedLock {
        let at = self.at(&lock.id).unwrap_or(self.locks.len());
        if at == self.locks.len() {
            self.locks.push(lock);
        } else {
            self.locks[at] = lock;
        }
        &self.locks[at]
    }

    /// Stop watching the row `id`; whether it was watched. Its answers stay.
    fn stop(&mut self, id: &str) -> bool {
        let watched = self.at(id).map(|at| self.locks.remove(at)).is_some();
        if !self.watching() {
            self.waiting.clear();
        }
        watched
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.locks.iter().position(|lock| lock.id == id)
    }

    /// Take the questions of one tab.
    pub fn hear(&mut self, asks: &mut LockAsks) {
        self.lose(std::mem::take(&mut asks.lost));
        let locks = &self.locks;
        let watched = |asked: &Asked| locks.iter().any(|lock| lock.asked_on(asked));
        self.waiting.extend(asks.waiting.drain(..).filter(watched));
    }

    /// Keep the answers that are in and ask about what waits, on a job of its
    /// own. Told the time; call it once a tick, after every tab was heard.
    pub fn tick(&mut self, now_ms: i64) {
        if let Some(answers) = self.running.as_ref().and_then(Detached::take) {
            self.running = None;
            self.keep(answers, now_ms);
        }
        while self.waiting.len() > MAX_WAITING {
            let Some(asked) = self.waiting.pop_front() else {
                break;
            };
            let why = "too many orders were waiting to be asked about";
            let locks = (self.locks.iter()).filter(|lock| lock.asked_on(&asked));
            let answers = locks.map(|lock| not_asked(lock, &asked, why)).collect();
            self.keep(answers, now_ms);
        }
        if self.running.is_none() && !self.waiting.is_empty() {
            let asked: Arc<[Asked]> = self.waiting.drain(..).collect();
            let locks: Arc<[WatchedLock]> = self.locks.clone().into();
            let (runtime, clock) = (self.runtime, self.clock);
            let all = (Arc::clone(&asked), Arc::clone(&locks));
            let lost = move || {
                let pairs = all.0.iter().flat_map(|asked| {
                    let locks = (all.1.iter()).filter(|lock| lock.asked_on(asked));
                    locks.map(move |lock| not_asked(lock, asked, "its thread ended early"))
                });
                pairs.collect()
            };
            self.running = Some(Detached::start(runtime, lost, move |_| {
                Some(judge(runtime, clock, &locks, &asked))
            }));
        }
    }

    /// The kept answers with a sequence above `after`, oldest first.
    pub fn after(&self, after: u64) -> impl Iterator<Item = &Answered> {
        (self.answers.iter()).filter(move |answer| answer.sequence > after)
    }

    /// Keep what each counting lock said of the orders `decided`.
    pub fn keep_counted(&mut self, decided: &[Decided]) {
        for decided in decided {
            let answers = (decided.locks.iter()).map(|counted| {
                let mut ask = decided.ask.clone();
                ask.bars
                    .retain(|timeframe, _| counted.lock.reads(timeframe));
                Answered {
                    sequence: 0,
                    utc_ms: 0,
                    row: counted.lock.saved.id.clone(),
                    source: Arc::clone(&counted.lock.source),
                    missing: facts::missing(&ask),
                    ask,
                    route: Route::Sim,
                    replay: decided.replay,
                    answer: counted.answer.clone(),
                    spent: counted.spent,
                    outcome: Some(decided.outcome.clone()),
                }
            });
            self.keep(answers.collect(), decided.utc_ms);
        }
    }

    /// The questions that got no answer because they came too fast.
    #[must_use]
    pub fn lost(&self) -> u64 {
        self.lost
    }

    fn lose(&mut self, lost: u64) {
        if lost > 0 {
            self.lost += lost;
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LOCK_WATCH_QUESTIONS_LOST",
                lost,
                "orders went too fast for the watched locks to be asked about each"
            );
        }
    }

    fn keep(&mut self, answers: Vec<Answered>, now_ms: i64) {
        for mut answer in answers {
            self.last_sequence += 1;
            (answer.sequence, answer.utc_ms) = (self.last_sequence, now_ms);
            log(&answer);
            // Not one watched again since: that is another text, asked nothing yet.
            let mut locks = self.locks.iter_mut();
            if let Some(lock) = locks.find(|lock| Arc::ptr_eq(&lock.source, &answer.source))
                && answer.outcome.is_none()
            {
                lock.timeouts = after(lock.timeouts, &answer.answer);
            }
            if self.answers.len() == ANSWERS_KEPT {
                self.answers.pop_front();
            }
            self.answers.push_back(answer);
        }
    }
}

/// The code of a script that ran out of time.
const OUT_OF_TIME: &str = "JS_OUT_OF_TIME";

/// The code of a script that spent its budget of work.
const OUT_OF_FUEL: &str = "JS_OUT_OF_FUEL";

/// The code of a script the engine had no thread or core for.
pub const NOT_RUN: &str = "JS_HOST";

/// The code of a lock that did not answer an order's question in time.
const LATE: &str = "JS_LATE";

/// The code of an order a lock was not asked about.
pub const NOT_ASKED: &str = "LOCK_NOT_ASKED";

/// The time-outs in a row once `answer` came after `timeouts` of them.
fn after(timeouts: u32, answer: &Result<LockAnswer, JsError>) -> u32 {
    match answer {
        Err(fault) if fault.code == OUT_OF_TIME => timeouts + 1,
        // None of these says anything of the script itself.
        Err(fault) if [NOT_ASKED, NOT_RUN, LATE].contains(&fault.code) => timeouts,
        _ => 0,
    }
}

/// What `locks` say about each of `asked`, on the job's own thread: all of them
/// together about one order, within [`QUESTION_LIMIT`], then about the next.
fn judge(
    runtime: &'static dyn ScriptRuntime,
    clock: fn() -> Instant,
    locks: &[WatchedLock],
    asked: &[Asked],
) -> Vec<Answered> {
    let mut timeouts: Vec<u32> = locks.iter().map(|lock| lock.timeouts).collect();
    let mut scripts: Vec<Option<LockScript>> = locks.iter().map(|_| None).collect();
    let mut answers = Vec::with_capacity(asked.len() * locks.len());
    for asked in asked {
        let from = answers.len();
        // Loaded here, off every order's path, so only the asking is timed.
        for ((lock, script), timeouts) in locks.iter().zip(&mut scripts).zip(&timeouts) {
            if !lock.asked_on(asked) {
                continue;
            }
            if *timeouts >= MAX_TIMEOUTS {
                let why = format!("it ran out of time {MAX_TIMEOUTS} times in a row");
                answers.push(not_asked(lock, asked, &why));
                *script = None;
                continue;
            }
            let mut answered = not_asked(lock, asked, "");
            for read in &lock.declaration.reads {
                let bars = asked.prints.bars(read);
                answered.ask.bars.insert(read.timeframe.clone(), bars);
            }
            answered.missing = facts::missing(&answered.ask);
            let known = lock.asset.is_none() || asked.ask.asset.is_ok();
            let put = (known.then_some(()).ok_or_else(no_asset)).and_then(|()| {
                ready(runtime, lock, script)?.set_inputs(&lock.inputs.values);
                Ok(())
            });
            if let Err(fault) = put {
                answered.answer = Err(fault);
                *script = None;
            }
            answers.push(answered);
        }
        let scripts = scripts.iter_mut().zip(locks);
        let scripts = scripts.filter(|(_, lock)| lock.asked_on(asked));
        let mut put: Vec<_> = (scripts.zip(&mut answers[from..]))
            .filter_map(|((script, _), answered)| Some((script.as_mut()?, answered)))
            .collect();
        let questions = put.iter_mut();
        let questions = questions.map(|(script, answered)| (&mut **script, &answered.ask));
        let said = ask_together(questions.collect(), QUESTION_LIMIT, clock);
        for ((_, answered), (answer, spent)) in put.into_iter().zip(said) {
            (answered.answer, answered.spent) = (answer, Some(spent));
        }
        let timeouts = timeouts.iter_mut().zip(locks);
        let timeouts = timeouts.filter(|(_, lock)| lock.asked_on(asked));
        for ((timeouts, _), answered) in timeouts.zip(&answers[from..]) {
            *timeouts = after(*timeouts, &answered.answer);
        }
    }
    answers
}

/// Have `lock` in `script`, loaded and waiting for its next question.
fn ready<'a>(
    runtime: &'static dyn ScriptRuntime,
    lock: &WatchedLock,
    script: &'a mut Option<LockScript>,
) -> Result<&'a mut LockScript, JsError> {
    match script {
        Some(loaded) => {
            loaded.prepare()?;
            Ok(loaded)
        }
        None => Ok(script.insert(LockScript::load(runtime, &lock.source)?)),
    }
}

/// Why a row of one asset is not asked while the asset is not known.
fn no_asset() -> JsError {
    JsError {
        code: NOT_ASKED,
        line: None,
        message: "the chart has named no asset yet, and it is on one".to_owned(),
    }
}

/// The answer of a lock that was not asked about `asked`, for `why`.
fn not_asked(lock: &WatchedLock, asked: &Asked, why: &str) -> Answered {
    Answered {
        sequence: 0,
        utc_ms: 0,
        row: lock.id.clone(),
        source: Arc::clone(&lock.source),
        missing: facts::missing(&asked.ask),
        ask: asked.ask.clone(),
        route: asked.route,
        replay: asked.replay,
        answer: Err(JsError {
            code: NOT_ASKED,
            line: None,
            message: why.to_owned(),
        }),
        spent: None,
        outcome: None,
    }
}

/// One line in the run's log.
fn log(answered: &Answered) {
    let Answered {
        sequence,
        row,
        ask,
        route,
        replay,
        missing,
        answer,
        spent,
        outcome,
        ..
    } = answered;
    let (answer, words) = match answer {
        Ok(LockAnswer::Nothing) => ("nothing", String::new()),
        Ok(LockAnswer::Warn(why, _)) => ("warn", why.clone()),
        Ok(LockAnswer::Trim { quantity, reason }) => ("trim", format!("to {quantity}: {reason}")),
        Ok(LockAnswer::Refuse(why, _)) => ("refuse", why.clone()),
        Err(fault) => ("fault", fault.to_string()),
    };
    let missing: Vec<&str> = missing.iter().map(|(name, _)| name.as_str()).collect();
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = if outcome.is_some() { "LOCK_COUNT_ANSWER" } else { "LOCK_WATCH_ANSWER" },
        sequence,
        row,
        route = route.id(),
        replay,
        symbol = ask.symbol,
        kind = ?ask.kind,
        side = ?ask.side,
        quantity = %ask.quantity,
        answer,
        words,
        missing = missing.join(","),
        micros = spent.map(|spent| u64::try_from(spent.as_micros()).unwrap_or(u64::MAX)),
        outcome = outcome.as_ref().map(tracing::field::debug),
        "a lock script was asked about an order"
    );
}

#[cfg(test)]
#[path = "lock_watch_tests.rs"]
mod tests;
