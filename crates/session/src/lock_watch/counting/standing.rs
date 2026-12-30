//! What the counting locks say stands against any new entry now, asked without
//! an order: what the entry buttons show.
//!
//! # Contract
//!
//! - **A hint, never the gate.** No order reads it, and every order is asked
//!   about as if it were not there.
//! - **Off the caller's thread, one job at a time**, over every lock that
//!   declares it, on an engine whose stuck scripts are counted apart, so none can
//!   keep the locks an order asks from loading.
//! - **At most once a second**, by the time the host tells, and a script runs
//!   only when a fact it read changed ([`LockScript::stands`]).
//! - **It is about one chart, one market and one trading lock's day**
//!   ([`About`]), the last looked at; another starts with nothing.
//! - **No answer holds nothing**: a fault, or a job that is not done a second
//!   later. A lock that ran out of time [`MAX_TIMEOUTS`] times in a row is not
//!   asked again until it is changed; one that spent its budget of work, not for
//!   a minute, as its next run most likely spends all of it too.

use std::rc::Rc;
use std::sync::Arc;

use quantick_indicators::javascript::{Detached, JsError, LockAnswer, LockAsk, LockScript, Stood};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::plugin_api::{Answer, Ask};
use quantick_paper::trading_lock::LockHandle;

use super::day::Replies;
use super::{Counted, CountingLock, strictest};
use crate::lock_watch::{MAX_TIMEOUTS, NOT_ASKED, OUT_OF_FUEL, after};

/// The least time between two looks, in milliseconds.
const EVERY_MS: u64 = 1_000;

/// The least time until a lock that spent its budget of work is asked again.
const SPENT_WAIT_MS: u64 = 60_000;

/// A chart, by its number and market, and the day its simulator answers to.
#[derive(Clone)]
pub(super) struct About {
    pub chart: u64,
    pub symbol: String,
    pub day: LockHandle,
}

impl About {
    fn same(&self, other: &Self) -> bool {
        self.chart == other.chart && self.symbol == other.symbol && self.day.same(&other.day)
    }
}

/// One lock that declares it, and what it said last.
struct Kept {
    lock: Rc<CountingLock>,
    stood: Option<Stood>,
    /// Time-outs in a row.
    timeouts: u32,
    /// When it last spent its budget of work, and the fault that said so.
    spent: Option<(i64, JsError)>,
}

impl Kept {
    /// Whether it is asked at `now_ms`.
    fn asked(&self, now_ms: i64) -> bool {
        let waited = |(spent, _): &(i64, _)| now_ms.abs_diff(*spent) >= SPENT_WAIT_MS;
        self.timeouts < MAX_TIMEOUTS && self.spent.as_ref().is_none_or(waited)
    }
}

/// The job under way.
struct Look {
    job: Detached<Said>,
    asked: Vec<Rc<CountingLock>>,
    /// When it began.
    from_ms: i64,
    /// The next look came first: only its time-outs and spent work count.
    late: bool,
}

/// What each lock said, in the order asked.
type Said = Vec<Stood>;

#[derive(Default)]
pub(super) struct Standing {
    about: Option<About>,
    /// The chart's, as last asked about.
    asset: Option<String>,
    kept: Vec<Kept>,
    running: Option<Look>,
    looked_ms: Option<i64>,
}

impl Standing {
    /// Take what came in, and begin the next look at `locks` once one is due.
    /// `facts` are built only then; `None`, nothing is asked about this chart's
    /// orders. The locks come with the answers to their questions so far. It is
    /// `now_ms`.
    pub fn look(
        &mut self,
        runtime: &'static dyn ScriptRuntime,
        about: About,
        (locks, replies): (&[Rc<CountingLock>], &Replies),
        facts: impl FnOnce() -> Option<LockAsk>,
        now_ms: i64,
    ) {
        if !(self.about.as_ref()).is_some_and(|known| known.same(&about)) {
            self.forget();
            self.kept.iter_mut().for_each(|kept| kept.spent = None);
            self.about = Some(about);
        }
        (self.kept).retain(|kept| locks.iter().any(|lock| Rc::ptr_eq(lock, &kept.lock)));
        if let Some(look) = self.running.take() {
            match look.job.take() {
                Some(said) => self.keep(&look, said),
                None => self.running = Some(look),
            }
        }
        // Set back, the clock says nothing of when the last look was.
        let due = |last: i64| now_ms.abs_diff(last) >= EVERY_MS;
        if locks.is_empty() || !self.looked_ms.is_none_or(due) {
            return;
        }
        self.looked_ms = Some(now_ms);
        if let Some(look) = &mut self.running {
            // What was said before is about facts of a second ago.
            look.late = true;
            self.kept.iter_mut().for_each(|kept| kept.stood = None);
            return;
        }
        let Some(ask) = facts() else {
            self.forget();
            return;
        };
        for lock in locks {
            if !self.kept.iter().any(|kept| Rc::ptr_eq(&kept.lock, lock)) {
                self.kept.push(Kept {
                    lock: Rc::clone(lock),
                    stood: None,
                    timeouts: 0,
                    spent: None,
                });
            }
        }
        let asset = ask.asset.as_deref().ok();
        self.asset = asset.map(str::to_owned);
        let asked = (self.kept.iter()).filter(|kept| kept.asked(now_ms) && kept.lock.fits(asset));
        let (asked, scripts): (Vec<_>, Vec<_>) = asked
            .filter_map(|kept| {
                let (declaration, _) = kept.lock.loaded.as_ref().ok()?;
                let inputs = kept.lock.inputs_on(ask.asset.as_deref().ok()).ok()?;
                let source = Arc::clone(&kept.lock.source);
                let replies = replies.get(&kept.lock.saved.script).cloned();
                let script = (
                    source,
                    declaration.clone(),
                    inputs,
                    kept.stood.clone(),
                    replies.unwrap_or_default(),
                );
                Some((Rc::clone(&kept.lock), script))
            })
            .unzip();
        if asked.is_empty() {
            return;
        }
        let job = Detached::start(runtime, Vec::new, move |progress| {
            let mut said = Vec::with_capacity(scripts.len());
            for (source, declaration, inputs, last, replies) in scripts {
                if progress.cancelled() {
                    break;
                }
                let mut script = LockScript::declared(runtime, &source, declaration);
                script.set_inputs(&inputs);
                script.tell_replies(&replies);
                said.push(script.stands(&ask, last));
            }
            Some(said)
        });
        self.running = Some(Look {
            job,
            asked,
            from_ms: now_ms,
            late: false,
        });
    }

    /// Keep what `look` came to, for the locks still in force.
    fn keep(&mut self, look: &Look, said: Said) {
        let mut said = said.into_iter();
        for lock in &look.asked {
            // Fewer than were asked: the job ended early, and nothing was said.
            let stood = said.next();
            let mut kept = self.kept.iter_mut();
            if let Some(kept) = kept.find(|kept| Rc::ptr_eq(&kept.lock, lock)) {
                if let Some(stood) = &stood {
                    kept.timeouts = after(kept.timeouts, &stood.answer);
                    let fault = stood.answer.as_ref().err();
                    let spent = fault.filter(|fault| fault.code == OUT_OF_FUEL);
                    kept.spent = spent.map(|fault| (look.from_ms, fault.clone()));
                }
                kept.stood = stood.filter(|_| !look.late);
            }
        }
    }

    /// Nothing is known of any lock. The time of the last look stays, and which
    /// ones ran out of time or work.
    fn forget(&mut self) {
        self.running = None;
        self.asset = None;
        self.kept.iter_mut().for_each(|kept| kept.stood = None);
    }

    /// [`Self::newest`], when it is about `about`.
    pub fn said(&self, about: &About) -> Vec<(Rc<CountingLock>, Option<StandingAnswer>)> {
        if (self.about.as_ref()).is_some_and(|known| known.same(about)) {
            self.newest()
        } else {
            Vec::new()
        }
    }

    /// Each lock asked and what it said, `None` while it has not.
    pub fn newest(&self) -> Vec<(Rc<CountingLock>, Option<StandingAnswer>)> {
        let said = |kept: &Kept| {
            let tired = || {
                (kept.timeouts >= MAX_TIMEOUTS).then(|| {
                    Err(JsError {
                        code: NOT_ASKED,
                        line: None,
                        message: format!("it ran out of time {MAX_TIMEOUTS} times in a row"),
                    })
                })
            };
            let answer = kept.stood.as_ref().map(|stood| stood.answer.clone());
            // Until it is asked again, it is known to stop on its work.
            let spent = || kept.spent.as_ref().map(|(_, fault)| Err(fault.clone()));
            (Rc::clone(&kept.lock), tired().or(answer).or_else(spent))
        };
        self.here().map(said).collect()
    }

    /// Those of the chart's asset: one row moved is here twice for a day.
    fn here(&self) -> impl Iterator<Item = &Kept> {
        let asset = self.asset.as_deref();
        self.kept.iter().filter(move |kept| kept.lock.fits(asset))
    }

    /// The meter the row `id` last answered.
    pub fn meter(&self, id: &str) -> Option<[f64; 2]> {
        let kept = self.here().find(|kept| kept.lock.saved.id == id)?;
        kept.stood.as_ref()?.meter
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn looking(&self) -> bool {
        self.running.is_some()
    }

    /// What they come to together.
    pub fn word(&self, about: &About) -> Answer {
        let said = self.said(about).into_iter();
        let said = said.filter_map(|(lock, answer)| {
            Some(Counted {
                lock,
                inputs: None,
                answer: Ok(answer?.ok()?),
                spent: None,
                replies: Vec::new(),
            })
        });
        strictest(&said.collect::<Vec<_>>(), Ask::Standing)
    }
}

/// What a lock said stands against any entry, or why it said nothing.
pub type StandingAnswer = Result<LockAnswer, JsError>;
