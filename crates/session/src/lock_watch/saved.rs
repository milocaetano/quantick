//! The watched locks together with the file that keeps them across launches.
//!
//! Contract: a change is saved before it takes effect, so one the disk refuses
//! changes nothing; a restart asks the same text with the same inputs. A kept
//! lock that no longer loads stays in the list with its reason, is asked
//! nothing, and leaves only when it is stopped or watched again. One that counts
//! ([`super::counting`]) refuses instead of being asked nothing, and a list that
//! was lost while one counted holds [`LOST_LIST`] in its place.
//!
//! Until its session date is over, every change of a row held for the day
//! ([`WatchedLocks::hold`]) is taken as an agent's, whoever makes it, so it
//! only gets stricter. Nothing releases a hold.
//!
//! What the counting locks decided goes to a file beside the list. A decision it
//! cannot keep changes no order and is said ([`WatchedLocks::not_kept`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;

use quantick_indicators::javascript::{JsError, LockDeclaration};
use quantick_indicators::script_runtime::ScriptRuntime;
use quantick_stores::StoreError;
use quantick_stores::lock_decisions::{self, LockDecisions};
use quantick_stores::watched_locks::{DayEnd, SavedLock, WatchedLocksFile};

use super::counting::{CountingLock, CountingLocks, Edit};
use super::inputs::{Dropped, InputChange, InputRefusal, LockInputs};
use super::{LockWatch, NOT_RUN, WatchedLock};
use crate::script_draft::Diagnostic;

/// The most locks watched at once: every order is asked about by each.
pub const MAX_WATCHED: usize = 16;

/// What stands for the counting locks of a list that was lost.
pub const LOST_LIST: &str = "lost-list";

/// The text of [`LOST_LIST`], which loads as no lock.
const LOST_TEXT: &str = "// The list of the lock scripts was lost or could not be read while at least\n\
     // one counted, so which ones is not known. Count them again, and stop this.\n";

/// Why the list of watched locks did not change.
#[derive(Debug, thiserror::Error)]
pub enum WatchRefusal {
    /// It does not load as a `lock()`.
    #[error("{}", Diagnostic::from(.0.clone()))]
    Script(#[from] JsError),
    #[error("{MAX_WATCHED} locks are watched already; stop one first with trade.lock.script.stop")]
    TooMany,
    #[error("{MAX_WATCHED} locks count today already; one more can from tomorrow")]
    TooManyToday,
    #[error("no row {0} that loads is watched; trade.lock.script.answers lists them")]
    NotWatched(String),
    #[error("row {0} is another script's, or on another asset; name a new `row`")]
    RowTaken(String),
    #[error(transparent)]
    Input(#[from] InputRefusal),
    #[error("no chart traded \"{asset}\" since the start; {known}. Open one first")]
    Asset { asset: String, known: String },
    #[error("no session date is told yet - an agent's change or a held row waits for one")]
    NoDate,
    #[error("only the trader holds a row for the day")]
    HoldByAgent,
    #[error("the watched locks have no file to be kept in")]
    NoFile,
    #[error("{0}")]
    NotSaved(#[from] StoreError),
}

/// The watched locks and the file that keeps them.
pub struct WatchedLocks {
    /// The locks that load, asked about each order.
    pub watch: LockWatch,
    /// The kept ones that do not load, each with its reason.
    broken: Vec<(SavedLock, JsError)>,
    /// The ones asked before an order goes, which every chart shares.
    counting: Rc<CountingLocks>,
    file: Option<WatchedLocksFile>,
    decisions: Option<LockDecisions>,
    not_kept: Option<String>,
    /// The rows held, each until its session date is over.
    held: BTreeMap<String, DayEnd>,
    /// The assets the charts traded since the start.
    assets: BTreeSet<String>,
}

impl WatchedLocks {
    /// None watched and none kept until [`Self::open`]. The counting ones are asked
    /// without an order on `hints`.
    #[must_use]
    pub fn new(watch: LockWatch, hints: &'static dyn ScriptRuntime) -> Self {
        Self {
            counting: Rc::new(CountingLocks::new(watch.runtime, hints, watch.clock)),
            watch,
            broken: Vec::new(),
            file: None,
            decisions: None,
            not_kept: None,
            held: BTreeMap::new(),
            assets: BTreeSet::new(),
        }
    }

    /// A chart trades `asset`: it may have values of its own from now on.
    pub fn trades(&mut self, asset: &str) {
        if !asset.is_empty() && !self.assets.contains(asset) {
            self.assets.insert(asset.to_owned());
        }
    }

    /// The assets a chart traded since the start.
    pub fn assets(&self) -> impl Iterator<Item = &String> {
        self.assets.iter()
    }

    /// The locks asked before an order goes.
    #[must_use]
    pub fn counting(&self) -> &Rc<CountingLocks> {
        &self.counting
    }

    /// Why the newest decision was not kept, when it was not.
    #[must_use]
    pub fn not_kept(&self) -> Option<&str> {
        self.not_kept.as_deref()
    }

    /// Keep what was decided since the last tick, then [`LockWatch::tick`].
    pub fn tick(&mut self, now_ms: i64) {
        self.keep_decided();
        if self.counting.take_unsaved()
            && let Err(error) = self.save(&self.kept(), None, &Edit::default())
        {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "COUNTING_LOCKS_NOT_SAVED",
                %error,
                "what the day did to the counting locks is not kept; a restart today would undo it"
            );
        }
        self.watch.tick(now_ms);
    }

    /// Keep what was decided since the last tick. Also for the last time, as the
    /// app closes.
    pub fn keep_decided(&mut self) {
        let decided = self.counting.take_decided();
        self.watch.keep_counted(&decided);
        let Some(file) = &mut self.decisions else {
            return;
        };
        for decided in &decided {
            let kept = file.keep(&decided.row()).err();
            let problem = kept.map(|error| error.to_string());
            if let Some(error) = (problem.as_ref()).filter(|_| self.not_kept.is_none()) {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LOCK_DECISION_NOT_KEPT",
                    %error,
                    "what the counting locks decided is not being kept"
                );
            }
            self.not_kept = problem;
        }
    }

    /// Watch again the locks kept at `path`, and keep every change there. Once
    /// the engine ran neither of two in a row, the rest are not tried: each
    /// could hold the launch for as long.
    pub fn open(&mut self, path: &Path) {
        let (file, mut kept) = WatchedLocksFile::open(path);
        self.file = Some(file);
        self.held = std::mem::take(&mut kept.held);
        let decisions = path.with_file_name(lock_decisions::FILE);
        self.decisions = Some(LockDecisions::new(&decisions));
        if kept.lost {
            kept.locks.push(SavedLock {
                id: LOST_LIST.to_owned(),
                script: LOST_LIST.to_owned(),
                source: LOST_TEXT.to_owned(),
                names: Vec::new(),
                inputs: Vec::new(),
                unset: Vec::new(),
                counts: true,
                asset: None,
            });
        }
        let wanted: Vec<_> = (kept.locks.iter())
            .filter(|lock| lock.counts)
            .cloned()
            .collect();
        let mut not_run = 0;
        for saved in kept.locks {
            let loaded = if not_run < 2 {
                self.watch.load(&saved.script, &saved.source)
            } else {
                Err(JsError {
                    code: NOT_RUN,
                    line: None,
                    message: "not tried, as the script engine ran neither of the two before it"
                        .to_owned(),
                })
            };
            match loaded {
                Ok(mut lock) => {
                    lock.id.clone_from(&saved.id);
                    lock.asset.clone_from(&saved.asset);
                    lock.counts = saved.counts;
                    take_inputs(&mut lock, &saved);
                    self.watch.put(lock);
                    not_run = 0;
                }
                Err(error) => {
                    not_run = if error.code == NOT_RUN {
                        not_run + 1
                    } else {
                        0
                    };
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "WATCHED_LOCK_NOT_LOADED",
                        script = saved.script,
                        %error,
                        counts = saved.counts,
                        action = "kept",
                        "a watched lock no longer loads"
                    );
                    self.broken.push((saved, error));
                }
            }
        }
        let resolve = |locks: &[SavedLock]| -> Vec<_> {
            let locks = locks.iter();
            locks.map(|lock| self.resolved(lock, None)).collect()
        };
        let today = kept.today.map(|today| {
            let locks = resolve(&today.locks);
            (today, locks)
        });
        self.counting.open(resolve(&wanted), today);
        if kept.lost
            && let Err(error) = self.save(&self.kept(), None, &Edit::default())
        {
            // It is said again at the next start, as long as it is lost.
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "WATCHED_LOCKS_LOST",
                %error,
                "the list was lost while a lock counted, and a new one is not kept"
            );
        }
    }

    /// `saved` as it counts: `fresh` when that is it, loaded a moment ago.
    fn resolved(&self, saved: &SavedLock, fresh: Option<&WatchedLock>) -> Rc<CountingLock> {
        let known = self.counting.known().into_iter();
        let mut known = known.filter(|known| known.saved.same(saved) && known.loaded.is_ok());
        if let Some(known) = known.next() {
            return known;
        }
        let same = |lock: &&WatchedLock| lock.id == saved.id && *lock.source == *saved.source;
        let watched = (fresh.into_iter().chain(self.watch.locks())).find(same);
        let mut faults = self.broken.iter();
        // An engine that ran nothing a moment ago could hold the launch again.
        let fault =
            faults.find(|(broken, fault)| fault.code == NOT_RUN || (broken.source == saved.source));
        let declaration = match (watched, fault) {
            (Some(lock), _) => Ok(lock.declaration.clone()),
            (None, Some((_, fault))) => Err(fault.clone()),
            (None, None) => {
                (self.watch.load(&saved.script, &saved.source)).map(|lock| lock.declaration)
            }
        };
        Rc::new(CountingLock {
            saved: saved.clone(),
            source: saved.source.as_str().into(),
            loaded: declaration.map(|declaration| {
                let (inputs, _) = LockInputs::bind(saved, Some(&declaration), &declaration);
                (declaration, inputs)
            }),
        })
    }

    /// What the row `id` declares and its values as an order goes by them, of
    /// the locks `in_force`, while the text, asset or values wanted are others;
    /// `None` also when that lock does not load.
    #[must_use]
    pub fn still<'a>(
        &self,
        id: &str,
        in_force: &'a [Rc<CountingLock>],
    ) -> Option<&'a (LockDeclaration, LockInputs)> {
        let own = in_force.iter().find(|own| own.saved.id == id)?;
        let loaded = own.loaded.as_ref().ok()?;
        let wanted = self.watch.locks().iter().find(|lock| lock.id == id);
        let same = wanted.is_some_and(|lock| {
            (&lock.source, &lock.asset, &lock.inputs) == (&own.source, &own.saved.asset, &loaded.1)
        });
        (!same).then_some(loaded)
    }

    /// The kept locks that do not load, each with its reason.
    pub fn broken(&self) -> impl Iterator<Item = (&SavedLock, &JsError)> {
        self.broken.iter().map(|(saved, error)| (saved, error))
    }

    /// Why the kept list was not used, when it was not.
    #[must_use]
    pub fn problem(&self) -> Option<String> {
        self.file.as_ref()?.problem()
    }

    /// Watch `source`, the file `script`, from the next tick on and after every
    /// restart, as the row `row`; without one, as that script's row on `asset`,
    /// or a new one. A new row takes every input at its default. A row there
    /// takes this text, and `asset` when one is named (`*`: every asset), and keeps the values of
    /// its inputs as far as the text still takes them ([`LockInputs::bind`]):
    /// the others come with it. One that counts goes on counting, with the new
    /// text once the day lets it.
    ///
    /// # Errors
    ///
    /// It is no lock, the row is another script's, no chart traded the asset,
    /// too many are watched, or it could not be saved.
    pub fn watch(
        &mut self,
        script: &str,
        source: &str,
        row: Option<&str>,
        asset: Option<&str>,
        by_agent: bool,
    ) -> Result<(&WatchedLock, Vec<Dropped>), WatchRefusal> {
        let mut lock = self.watch.load(script, source)?;
        let mut dropped = Vec::new();
        let mut kept = self.kept();
        let every = asset == Some("*");
        let asset = asset.filter(|_| !every);
        let used = |asset: &str| kept.iter().any(|kept| kept.asset.as_deref() == Some(asset));
        if let Some(asset) = asset.filter(|asset| !self.assets.contains(*asset) && !used(asset)) {
            return Err(self.unknown(asset));
        }
        let mine = |kept: &&SavedLock| kept.script == script && kept.asset.as_deref() == asset;
        let own = row.is_none().then(|| kept.iter().find(mine)).flatten();
        let new = || asset.map_or_else(|| script.to_owned(), |asset| format!("{script}@{asset}"));
        let id = row
            .map(str::to_owned)
            .or_else(|| own.map(|own| own.id.clone()));
        lock.id = id.unwrap_or_else(new);
        lock.asset = asset.map(str::to_owned);
        let full = kept.len() >= MAX_WATCHED;
        match kept.iter_mut().find(|kept| kept.id == lock.id) {
            Some(kept) if kept.script != script || (row.is_none() && kept.asset != lock.asset) => {
                return Err(WatchRefusal::RowTaken(lock.id));
            }
            Some(kept) => {
                lock.counts = kept.counts;
                lock.asset = lock.asset.or_else(|| kept.asset.clone().filter(|_| !every));
                let old = self.watch.at(&lock.id).map(|at| &self.watch.locks[at]);
                let was = if kept.source == source {
                    Some(&lock.declaration)
                } else {
                    old.map(|old| &old.declaration)
                };
                (lock.inputs, dropped) = LockInputs::bind(kept, was, &lock.declaration);
                *kept = saved(&lock);
            }
            None if full => return Err(WatchRefusal::TooMany),
            None => kept.push(saved(&lock)),
        }
        let by_agent = by_agent || self.held(&lock.id);
        self.save(&kept, Some(&lock), &Edit::of(&lock.id, by_agent))?;
        self.broken.retain(|(broken, _)| broken.id != lock.id);
        for dropped in &dropped {
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LOCK_INPUT_DROPPED",
                script,
                %dropped,
                "the new text of a watched lock does not take a value it had"
            );
        }
        Ok((self.watch.put(lock), dropped))
    }

    /// Have the row `id`, which is in the list, count from now on, or no longer: then
    /// it is only watched, once the day lets it ([`CountingLocks::waits`]).
    ///
    /// # Errors
    ///
    /// It is not in the list, it does not load and should count, or the list
    /// could not be saved.
    pub fn count(&mut self, id: &str, counts: bool, by_agent: bool) -> Result<(), WatchRefusal> {
        let by_agent = by_agent || self.held(id);
        let mut kept = self.kept();
        let row = (kept.iter_mut().find(|kept| kept.id == id)).ok_or_else(|| self.unlisted(id))?;
        row.counts = counts;
        let mut fresh = None;
        if counts && self.watch.at(id).is_none() {
            let mut lock = self.watch.load(&row.script, &row.source)?;
            lock.counts = true;
            take_inputs(&mut lock, row);
            fresh = Some(lock);
        }
        self.save(&kept, fresh.as_ref(), &Edit::of(id, by_agent))?;
        if let Some(lock) = fresh {
            self.broken.retain(|(broken, _)| broken.id != id);
            self.watch.put(lock);
        }
        if let Some(at) = self.watch.at(id) {
            self.watch.locks[at].counts = counts;
        }
        for (broken, _) in &mut self.broken {
            broken.counts &= counts || broken.id != id;
        }
        Ok(())
    }

    /// Have the row `id` count and hold it: until the live session date is over,
    /// every change of it is taken as an agent's. One held already keeps the date
    /// it has.
    ///
    /// # Errors
    ///
    /// An agent asked, no session date is told yet, or [`Self::count`] refused;
    /// nothing is held then.
    pub fn hold(&mut self, id: &str, by_agent: bool) -> Result<(), WatchRefusal> {
        if by_agent {
            return Err(WatchRefusal::HoldByAgent);
        }
        let before = self.held.clone();
        if !self.held(id) {
            let end = self.counting.day_end().ok_or(WatchRefusal::NoDate)?;
            self.held.insert(id.to_owned(), end);
        }
        let counted = self.count(id, true, false);
        if counted.is_err() {
            self.held = before;
        }
        counted
    }

    /// Whether the row `id` is held, stopped or not.
    #[must_use]
    pub fn held(&self, id: &str) -> bool {
        (self.held.get(id)).is_some_and(|end| !self.counting.over(end))
    }

    /// Stop watching the row `id`, which no longer counts once the day lets it;
    /// whether it was in the list. The trader also ends one an agent stopped, which
    /// still counts.
    ///
    /// # Errors
    ///
    /// The list cannot be changed, or the shorter one could not be saved;
    /// `id` is still watched then.
    pub fn stop(&mut self, id: &str, by_agent: bool) -> Result<bool, WatchRefusal> {
        let by_agent = by_agent || self.held(id);
        let mut kept = self.kept();
        let before = kept.len();
        kept.retain(|kept| kept.id != id);
        let counts = |lock: &Rc<CountingLock>| lock.saved.id == id;
        let ends = !by_agent && self.counting.in_force().iter().any(counts);
        if kept.len() == before && !ends {
            return match self.unlisted(id) {
                WatchRefusal::NotWatched(_) => Ok(false),
                refusal => Err(refusal),
            };
        }
        self.save(&kept, None, &Edit::of(id, by_agent))?;
        self.broken.retain(|(broken, _)| broken.id != id);
        self.watch.stop(id);
        Ok(true)
    }

    /// Set `changes` of the inputs of the row `id`, all or none, from the next orders
    /// asked about on; for one that counts, what loosens it once the day lets it.
    ///
    /// # Errors
    ///
    /// It is not watched or does not load, one of them cannot be, or the list
    /// could not be saved.
    pub fn set_inputs(
        &mut self,
        id: &str,
        changes: &[InputChange],
        by_agent: bool,
    ) -> Result<&WatchedLock, WatchRefusal> {
        let at = self.watch.at(id).ok_or_else(|| self.unlisted(id))?;
        let mut lock = self.watch.locks[at].clone();
        for change in changes {
            lock.inputs.change(&lock.declaration, change)?;
        }
        let mut kept = self.kept();
        kept[at] = saved(&lock);
        let edit = Edit {
            by_agent: by_agent || self.held(id),
            lock: None,
            inputs: Some((id, changes)),
        };
        self.save(&kept, None, &edit)?;
        self.watch.locks[at].inputs = lock.inputs;
        Ok(&self.watch.locks[at])
    }

    fn unknown(&self, asset: &str) -> WatchRefusal {
        let known: Vec<_> = self.assets.iter().map(String::as_str).collect();
        WatchRefusal::Asset {
            asset: asset.to_owned(),
            known: if known.is_empty() {
                "none did yet".to_owned()
            } else {
                format!("they traded {}", known.join(", "))
            },
        }
    }

    /// Why no lock that loads is found as `script`: a list that was not read
    /// may hold it.
    #[must_use]
    pub fn unlisted(&self, script: &str) -> WatchRefusal {
        (self.file.as_ref().and_then(WatchedLocksFile::refusal))
            .map_or_else(|| WatchRefusal::NotWatched(script.to_owned()), Into::into)
    }

    /// The list as it is kept: the ones that load, then the broken ones.
    fn kept(&self) -> Vec<SavedLock> {
        let broken = self.broken.iter().map(|(broken, _)| broken.clone());
        self.watch.locks().iter().map(saved).chain(broken).collect()
    }

    /// Keep `kept`, and have the ones of it that count do so: `fresh` was loaded
    /// for it.
    fn save(
        &self,
        kept: &[SavedLock],
        fresh: Option<&WatchedLock>,
        edit: &Edit<'_>,
    ) -> Result<(), WatchRefusal> {
        let file = self.file.as_ref().ok_or(WatchRefusal::NoFile)?;
        let wanted = kept.iter().filter(|lock| lock.counts);
        let wanted: Vec<_> = wanted.map(|lock| self.resolved(lock, fresh)).collect();
        let today = self.counting.today(&wanted, edit);
        if (today.as_ref()).is_some_and(|today| {
            let count = today.locks.len();
            count > MAX_WATCHED && count > self.counting.in_force().len()
        }) {
            return Err(WatchRefusal::TooManyToday);
        }
        // Else the first date told would end the wait before a session passed.
        if let (true, Some(id), Some(today)) = (edit.by_agent, edit.script(), &today)
            && !self.counting.dated()
        {
            let of = |lock: &&SavedLock| lock.id == id;
            let counts = today.locks.iter().find(of);
            let asked = wanted.iter().map(|lock| &lock.saved).find(of);
            let waits = match (counts, asked) {
                (Some(counts), Some(asked)) => !counts.same(asked),
                (counts, asked) => counts.is_some() || asked.is_some(),
            };
            if waits {
                return Err(WatchRefusal::NoDate);
            }
        }
        let held = self.held.iter().filter(|(id, _)| self.held(id));
        let held = held.map(|(id, end)| (id.clone(), end.clone())).collect();
        file.save(kept, today.as_ref(), held)?;
        self.counting.want(wanted, edit);
        Ok(())
    }
}

/// Give `lock` the inputs `saved` was kept with, for the same text.
fn take_inputs(lock: &mut WatchedLock, saved: &SavedLock) {
    (lock.inputs, _) = LockInputs::bind(saved, Some(&lock.declaration), &lock.declaration);
}

fn saved(lock: &WatchedLock) -> SavedLock {
    let mut saved = SavedLock {
        id: lock.id.clone(),
        script: lock.script.clone(),
        source: lock.source.to_string(),
        names: Vec::new(),
        inputs: Vec::new(),
        unset: Vec::new(),
        counts: lock.counts,
        asset: lock.asset.clone(),
    };
    lock.inputs.save(&lock.declaration, &mut saved);
    saved
}

#[cfg(test)]
#[path = "saved_tests.rs"]
mod tests;
