//! What a tab's paper follows from its feed after each drain.
//!
//! The window drains its feed in [`TabDrainPlan`] order and, at two points of
//! that frame, tells the paper what the feed now says, as plain values
//! through [`TabPaper::follow_feed`]: never the config or the link, so a new
//! feed-to-paper rule is one more [`LiveSync`] field decided here. The fixed
//! order in a frame:
//!
//! 1. after `ReceiveSource`, [`LiveSync::Declared`] as
//!    [`TabCore::declared_sync`] reads it: the price tick, then the fill
//!    costs, both for the market the drain left the tab on — a symbol switch
//!    inside the drain forgets the old tick;
//! 2. after the whole frame, history policy included, [`LiveSync::Gate`]:
//!    the feed's sync judgement, which then stands for every door an order
//!    comes through until the next frame.
//!
//! The judgement itself is the feed state's ([`FeedState::sync_at`], which
//! also logs each edge of a pause).
//!
//! [`TabDrainPlan`]: quantick_chart_interaction::tab_drain_plan::TabDrainPlan
//! [`TabCore::declared_sync`]: crate::tab_core::TabCore::declared_sync
//! [`FeedState::sync_at`]: crate::feed_state::FeedState::sync_at

use std::borrow::BorrowMut;

use quantick_paper::PaperAccount;
use quantick_sources::sync::Desync;
use quantick_trading::FillCosts;
use rust_decimal::Decimal;

use crate::paper::TabPaper;

/// One point of a frame where the paper follows its feed; see the module
/// docs for when each comes.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveSync {
    /// What the feed declares for the tab's market: its price `tick`
    /// (`None` when it declares none) and the `costs` simulator fills are
    /// priced with.
    Declared {
        tick: Option<Decimal>,
        costs: FillCosts,
    },
    /// Whether new entries pause: `Some` while the chart is out of sync with
    /// its feed, `None` once it is back.
    Gate(Option<Desync>),
}

impl<A: BorrowMut<PaperAccount>> TabPaper<A> {
    /// Apply `sync`: the tick, then the costs, to the account; or the gate
    /// to the tab's entry pause. The caller keeps the module's order.
    pub fn follow_feed(&mut self, sync: LiveSync) {
        match sync {
            LiveSync::Declared { tick, costs } => {
                let account = self.account.borrow_mut();
                account.set_price_tick(tick);
                account.set_fill_costs(costs);
            }
            LiveSync::Gate(gate) => self.set_trade_gate(gate),
        }
    }
}

#[cfg(test)]
#[path = "live_sync_tests.rs"]
mod tests;
