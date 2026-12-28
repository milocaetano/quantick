//! The counting locks one trading lock's day goes by, each with the engine its
//! next question runs on.
//!
//! Contract: a later session date, or a day that still takes an edit, goes by the
//! wanted list as it is. Any other day only gains: a lock that is new counts at
//! once, one that is gone or changed stays as it was. The same text and inputs
//! that load again take the place of a lock that did not load.

use std::collections::BTreeMap;
use std::rc::Rc;

use quantick_indicators::javascript::{JsError, LockReply, LockScript};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::trading_lock::EditDay;

use super::CountingLock;

/// One lock in force and its next engine.
pub(super) struct InForce {
    pub lock: Rc<CountingLock>,
    pub engine: Option<LockScript>,
    /// Why the next question cannot be asked.
    pub fault: Option<JsError>,
}

/// The locks in force on one day, in the order they were switched on.
#[derive(Default)]
pub(super) struct DayList {
    /// `YYYY-MM-DD`; empty until a date is known.
    date: String,
    locks: Vec<InForce>,
    replies: Replies,
}

/// What the trader answered on one day, by the script that asked, oldest first.
pub(super) type Replies = BTreeMap<String, Vec<LockReply>>;

/// The answers of one script kept; the oldest goes first.
const MAX_REPLIES: usize = 20;

impl DayList {
    /// `locks` in force on `date`, as the last run left them.
    pub fn kept(date: String, locks: Vec<Rc<CountingLock>>) -> Self {
        let mut list = Self {
            date,
            locks: Vec::new(),
            replies: Replies::new(),
        };
        list.put(locks);
        list
    }

    pub fn date(&self) -> &str {
        &self.date
    }

    pub fn locks(&self) -> impl Iterator<Item = &Rc<CountingLock>> {
        self.locks.iter().map(|held| &held.lock)
    }

    pub fn each(&mut self) -> impl Iterator<Item = &mut InForce> {
        self.locks.iter_mut()
    }

    /// What is in force on `day` once `wanted` is the list.
    pub fn after(&self, wanted: &[Rc<CountingLock>], day: &EditDay) -> Vec<Rc<CountingLock>> {
        // Until a date is known, what the last run left stands.
        let known = !self.date.is_empty();
        let later = known && day.date.as_ref().is_some_and(|date| *date > self.date);
        if later || day.takes_edits {
            return wanted.to_vec();
        }
        let mut locks: Vec<_> = self.locks().cloned().collect();
        for lock in wanted {
            let held = (locks.iter_mut()).find(|held| held.saved.script == lock.saved.script);
            match held {
                None => locks.push(Rc::clone(lock)),
                Some(held) if held.saved == lock.saved && held.loaded.is_err() => {
                    *held = Rc::clone(lock);
                }
                Some(_) => {}
            }
        }
        locks
    }

    /// Go by `wanted` as far as `day` lets it.
    pub fn follow(&mut self, wanted: &[Rc<CountingLock>], day: &EditDay) {
        let locks = self.after(wanted, day);
        self.put(locks);
        if let Some(date) = day.date.as_ref().filter(|date| **date > self.date) {
            self.date.clone_from(date);
            self.replies.clear();
        }
    }

    pub const fn replies(&self) -> &Replies {
        &self.replies
    }

    /// The trader answered a question of `script`.
    pub fn replied(&mut self, script: &str, reply: LockReply) {
        let replies = self.replies.entry(script.to_owned()).or_default();
        if replies.len() == MAX_REPLIES {
            replies.remove(0);
        }
        replies.push(reply);
    }

    /// Tell every engine the answers so far, for the question it runs next.
    pub fn tell_replies(&mut self) {
        for InForce { lock, engine, .. } in &mut self.locks {
            // Also with none: the engine may hold those of the day before.
            let replies = self.replies.get(&lock.saved.script);
            if let Some(engine) = engine {
                engine.tell_replies(replies.map(Vec::as_slice).unwrap_or_default());
            }
        }
    }

    /// At most `most` in force: past that the ones no longer in `wanted` go, the
    /// oldest first.
    pub fn make_room(&mut self, wanted: &[Rc<CountingLock>], most: usize) {
        let mut over = self.locks.len().saturating_sub(most);
        self.locks.retain(|held| {
            let script = &held.lock.saved.script;
            let goes = over > 0 && !wanted.iter().any(|lock| lock.saved.script == *script);
            over -= usize::from(goes);
            !goes
        });
    }

    /// `locks` in force from here on; the ones already there keep their engine.
    fn put(&mut self, locks: Vec<Rc<CountingLock>>) {
        let same = |(own, other): (&Rc<_>, &Rc<_>)| Rc::ptr_eq(own, other);
        if self.locks.len() == locks.len() && self.locks().zip(&locks).all(same) {
            return;
        }
        let mut held = std::mem::take(&mut self.locks);
        self.locks = (locks.into_iter())
            .map(|lock| {
                let same = held.iter().position(|held| Rc::ptr_eq(&held.lock, &lock));
                same.map(|at| held.swap_remove(at))
                    .unwrap_or_else(|| InForce::new(lock))
            })
            .collect();
    }

    /// Begin the next engine of every lock that has none.
    pub fn prepare(&mut self, runtime: &'static dyn ScriptRuntime) {
        for held in &mut self.locks {
            held.prepare(runtime);
        }
    }
}

impl InForce {
    fn new(lock: Rc<CountingLock>) -> Self {
        Self {
            lock,
            engine: None,
            fault: None,
        }
    }

    /// Begin its next engine, if none waits. Waits for nothing itself.
    pub fn prepare(&mut self, runtime: &'static dyn ScriptRuntime) {
        let (declaration, inputs) = match &self.lock.loaded {
            Ok(loaded) => loaded,
            Err(fault) => {
                self.fault.get_or_insert_with(|| fault.clone());
                return;
            }
        };
        let engine = self.engine.get_or_insert_with(|| {
            let source = &self.lock.saved.source;
            let mut engine = LockScript::declared(runtime, source, declaration.clone());
            engine.set_inputs(inputs);
            engine
        });
        self.fault = engine.prepare_ahead().err();
    }
}
