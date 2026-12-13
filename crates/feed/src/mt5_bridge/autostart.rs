//! The autostart supervisor's lifecycle, as a pure state machine.
//!
//! The supervisor outlives any single bridge: it watches a healthy one, gives
//! someone else's bridge a grace period to dial in whenever silence begins,
//! launches its own when the silence lasts, backs off after a bridge that
//! would not stay up, and gives up after a run of consecutive failures. Every
//! one of those decisions depends only on what it has seen so far and on one
//! observation — is a bridge feeding us right now? — so they live here, apart
//! from the sleeps and the child process, where a test can walk them.
//!
//! The driver in [`super::supervise`] owns the clock and the process: it asks
//! [`Autostart`] what to do, does it (sleeping, launching), and reports back
//! through [`Autostart::poll`] or [`Autostart::bridge_down`].

/// What the supervisor does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    /// A bridge is feeding us: sleep one watch interval, then poll again.
    /// `announce` is true on the first poll of a watching episode, which is
    /// the one that logs.
    Watch { announce: bool },
    /// Silence just began: wait out the grace period, then poll again.
    Grace,
    /// Launch a bridge; `attempt` counts from 1 within the failure budget.
    Launch { attempt: u32 },
    /// The bridge we started is down: sleep the retry gap, then poll again.
    Backoff,
    /// The failure budget is spent; stop and say so.
    GiveUp,
}

/// The supervisor's memory between wake-ups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Autostart {
    /// Consecutive failures, not attempts: a bridge that connects resets it.
    failures: u32,
    /// The budget [`Action::GiveUp`] is measured against.
    max_attempts: u32,
    /// Whether the next silence gets a grace period. The grace belongs to
    /// every *episode* of silence, not just the first: someone else's bridge
    /// reconnects on its own schedule, and losing a session arms it again.
    grace_pending: bool,
    /// Whether this watching episode already logged that it is watching.
    watching_logged: bool,
}

impl Autostart {
    /// A fresh supervisor: no failures, and the first silence gets its grace.
    pub(super) fn new(max_attempts: u32) -> Self {
        Self {
            failures: 0,
            max_attempts,
            grace_pending: true,
            watching_logged: false,
        }
    }

    /// Step on a fresh look at whether a bridge is feeding us.
    pub(super) fn poll(&mut self, connected: bool) -> Action {
        if self.failures >= self.max_attempts {
            return Action::GiveUp;
        }
        if connected {
            // Somebody is feeding us — our own bridge, one started by hand, or
            // an Expert Advisor. Watch rather than return: when that one goes
            // away, this is what brings the chart back.
            let announce = !self.watching_logged;
            self.watching_logged = true;
            self.failures = 0;
            self.grace_pending = true;
            return Action::Watch { announce };
        }
        self.watching_logged = false;
        if self.grace_pending {
            self.grace_pending = false;
            return Action::Grace;
        }
        Action::Launch {
            attempt: self.failures + 1,
        }
    }

    /// Step on a launch that ended: the bridge could not be started, or it
    /// started and exited. Either way it is one more consecutive failure.
    pub(super) fn bridge_down(&mut self) -> Action {
        self.failures += 1;
        Action::Backoff
    }
}

#[cfg(test)]
#[path = "autostart_tests.rs"]
mod autostart_tests;
