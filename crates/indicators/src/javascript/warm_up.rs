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

use serde_json::Value;

use super::detached::{Detached, Progress};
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

/// The caller's handle on a warm-up in flight. Dropping it stops the job
/// after the call it is in, at most [`BATCH_BARS`] bars.
pub struct WarmingUp {
    job: Detached<Result<Warmth, JsError>>,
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
    /// A job that ends without an answer, such as by a panic, answers a
    /// host fault, so the instance never waits on it forever.
    #[must_use]
    pub fn start(
        runtime: &'static dyn ScriptRuntime,
        source: &str,
        bars: Vec<FootprintBar>,
        account: Value,
    ) -> Self {
        let total = bars.len();
        let source = source.to_owned();
        let lost = || {
            Err(JsError {
                code: "JS_HOST",
                line: None,
                message: "the warm-up ended without an answer".to_owned(),
            })
        };
        let job = Detached::start(runtime, lost, move |progress| {
            warm(runtime, &source, &bars, &account, progress)
        });
        Self { job, total }
    }

    /// The bars run so far.
    #[must_use]
    pub fn done(&self) -> usize {
        self.job.done()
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
        self.job.take()
    }
}

/// The job: `None` when the handle was dropped first.
fn warm(
    runtime: &'static dyn ScriptRuntime,
    source: &str,
    bars: &[FootprintBar],
    account: &Value,
    progress: &Progress,
) -> Option<Result<Warmth, JsError>> {
    let mut script = match JsScript::load(runtime, source) {
        Ok(script) => script,
        Err(error) => return Some(Err(error)),
    };
    for chunk in bars.chunks(BATCH_BARS) {
        if progress.cancelled() {
            return None;
        }
        let rows: Vec<IndicatorBar> = chunk.iter().map(IndicatorBar::from).collect();
        if let Err((_, error)) = script.run(&rows, account, |_| {}) {
            return Some(Err(error));
        }
        progress.advance(chunk.len());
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
