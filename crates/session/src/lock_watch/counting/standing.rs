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
//! - **It is about one chart and one trading lock's day** ([`About`]), the last
//!   looked at; another starts with nothing.
//! - **No answer holds nothing**: a fault, or a job that is not done a second
//!   later. A lock that ran out of time [`MAX_TIMEOUTS`] times in a row is not
//!   asked again until it is changed.

use std::rc::Rc;
use std::sync::Arc;

use quantick_indicators::javascript::{Detached, JsError, LockAnswer, LockAsk, LockScript, Stood};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::plugin_api::{Answer, Ask};
use quantick_paper::trading_lock::LockHandle;

use super::{Counted, CountingLock, strictest};
use crate::lock_watch::{MAX_TIMEOUTS, NOT_ASKED, after};

/// The least time between two looks, in milliseconds.
const EVERY_MS: u64 = 1_000;

/// A chart, by its number, and the day its simulator answers to.
#[derive(Clone)]
pub(super) struct About {
    pub chart: u64,
    pub day: LockHandle,
}

impl About {
    fn same(&self, other: &Self) -> bool {
        self.chart == other.chart && self.day.same(&other.day)
    }
}

/// One lock that declares it, and what it said last.
struct Kept {
    lock: Rc<CountingLock>,
    stood: Option<Stood>,
    /// Time-outs in a row.
    timeouts: u32,
}

/// The job under way.
struct Look {
    job: Detached<Said>,
    asked: Vec<Rc<CountingLock>>,
    /// The next look came first: only its time-outs count.
    late: bool,
}

/// What each lock said, in the order asked; `None`, it was not asked.
type Said = Vec<Option<Stood>>;

#[derive(Default)]
pub(super) struct Standing {
    about: Option<About>,
    kept: Vec<Kept>,
    running: Option<Look>,
    looked_ms: Option<i64>,
}

impl Standing {
    /// Take what came in, and begin the next look at `locks` once one is due.
    /// `facts` are built only then; `None`, nothing is asked about this chart's
    /// orders. It is `now_ms`.
    pub fn look(
        &mut self,
        runtime: &'static dyn ScriptRuntime,
        about: About,
        locks: &[Rc<CountingLock>],
        facts: impl FnOnce() -> Option<LockAsk>,
        now_ms: i64,
    ) {
        if !(self.about.as_ref()).is_some_and(|known| known.same(&about)) {
            self.forget();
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
                });
            }
        }
        let scripts: Vec<_> = (self.kept.iter())
            .map(|kept| {
                let asked = (kept.timeouts < MAX_TIMEOUTS).then_some(&kept.lock)?;
                let (declaration, inputs) = asked.loaded.clone().ok()?;
                // A fault says nothing of the facts, so it is asked again.
                let last = kept.stood.clone().filter(|stood| stood.answer.is_ok());
                Some((Arc::clone(&asked.source), declaration, inputs, last))
            })
            .collect();
        if scripts.iter().all(Option::is_none) {
            return;
        }
        let asked = self.kept.iter().map(|kept| Rc::clone(&kept.lock)).collect();
        let job = Detached::start(runtime, Vec::new, move |progress| {
            let said = scripts.into_iter().map(|script| {
                let script = script.filter(|_| !progress.cancelled());
                let (source, declaration, inputs, last) = script?;
                let mut script = LockScript::declared(runtime, &source, declaration);
                script.set_inputs(&inputs);
                Some(script.stands(&ask, last))
            });
            Some(said.collect())
        });
        self.running = Some(Look {
            job,
            asked,
            late: false,
        });
    }

    /// Keep what `look` came to, for the locks still in force.
    fn keep(&mut self, look: &Look, said: Said) {
        let mut said = said.into_iter();
        for lock in &look.asked {
            // Fewer than were asked: the job ended early, and nothing was said.
            let stood = said.next().flatten();
            let mut kept = self.kept.iter_mut();
            if let Some(kept) = kept.find(|kept| Rc::ptr_eq(&kept.lock, lock)) {
                if let Some(stood) = &stood {
                    kept.timeouts = after(kept.timeouts, &stood.answer);
                }
                kept.stood = stood.filter(|_| !look.late);
            }
        }
    }

    /// Nothing is known of any lock. The time of the last look stays, and which
    /// ones ran out of time.
    fn forget(&mut self) {
        self.running = None;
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
            (Rc::clone(&kept.lock), tired().or(answer))
        };
        self.kept.iter().map(said).collect()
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
                answer: Ok(answer?.ok()?),
                spent: None,
            })
        });
        strictest(&said.collect::<Vec<_>>(), Ask::Standing)
    }
}

/// What a lock said stands against any entry, or why it said nothing.
pub type StandingAnswer = Result<LockAnswer, JsError>;
