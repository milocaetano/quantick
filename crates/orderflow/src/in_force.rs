//! A value in force over time: a step function of time, extended only at its
//! newest end, so the value of a past instant never changes.
//!
//! Owner of the one step log behind the bubble references (`scale`), the heat
//! scale and the top-of-book trail (`history`). A user decides when a new value
//! "moved" enough to cut a step; this type keeps the steps, reads them back by
//! time and forgets what no instant reads any more.

use std::collections::VecDeque;

/// A step that knows the instant it came into force.
pub(crate) trait Timed {
    fn start_ms(&self) -> i64;
}

impl<T> Timed for (i64, T) {
    fn start_ms(&self) -> i64 {
        self.0
    }
}

/// Steps oldest first, start times non-decreasing.
#[derive(Debug, Clone)]
pub(crate) struct InForce<S> {
    steps: VecDeque<S>,
}

impl<S> Default for InForce<S> {
    fn default() -> Self {
        Self {
            steps: VecDeque::new(),
        }
    }
}

impl<S: Timed> InForce<S> {
    /// Append `step` when the log is empty or `moved` says it left the
    /// newest step; returns whether it was appended.
    pub(crate) fn observe(&mut self, step: S, moved: impl FnOnce(&S) -> bool) -> bool {
        let append = self.steps.back().is_none_or(moved);
        if append {
            self.steps.push_back(step);
        }
        append
    }

    pub(crate) fn len(&self) -> usize {
        self.steps.len()
    }

    pub(crate) fn last(&self) -> Option<&S> {
        self.steps.back()
    }

    /// Drop the newest step, for a user that replaces a step cut at the same
    /// instant.
    pub(crate) fn pop_last(&mut self) -> Option<S> {
        self.steps.pop_back()
    }

    pub(crate) fn steps(&self) -> impl Iterator<Item = &S> {
        self.steps.iter()
    }

    /// The step in force at `time_ms`: the last one starting at or before it.
    pub(crate) fn at(&self, time_ms: i64) -> Option<&S> {
        self.after(time_ms)
            .checked_sub(1)
            .and_then(|index| self.steps.get(index))
    }

    /// The step in force at `time_ms`; before the first step, the first.
    pub(crate) fn at_or_first(&self, time_ms: i64) -> Option<&S> {
        self.at(time_ms).or_else(|| self.steps.front())
    }

    /// The steps in force anywhere in `[from_ms, until_ms)`: the one holding
    /// at `from_ms` and every one starting before `until_ms`.
    pub(crate) fn between(&self, from_ms: i64, until_ms: i64) -> impl Iterator<Item = &S> {
        self.steps
            .range(self.after(from_ms).saturating_sub(1)..)
            .take_while(move |step| step.start_ms() < until_ms)
    }

    /// Drop every step that ended at or before `cutoff_ms`, keeping the one
    /// still in force there.
    pub(crate) fn prune(&mut self, cutoff_ms: i64) {
        while self
            .steps
            .get(1)
            .is_some_and(|next| next.start_ms() <= cutoff_ms)
        {
            self.steps.pop_front();
        }
    }

    pub(crate) fn clear(&mut self) {
        self.steps.clear();
    }

    /// Bytes the retained steps hold, for a byte budget.
    pub(crate) fn approximate_bytes(&self) -> usize {
        self.steps.len() * size_of::<S>()
    }

    /// Index of the first step starting after `time_ms`.
    fn after(&self, time_ms: i64) -> usize {
        self.steps
            .partition_point(|step| step.start_ms() <= time_ms)
    }
}

#[cfg(test)]
#[path = "in_force_tests.rs"]
mod tests;
