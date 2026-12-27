//! A job run off the caller's frame, on the one a [`ScriptRuntime`]
//! detaches, and the caller's handle on its answer.
//!
//! The job counts its progress and checks between steps whether the handle
//! was dropped. A job that ends without an answer, by a panic or because the
//! engine dropped it unrun, answers what its `lost` closure gives, so a caller never waits on it
//! forever. No thread and no clock here: the engine decides where the job
//! runs, and the default engine runs it at once, in line.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::script_runtime::ScriptRuntime;

/// What the job and its handle share besides the answer.
#[derive(Default)]
pub struct Progress {
    done: AtomicUsize,
    cancelled: AtomicBool,
}

impl Progress {
    /// Whether the handle was dropped: the job should stop.
    #[must_use]
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Count `steps` more done.
    pub fn advance(&self, steps: usize) {
        self.done.fetch_add(steps, Ordering::AcqRel);
    }
}

struct Slot<T> {
    progress: Progress,
    answer: Mutex<Option<T>>,
}

/// The caller's handle on a detached job. Dropping it cancels the job,
/// which stops at its next check.
pub struct Detached<T> {
    slot: Arc<Slot<T>>,
}

impl<T> std::fmt::Debug for Detached<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detached")
            .field("done", &self.done())
            .finish_non_exhaustive()
    }
}

impl<T: Send + 'static> Detached<T> {
    /// Run `job` on the job `runtime` detaches. The job answers `None` when
    /// it saw [`Progress::cancelled`]; one that ends without answering
    /// otherwise answers `lost()`.
    #[must_use]
    pub fn start(
        runtime: &dyn ScriptRuntime,
        lost: impl FnOnce() -> T + Send + 'static,
        job: impl FnOnce(&Progress) -> Option<T> + Send + 'static,
    ) -> Self {
        let slot = Arc::new(Slot {
            progress: Progress::default(),
            answer: Mutex::new(None),
        });
        let mut answer = Answer {
            slot: Arc::clone(&slot),
            lost: Some(lost),
        };
        runtime.detach(Box::new(move || {
            let result = job(&answer.slot.progress);
            answer.lost = None;
            if let Some(result) = result {
                give(&answer.slot, result);
            }
        }));
        Self { slot }
    }
}

impl<T> Detached<T> {
    /// The steps the job counted so far.
    #[must_use]
    pub fn done(&self) -> usize {
        self.slot.progress.done.load(Ordering::Acquire)
    }

    /// The job's answer once it is in; `None` until then. Answered once.
    #[must_use]
    pub fn take(&self) -> Option<T> {
        self.slot.answer.lock().ok()?.take()
    }
}

impl<T> Drop for Detached<T> {
    fn drop(&mut self) {
        self.slot.progress.cancelled.store(true, Ordering::Release);
    }
}

fn give<T>(slot: &Slot<T>, result: T) {
    if let Ok(mut held) = slot.answer.lock() {
        *held = Some(result);
    }
}

/// Answers `lost()` when the job is dropped, unrun or unwinding, before it
/// returned.
struct Answer<T, L: FnOnce() -> T> {
    slot: Arc<Slot<T>>,
    lost: Option<L>,
}

impl<T, L: FnOnce() -> T> Drop for Answer<T, L> {
    fn drop(&mut self) {
        if let Some(lost) = self.lost.take()
            && !self.slot.progress.cancelled()
        {
            give(&self.slot, lost());
        }
    }
}

#[cfg(test)]
#[path = "detached_tests.rs"]
mod tests;
