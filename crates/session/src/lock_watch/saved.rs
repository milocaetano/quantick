//! The watched locks together with the file that keeps them across launches.
//!
//! Contract: a change is saved before it takes effect, so one the disk refuses
//! changes nothing; a restart asks the same text with the same inputs. A kept
//! lock that no longer loads stays in the list with its reason, is asked
//! nothing, and leaves only when it is stopped or watched again.

use std::path::Path;

use quantick_indicators::InputValue;
use quantick_indicators::javascript::{JsError, fix};
use quantick_stores::StoreError;
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::watched_locks::{SavedLock, WatchedLocksFile};

use super::{LockWatch, NOT_RUN, WatchedLock};

/// The most locks watched at once: every order is asked about by each.
pub const MAX_WATCHED: usize = 16;

/// Why the list of watched locks did not change.
#[derive(Debug, thiserror::Error)]
pub enum WatchRefusal {
    /// It does not load as a `lock()`.
    #[error("{}. Fix: {}", .0.to_string().trim_end_matches('.'), fix(.0.code))]
    Script(#[from] JsError),
    #[error("{MAX_WATCHED} locks are watched already; stop one first with trade.lock.script.stop")]
    TooMany,
    #[error("no lock that loads is watched as {0}; trade.lock.script.answers lists them")]
    NotWatched(String),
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
    file: Option<WatchedLocksFile>,
}

impl WatchedLocks {
    /// None watched and none kept until [`Self::open`].
    #[must_use]
    pub fn new(watch: LockWatch) -> Self {
        Self {
            watch,
            broken: Vec::new(),
            file: None,
        }
    }

    /// Watch again the locks kept at `path`, and keep every change there. Once
    /// the engine ran neither of two in a row, the rest are not tried: each
    /// could hold the launch for as long.
    pub fn open(&mut self, path: &Path) {
        let (file, locks) = WatchedLocksFile::open(path);
        self.file = Some(file);
        let mut not_run = 0;
        for saved in locks {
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
                        action = "kept_and_not_asked",
                        "a watched lock no longer loads"
                    );
                    self.broken.push((saved, error));
                }
            }
        }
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

    /// Watch `source`, known as `script`, from the next tick on and after
    /// every restart, with every input at its default; one watched under that
    /// name already is replaced, and keeps its inputs when the text is the same.
    ///
    /// # Errors
    ///
    /// It is no lock, too many are watched, or it could not be saved.
    pub fn watch(&mut self, script: &str, source: &str) -> Result<&WatchedLock, WatchRefusal> {
        let mut lock = self.watch.load(script, source)?;
        let mut kept = self.kept();
        match kept.iter_mut().find(|kept| kept.script == script) {
            Some(kept) => {
                if kept.source == source {
                    take_inputs(&mut lock, kept);
                }
                *kept = saved(&lock);
            }
            None => kept.push(saved(&lock)),
        }
        if kept.len() > MAX_WATCHED {
            return Err(WatchRefusal::TooMany);
        }
        self.save(&kept)?;
        self.broken.retain(|(broken, _)| broken.script != script);
        Ok(self.watch.put(lock))
    }

    /// Stop watching `script`; whether it was in the list.
    ///
    /// # Errors
    ///
    /// The list cannot be changed, or the shorter one could not be saved;
    /// `script` is still watched then.
    pub fn stop(&mut self, script: &str) -> Result<bool, WatchRefusal> {
        let mut kept = self.kept();
        let before = kept.len();
        kept.retain(|kept| kept.script != script);
        if kept.len() == before {
            return match self.unlisted(script) {
                WatchRefusal::NotWatched(_) => Ok(false),
                refusal => Err(refusal),
            };
        }
        self.save(&kept)?;
        self.broken.retain(|(broken, _)| broken.script != script);
        self.watch.stop(script);
        Ok(true)
    }

    /// Give `script` these inputs, one per input it declares, in order, from
    /// the next orders asked about on.
    ///
    /// # Errors
    ///
    /// It is not watched or does not load, or the list could not be saved.
    pub fn set_inputs(
        &mut self,
        script: &str,
        inputs: Vec<InputValue>,
    ) -> Result<&WatchedLock, WatchRefusal> {
        let mut kept = self.kept();
        let row = (self.watch.locks().iter())
            .position(|lock| lock.script == script)
            .and_then(|at| kept.get_mut(at))
            .ok_or_else(|| self.unlisted(script))?;
        row.inputs = inputs.iter().map(SavedInput::from_value).collect();
        self.save(&kept)?;
        (self.watch.set_inputs(script, inputs))
            .ok_or_else(|| WatchRefusal::NotWatched(script.to_owned()))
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

    fn save(&self, locks: &[SavedLock]) -> Result<(), WatchRefusal> {
        let file = self.file.as_ref().ok_or(WatchRefusal::NoFile)?;
        Ok(file.save(locks)?)
    }
}

/// Give `lock` the inputs `saved` was kept with, as far as they still fit.
fn take_inputs(lock: &mut WatchedLock, saved: &SavedLock) {
    let values: Vec<_> = saved.inputs.iter().map(SavedInput::to_value).collect();
    let inputs = &lock.declaration.inputs;
    lock.inputs = quantick_indicators::bind_by_position(inputs, &values).values;
}

fn saved(lock: &WatchedLock) -> SavedLock {
    SavedLock {
        script: lock.script.clone(),
        source: lock.source.to_string(),
        inputs: lock.inputs.iter().map(SavedInput::from_value).collect(),
    }
}

#[cfg(test)]
#[path = "saved_tests.rs"]
mod tests;
