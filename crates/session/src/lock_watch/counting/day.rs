//! The counting locks one trading lock's day goes by, each with the engine its
//! next question runs on.
//!
//! Contract: a later session date goes by the wanted list as it is, and so does a
//! day that still takes an edit, but for what an agent changed ([`Held`]). Any
//! other day, and a lock an agent changed as a whole, only gains: a lock that is
//! new counts at once, one that is gone or has another text stays as it was, and
//! an input takes a new value, one of another text too, as far as it is stricter
//! ([`LockInputs::waiting`]). The same text and inputs that load again take the
//! place of a lock that did not load.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use quantick_indicators::javascript::{JsError, LockDeclaration, LockReply, LockScript};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_paper::trading_lock::EditDay;
use quantick_stores::watched_locks::DayEnd;

use super::CountingLock;
use crate::lock_watch::inputs::{InputChange, InputPlace, LockInputs};

/// What an agent changed last. Until the session date it did so on is over, none
/// of it makes a lock looser, on a day that takes an edit too.
#[derive(Debug, Clone, Default)]
pub(super) struct Held {
    /// The inputs it set, by lock.
    pub inputs: BTreeMap<String, BTreeSet<InputPlace>>,
    /// The locks it stopped, had count or gave another text.
    pub locks: BTreeSet<String>,
    /// `None` until a date is told.
    pub until: Option<DayEnd>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.inputs.is_empty() && self.locks.is_empty()
    }

    /// Whether, at `now_ms` on `day`, its session date is over.
    pub fn over(&self, day: &EditDay, now_ms: i64) -> bool {
        let date = day.date.as_ref();
        (self.until.as_ref())
            .is_some_and(|end| now_ms >= end.ms && date.is_some_and(|date| *date > end.date))
    }
}

/// The inputs of one lock the trader sets now, which wait for nothing an agent
/// changed.
pub(super) type Free<'a> = Option<(&'a str, &'a [InputChange])>;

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

    /// Whether `day` is a later session date than this list's.
    pub fn ends(&self, day: &EditDay) -> bool {
        // Until a date is known, what the last run left stands.
        let known = !self.date.is_empty();
        known && day.date.as_ref().is_some_and(|date| *date > self.date)
    }

    /// `lock` with the inputs `agent` holds as strict as they are here.
    fn holding(&self, lock: &Rc<CountingLock>, agent: &Held) -> Rc<CountingLock> {
        let mut own = self.locks();
        let own = own.find(|own| own.saved.script == lock.saved.script);
        let (Some(own), Some(places)) = (own, agent.inputs.get(&lock.saved.script)) else {
            return Rc::clone(lock);
        };
        let held = waiting(own, lock, |asset, name| {
            (places.iter()).any(|(of, input)| of.as_deref() == asset && input == name)
        });
        // One that does not load stays as strict too, for when it does.
        let there = if lock.loaded.is_ok() { lock } else { own };
        held.unwrap_or_else(|| Rc::clone(there))
    }

    /// What is in force on `day` once `wanted` is the list, of which `agent`
    /// holds some.
    pub fn after(
        &self,
        wanted: &[Rc<CountingLock>],
        day: &EditDay,
        agent: &Held,
        free: Free<'_>,
    ) -> Vec<Rc<CountingLock>> {
        let open = day.takes_edits || self.ends(day);
        let stays = |lock: &CountingLock| !open || agent.locks.contains(&lock.saved.script);
        let own = self.locks().filter(|own| stays(own));
        let mut locks: Vec<_> = own.cloned().collect();
        for lock in wanted {
            if !stays(lock) {
                locks.push(self.holding(lock, agent));
                continue;
            }
            let wait = |asset: Option<&str>, name: &str| {
                let sets =
                    |change: &InputChange| change.asset.as_deref() == asset && change.name == name;
                let own = free.filter(|(script, _)| open && *script == lock.saved.script);
                !own.is_some_and(|(_, changes)| changes.iter().any(sets))
            };
            let held = (locks.iter_mut()).find(|held| held.saved.script == lock.saved.script);
            match held {
                None => locks.push(Rc::clone(lock)),
                Some(held) if held.saved.same(&lock.saved) && held.loaded.is_err() => {
                    *held = Rc::clone(lock);
                }
                Some(held) if held.saved.source == lock.saved.source => {
                    if let Some(strict) = waiting(held, lock, wait) {
                        *held = strict;
                    }
                }
                Some(held) => {
                    if let Some(strict) = tightened(held, lock, wait) {
                        *held = strict;
                    }
                }
            }
        }
        locks
    }

    /// Go by `wanted` as far as `day` and `agent` let it.
    pub fn follow(
        &mut self,
        wanted: &[Rc<CountingLock>],
        day: &EditDay,
        agent: &Held,
        free: Free<'_>,
    ) {
        let locks = self.after(wanted, day, agent, free);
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

    /// `locks` in force from here on; the ones already there keep their engine,
    /// also where `locks` has one made anew that asks the same.
    fn put(&mut self, mut locks: Vec<Rc<CountingLock>>) {
        for lock in &mut locks {
            let mut own = self.locks().filter(|own| own.loaded.is_ok());
            if let Some(own) = own.find(|own| own.saved.same(&lock.saved)) {
                *lock = Rc::clone(own);
            }
        }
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

/// `wanted` with the inputs that `wait` as strict as `own`, the same lock in
/// force, has them; `None` when `wanted` does not load, or `own` does not and has
/// another text.
fn waiting(
    own: &Rc<CountingLock>,
    wanted: &Rc<CountingLock>,
    wait: impl Fn(Option<&str>, &str) -> bool,
) -> Option<Rc<CountingLock>> {
    let (declaration, wants) = wanted.loaded.as_ref().ok()?;
    if Rc::ptr_eq(own, wanted) {
        return Some(Rc::clone(own));
    }
    let same_text = own.saved.source == wanted.saved.source;
    let read;
    let (old, was) = match &own.loaded {
        Ok((old, was)) => (old, was),
        // It did not load, but its text does now, and says what its values are.
        Err(_) if same_text => {
            read = LockInputs::bind(&own.saved, Some(declaration), declaration).0;
            (declaration, &read)
        }
        Err(_) => return None,
    };
    let inputs = LockInputs::waiting((was, old), (wants, declaration), wait);
    // The one there, whose engine is ready.
    if own.loaded.is_ok() && same_text && inputs == *was {
        return Some(Rc::clone(own));
    }
    if inputs == *wants {
        return Some(Rc::clone(wanted));
    }
    Some(with_inputs(wanted, declaration, inputs))
}

/// `own`, in force while the edited text of `wanted` waits, with the values of
/// `wanted` that are stricter or do not `wait`; `None` when there is none, or one
/// does not load.
fn tightened(
    own: &Rc<CountingLock>,
    wanted: &CountingLock,
    wait: impl Fn(Option<&str>, &str) -> bool,
) -> Option<Rc<CountingLock>> {
    let (old, was) = own.loaded.as_ref().ok()?;
    let (edited, wants) = wanted.loaded.as_ref().ok()?;
    let inputs = was.tightened(old, (wants, edited), wait);
    (inputs != *was).then(|| with_inputs(own, old, inputs))
}

/// `lock`, which declares `declaration`, with other `inputs`.
fn with_inputs(
    lock: &CountingLock,
    declaration: &LockDeclaration,
    inputs: LockInputs,
) -> Rc<CountingLock> {
    let mut saved = lock.saved.clone();
    inputs.save(declaration, &mut saved);
    Rc::new(CountingLock {
        saved,
        source: Arc::clone(&lock.source),
        loaded: Ok((declaration.clone(), inputs)),
    })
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
        let (declaration, _) = match &self.lock.loaded {
            Ok(loaded) => loaded,
            Err(fault) => {
                self.fault.get_or_insert_with(|| fault.clone());
                return;
            }
        };
        let engine = self.engine.get_or_insert_with(|| {
            let source = &self.lock.saved.source;
            LockScript::declared(runtime, source, declaration.clone())
        });
        self.fault = engine.prepare_ahead().err();
    }
}
