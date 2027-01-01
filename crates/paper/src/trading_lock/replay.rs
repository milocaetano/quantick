//! The lock of one chart playing a recording: the trader's rules over a day
//! of its own.
//!
//! Contract: it takes its rules from the host's lock ([`LockHandle::follow`])
//! and gives it nothing back: no close, pause, lock, open result or time. It
//! has no file. Its account tells it the market time of the recording
//! (`account/replay_lock.rs`), so its pauses, its cutoff and its session date
//! are the recording's; and it keeps the simulator's day only, as a broker's
//! orders and closes are the host's lock's also on such a chart. While nobody can
//! read the host's rules no entry goes here either (`required.rs`); what is not
//! known of its day alone stops nothing, as this day never uses it.

use super::{LockHandle, LockRules, RouteAsset, TradingLock};

impl LockHandle {
    /// A recording's own lock, under the rules a new day would start with
    /// here. No time is told to it yet.
    pub(crate) fn for_replay(&self) -> Self {
        let mut lock = TradingLock {
            replay: true,
            ..TradingLock::default()
        };
        lock.follow(&self.0.borrow());
        Self::new(lock)
    }

    /// A recording's day passed local midnight: take back its cutoffs
    /// ([`crate::kept_day::KeptDay::lift_cutoffs`]). Nothing on a live lock.
    pub(crate) fn lift_cutoffs(&self) {
        let mut lock = self.0.borrow_mut();
        if lock.replay
            && let Some(day) = lock.day.as_mut()
        {
            day.kept.lift_cutoffs();
        }
    }

    /// Take the rules of `host` as they stand now, as an edit takes them: at
    /// once on a quiet day, else from the recording's next session date.
    pub(crate) fn follow(&self, host: &Self) {
        self.0.borrow_mut().follow(&host.0.borrow());
    }
}

impl TradingLock {
    /// The rules judging a recording's order before its first print: its day
    /// is not told yet, and the simulator may still hold a live price to take
    /// one at.
    pub(super) fn untold_rules(&self, at: RouteAsset<'_>) -> Option<&LockRules> {
        self.replay.then(|| self.wanted.for_asset(at.asset))
    }

    fn follow(&mut self, host: &Self) {
        // An agent's loosening that waits there loosens nothing here either.
        let waited = host.day.as_ref().filter(|_| host.wait);
        let rules = waited.map_or(&host.wanted, |day| &day.rules);
        if self.wanted != *rules {
            self.wanted = rules.clone();
            self.adopt_while_quiet();
        }
        if self.rules_file != host.rules_file {
            self.rules_file.clone_from(&host.rules_file);
            self.last_good.clone_from(&host.last_good);
        }
        if self.moves != host.moves {
            self.moves.clone_from(&host.moves);
        }
        self.follow_required(host);
    }
}
