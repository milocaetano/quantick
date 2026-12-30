//! The account read again after a log-in. The bridge never repeats a deal it
//! pushed, even one pushed while nobody was logged in; but it pushes its whole
//! deal window for a symbol it did not watch. So it is told to watch none and
//! then this one, and no state is read before the second answer: its deals
//! could be another login's, or lack one.
//!
//! An exit does not wait on that answer for longer than [`EXIT_WAITS_MS`]:
//! positions and orders are then taken as listed, and only entries and deals
//! wait on.

use quantick_trading::VenueEvent;

use super::{BrokerCore, ForeignExposure, LinkState, Pending};
use crate::wire::{Request, State};

/// Why an entry waits after a log-in, once exits no longer do.
pub const READING_AGAIN: &str =
    "the bridge has not sent the account's deals again since the log-in - closing still works";

/// How long exits wait for the bridge's answer.
pub const EXIT_WAITS_MS: i64 = 1_000;

/// A name no broker lists; the bridge refuses an empty one.
const NO_SYMBOL: &str = "-";

/// A re-read asked for and not answered.
#[derive(Debug)]
pub(super) struct Reread {
    /// The request whose answer ends it.
    pub(super) answer: u64,
    since: Option<i64>,
    /// The last state pushed before exits stopped waiting.
    state: Option<State>,
}

impl BrokerCore {
    pub(super) fn read_again(&mut self) {
        let mut answer = self.next_request;
        for symbol in [NO_SYMBOL.to_owned(), self.config.symbol.clone()] {
            answer = self.next_request;
            self.queue(Pending::Watch, &Request::Watch { symbol });
        }
        self.deals.reread = Some(Reread {
            answer,
            since: self.silence.clock,
            state: None,
        });
    }

    /// Whether `state` waits for a re-read; its positions and orders are taken
    /// once exits have waited long enough.
    pub(super) fn awaits_reread(&mut self, state: &State, events: &mut Vec<VenueEvent>) -> bool {
        let Some(reread) = self.deals.reread.as_mut() else {
            return false;
        };
        reread.state = Some(state.clone());
        self.has_state = false;
        events.extend(self.read_overdue());
        true
    }

    /// Take the waiting state's positions and orders if the answer is overdue.
    /// Called with every tick too: a quiet bridge pushes no other state soon.
    pub fn read_overdue(&mut self) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        let (Some(reread), Some(now)) = (self.deals.reread.as_mut(), self.silence.clock) else {
            return events;
        };
        let since = *reread.since.get_or_insert(now);
        if self.link != LinkState::Up || now.saturating_sub(since) < EXIT_WAITS_MS {
            return events;
        }
        let Some(state) = reread.state.take() else {
            return events;
        };
        self.state_reads += 1;
        self.foreign = ForeignExposure::default();
        self.apply_positions(&state.positions);
        self.apply_orders(&state.orders, &state.deals);
        self.apply_closed_orders(&state.closed_orders, &mut events);
        self.settle_closes(&state);
        self.recon.paused = true;
        self.has_state = true;
        self.note_in_reach();
        events
    }
}
