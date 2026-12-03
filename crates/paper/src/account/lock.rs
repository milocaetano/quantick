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
use crate::trading_lock::{
    Entry, LockHandle, LockMarks, LockRefusal, MarkBasis, MarkDisplay, Verdict,
};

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

    /// What the lock's day rules hold against any entry on this account's
    /// route now, before an order is in view: what the entry buttons show.
    #[must_use]
    pub fn lock_standing(&self) -> Verdict {
        (self.lock.as_ref()).map_or(Verdict::Pass, |lock| lock.judge(self.route_kind(), None))
    }

    /// Where the lock's price-axis marks stand on this account's route
    /// (`crate::trading_lock::mark`): from the open position, else from an
    /// entry of `ticket_quantity` at the last price. `None` without a lock,
    /// with the daily-loss rule off, or flat with no price or quantity yet.
    #[must_use]
    pub fn lock_marks(&self, ticket_quantity: Option<Decimal>) -> Option<LockMarks> {
        let lock = self.lock.as_ref()?;
        let basis = match self.venue().position() {
            Some(open) => MarkBasis::Position {
                long: open.side == Side::Buy,
                entry: open.avg_price,
                quantity: open.quantity,
            },
            None => MarkBasis::Flat {
                price: self.mark_price()?,
                quantity: ticket_quantity?,
            },
        };
        // The grid a broker prints on, as `snap` reads it; the tape's
        // precision on the simulator.
        let tick = (self.price_tick)
            .filter(|_| self.route_kind() != Route::Sim)
            .unwrap_or_else(|| self.tick());
        lock.marks(self.route_kind(), &basis, tick)
    }

    /// How the trader wants the marks drawn.
    #[must_use]
    pub fn lock_mark(&self) -> MarkDisplay {
        self.lock_mark
    }

    /// Draw the marks as `display` asks.
    pub fn set_lock_mark(&mut self, display: MarkDisplay) {
        self.lock_mark = display;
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
        let (Some(open), Some(quantity)) = (self.venue().position(), quantity) else {
            return true;
        };
        open.side == side || quantity + self.pending(side, except) > open.quantity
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
        self.judge_entry(side, quantity, None, stop_points(bracket, reference))
    }

    /// The lock's word on moving working order `id` to `price`: judged as
    /// the entry it becomes there, its stop measured from the new price,
    /// when it would grow exposure.
    pub(super) fn lock_reprice(&self, id: OrderId, price: Decimal) -> LockGate {
        let orders = self.venue().working_orders();
        let Some(order) = orders.iter().find(|order| order.id == id) else {
            return Ok(None);
        };
        let stop = stop_points(&order.bracket, price);
        self.judge_entry(order.side, order.quantity, Some(id), stop)
    }

    fn judge_entry(
        &self,
        side: Side,
        quantity: Decimal,
        except: Option<OrderId>,
        stop_points: Option<Decimal>,
    ) -> LockGate {
        let Some(lock) = &self.lock else {
            return Ok(None);
        };
        if !self.grows_exposure(side, Some(quantity), except) {
            return Ok(None);
        }
        let entry = Entry {
            exposure: self.exposure_after(side, quantity, except),
            stop_points,
        };
        gate(lock.judge(self.route_kind(), Some(&entry)))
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

    /// The position on `side` once an order of `quantity` there fills, with
    /// every other order on that side working or in flight — `except` the
    /// one being judged — filled before it.
    fn exposure_after(&self, side: Side, quantity: Decimal, except: Option<OrderId>) -> Decimal {
        let filled = quantity + self.pending(side, except);
        match self.venue().position() {
            Some(open) if open.side == side => open.quantity + filled,
            Some(open) => (filled - open.quantity).max(Decimal::ZERO),
            None => filled,
        }
    }

    /// The quantity of every order on `side` working or in flight, but
    /// `except`.
    fn pending(&self, side: Side, except: Option<OrderId>) -> Decimal {
        let venue = self.venue();
        let mut in_flight = Vec::new();
        venue.in_flight_entries(&mut in_flight);
        let in_flight = in_flight
            .into_iter()
            .filter_map(|id| venue.in_flight_entry(id));
        (venue.working_orders().iter().chain(in_flight))
            .filter(|order| order.side == side && Some(order.id) != except)
            .map(|order| order.quantity)
            .sum()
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
