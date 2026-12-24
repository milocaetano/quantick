//! A script's warm-up run off the caller's frame: a copy of the script runs
//! the closed bars on the job the engine detaches, and the host-owned state
//! it leaves is adopted by the caller's own loaded script.
//!
//! The copy runs the same [`JsScript::run`], one [`BATCH_BARS`] call at a
//! time, so what it leaves — the window, `state`, `cvd` and the batch size —
//! is what one long run on the caller's script would have left. A script
//! that keeps values in its own globals, outside `state`, loses them, as it
//! does on any reload.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;

use super::{BATCH_BARS, JsError, JsScript};
use crate::bar::IndicatorBar;
use crate::footprint_bar::FootprintBar;
use crate::script_runtime::ScriptRuntime;

/// What a warmed script carries: everything the host owns of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Warmth {
    window: VecDeque<Value>,
    state: Option<String>,
    batch: usize,
    cvd: f64,
}

/// Shared between the job and the caller's handle.
#[derive(Default)]
struct Slot {
    done: AtomicUsize,
    cancelled: AtomicBool,
    result: Mutex<Option<Result<Warmth, JsError>>>,
}

/// The caller's handle on a warm-up in flight. Dropping it stops the job
/// after the call it is in, at most [`BATCH_BARS`] bars.
pub struct WarmingUp {
    slot: Arc<Slot>,
    total: usize,
}

impl std::fmt::Debug for WarmingUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WarmingUp")
            .field("done", &self.done())
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

impl WarmingUp {
    /// Warm a fresh load of `source` on `bars`, oldest first, with
    /// `account` as [`JsScript::run`] reads it, on a job `runtime` detaches.
    #[must_use]
    pub fn start(
        runtime: &'static dyn ScriptRuntime,
        source: &str,
        bars: Vec<FootprintBar>,
        account: Value,
    ) -> Self {
        let slot = Arc::new(Slot::default());
        let total = bars.len();
        let job = Arc::clone(&slot);
        let source = source.to_owned();
        runtime.detach(Box::new(move || {
            let mut answer = Answer {
                slot: &job,
                answered: false,
            };
            if let Some(result) = warm(runtime, &source, &bars, &account, &job) {
                answer.give(result);
            }
            answer.answered = true;
        }));
        Self { slot, total }
    }

    /// The bars run so far.
    #[must_use]
    pub fn done(&self) -> usize {
        self.slot.done.load(Ordering::Acquire)
    }

    /// The bars the warm-up runs.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }

    /// The warmed state, or the fault that ended it, once the job is done;
    /// `None` until then. Answered once.
    #[must_use]
    pub fn take(&self) -> Option<Result<Warmth, JsError>> {
        self.slot.result.lock().ok()?.take()
    }
}

impl Drop for WarmingUp {
    fn drop(&mut self) {
        self.slot.cancelled.store(true, Ordering::Release);
    }
}

/// The job's answer: a job that ends without one, such as by a panic,
/// answers a host fault, so the instance never waits on it forever.
struct Answer<'a> {
    slot: &'a Slot,
    answered: bool,
}

impl Answer<'_> {
    fn give(&mut self, result: Result<Warmth, JsError>) {
        if let Ok(mut held) = self.slot.result.lock() {
            *held = Some(result);
        }
        self.answered = true;
    }
}

impl Drop for Answer<'_> {
    fn drop(&mut self) {
        if !self.answered && !self.slot.cancelled.load(Ordering::Acquire) {
            self.give(Err(JsError {
                code: "JS_HOST",
                line: None,
                message: "the warm-up ended without an answer".to_owned(),
            }));
        }
    }
}

/// The job: `None` when the handle was dropped first.
fn warm(
    runtime: &'static dyn ScriptRuntime,
    source: &str,
    bars: &[FootprintBar],
    account: &Value,
    slot: &Slot,
) -> Option<Result<Warmth, JsError>> {
    let mut script = match JsScript::load(runtime, source) {
        Ok(script) => script,
        Err(error) => return Some(Err(error)),
    };
    for chunk in bars.chunks(BATCH_BARS) {
        if slot.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let rows: Vec<IndicatorBar> = chunk.iter().map(IndicatorBar::from).collect();
        if let Err((_, error)) = script.run(&rows, account, |_| {}) {
            return Some(Err(error));
        }
        slot.done.fetch_add(chunk.len(), Ordering::AcqRel);
    }
    Some(Ok(Warmth {
        window: script.window,
        state: script.state,
        batch: script.batch,
        cvd: script.cvd,
    }))
}

impl JsScript {
    /// Stand where `warmth` left a copy of this script: the next call
    /// resends the window, as after a reload.
    pub fn adopt(&mut self, warmth: Warmth) {
        self.window = warmth.window;
        self.state = warmth.state;
        self.batch = warmth.batch;
        self.cvd = warmth.cvd;
        self.resend = true;
    }
}

#[cfg(test)]
#[path = "warm_up_tests.rs"]
mod tests;
