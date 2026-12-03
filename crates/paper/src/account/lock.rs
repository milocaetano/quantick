//! The account's doors to the trading lock (`crate::trading_lock`).
//!
//! Every order that would open or grow exposure is judged before it is sent
//! — a market press, a resting or named placement, a reversal, an armed
//! strategy's entry and the reprice of a working entry — on whatever route
//! the account trades; every close is counted as it is journaled. An order
//! that only reduces the position, a close, a cancel and a protective-leg
//! edit never ask.

use quantick_engine::Side;
use quantick_trading::{Bracket, ClosedTrade, OrderId, TradeMode};
use rust_decimal::Decimal;

use super::{PaperAccount, RiskRefusal};
use crate::route::Route;
use crate::trading_lock::{Entry, LockHandle, LockRefusal, Verdict};

/// Why an armed strategy's entry is refused while the trading lock stands.
pub const STRATEGY_ENTRY_LOCKED: &str = "the trading lock refuses new entries";

/// Why an entry never reached the venue: the risk per trade or the
/// trading lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryRefusal {
    Risk(RiskRefusal),
    Lock(LockRefusal),
}

impl EntryRefusal {
    /// The refusal as the trader reads it.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Risk(refusal) => refusal.sentence(),
            Self::Lock(refusal) => refusal.sentence.clone(),
        }
    }
}

/// The lock's word on an order about to go: `Ok` with the warning to say,
/// if any, or the refusal.
pub(super) type LockGate = Result<Option<LockRefusal>, LockRefusal>;

impl PaperAccount {
    /// Judge this account's entries by `lock` and count its closes there —
    /// the host's one lock, shared by every tab.
    pub fn set_trading_lock(&mut self, lock: LockHandle) {
        self.lock = Some(lock);
    }

    /// The lock this account answers to, once the host handed one.
    #[must_use]
    pub fn trading_lock(&self) -> Option<&LockHandle> {
        self.lock.as_ref()
    }

    /// Whether an order of `quantity` on `side` would open or grow exposure:
    /// anything but the other side of the open position, at no more than
    /// what is left of it once every order on that side already working or
    /// in flight — `except` the one being judged — has filled. An unknown
    /// size is treated as growing.
    #[must_use]
    pub fn grows_exposure(
        &self,
        side: Side,
        quantity: Option<Decimal>,
        except: Option<OrderId>,
    ) -> bool {
        let venue = self.venue();
        let (Some(open), Some(quantity)) = (venue.position(), quantity) else {
            return true;
        };
        let mut in_flight = Vec::new();
        venue.in_flight_entries(&mut in_flight);
        let in_flight = in_flight
            .into_iter()
            .filter_map(|id| venue.in_flight_entry(id));
        let reducing: Decimal = (venue.working_orders().iter().chain(in_flight))
            .filter(|order| order.side == side && Some(order.id) != except)
            .map(|order| order.quantity)
            .sum();
        open.side == side || quantity + reducing > open.quantity
    }

    /// The lock's word on an order of `quantity` on `side` at `reference`,
    /// protected by `bracket`. One that only reduces always goes.
    pub(super) fn lock_entry(
        &self,
        side: Side,
        quantity: Decimal,
        reference: Decimal,
        bracket: &Bracket,
    ) -> LockGate {
        let Some(lock) = &self.lock else {
            return Ok(None);
        };
        if !self.grows_exposure(side, Some(quantity), None) {
            return Ok(None);
        }
        let entry = Entry {
            exposure: self.exposure_after(side, quantity),
            stop_points: stop_points(bracket, reference),
        };
        gate(lock.judge(self.route_kind(), Some(&entry)))
    }

    /// The lock's word on moving working order `id`: only the day's rules,
    /// and only when the order would grow exposure.
    pub(super) fn lock_reprice(&self, id: OrderId) -> LockGate {
        let Some(lock) = &self.lock else {
            return Ok(None);
        };
        let orders = self.venue().working_orders();
        let grows = (orders.iter().find(|order| order.id == id))
            .is_some_and(|order| self.grows_exposure(order.side, Some(order.quantity), Some(id)));
        if !grows {
            return Ok(None);
        }
        gate(lock.judge(self.route_kind(), None))
    }

    /// Count a journaled close on the route it closed on.
    pub(super) fn count_close(&self, trade: &ClosedTrade, broker_account: Option<TradeMode>) {
        if let Some(lock) = &self.lock {
            lock.record_close(broker_account.map_or(Route::Sim, Route::of_mode), trade);
        }
    }

    /// Post the lock's refusal as the toast, in the route's word.
    pub(super) fn say_lock_refusal(&mut self, refusal: &LockRefusal) {
        let word = self.route_kind().word();
        self.set_toast(format!("{word}: {}", refusal.sentence));
    }

    /// Post a warn-mode breach after the order went, over its fill toast:
    /// the one slot shows the newest, and the breach is the news.
    pub(super) fn say_lock_warning(&mut self, warning: Option<LockRefusal>) {
        if let Some(warning) = warning {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: lock warning - {}", warning.sentence));
        }
    }

    /// The position on `side` once an order of `quantity` there fills.
    fn exposure_after(&self, side: Side, quantity: Decimal) -> Decimal {
        match self.venue().position() {
            Some(open) if open.side == side => open.quantity + quantity,
            Some(open) => (quantity - open.quantity).max(Decimal::ZERO),
            None => quantity,
        }
    }
}

fn gate(verdict: Verdict) -> LockGate {
    match verdict {
        Verdict::Pass => Ok(None),
        Verdict::Warn(warning) => Ok(Some(warning)),
        Verdict::Refuse(refusal) => Err(refusal),
    }
}

/// How far the entry's farthest stop sits from `reference`, per contract;
/// `None` when any part of the exit carries no stop.
fn stop_points(bracket: &Bracket, reference: Decimal) -> Option<Decimal> {
    let mut farthest: Option<Decimal> = None;
    for part in bracket.parts() {
        let distance = (reference - part.stop_loss?).abs();
        farthest = Some(farthest.map_or(distance, |far| far.max(distance)));
    }
    farthest
}
