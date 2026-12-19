//! A second implementation of [`TradingVenue`], so the port has more than
//! one.
//!
//! Its whole job is to be *unlike* the paper simulator. It has no fill model
//! — a test says when an order fills, and at what price — so a caller that
//! works against this venue is a caller that assumed nothing about how
//! execution happens. Anything paper-specific that leaks into the port stops
//! compiling here, which is the point.
//!
//! It sits behind the `fake` feature as well as `#[cfg(test)]`: the
//! implementations that have to prove themselves against it live in other
//! crates, which enable the feature from `[dev-dependencies]` only.

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use crate::events::{CancelReason, RejectReason, VenueEvent};
use crate::fill::{ExitReason, Fill, FillRole};
use crate::intent::{BracketTarget, CloseAmount, OrderIntent};
use crate::order::{Bracket, Order, OrderId, OrderRole};
use crate::position::{Book, ClosedTrade};
use crate::venue::TradingVenue;

/// A scriptable venue: it accepts what it is told to accept, and fills what
/// it is told to fill.
#[derive(Debug, Default)]
pub struct FakeVenue {
    next_id: u64,
    mark: Option<Decimal>,
    last_ms: i64,
    last_agg_id: u64,
    resting: Vec<Order>,
    queued: Vec<Order>,
    book: Book,
    /// Every intent this venue was handed, in order. What a test asserts
    /// the caller *asked for*, independently of what happened next.
    pub submitted: Vec<OrderIntent>,
    /// The refusal to answer the next write with, if a test armed one.
    refusal: Option<RejectReason>,
    halted: bool,
}

impl FakeVenue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Answer the next write with this refusal instead of acting on it.
    pub fn refuse_next(&mut self, reason: RejectReason) {
        self.refusal = Some(reason);
    }

    /// Fill a working order at `price`, whatever the market has done — the
    /// fake has no tape and no opinion about when an order should fill.
    pub fn fill(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        let Some(index) = self.resting.iter().position(|order| order.id == id) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        let order = self.resting.remove(index);
        let mut events = Vec::new();
        self.execute(&order, price, FillRole::Entry(order.id), &mut events);
        events
    }

    /// Take the refusal a test armed, if there is one.
    fn refused(&mut self) -> Option<Vec<VenueEvent>> {
        self.refusal
            .take()
            .map(|reason| vec![VenueEvent::Rejected(reason)])
    }

    fn allocate(&mut self, intent: OrderIntent) -> Order {
        let id = OrderId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        Order {
            id,
            side: intent.side,
            kind: intent.kind,
            price: intent.price,
            quantity: intent.quantity,
            bracket: intent.bracket,
            cancel_at: intent.cancel_at,
            flat_only: intent.flat_only,
            placed_ms: self.last_ms,
            // The fake models no ladder: it arms the position pair a plain
            // bracket carries and nothing else, which is exactly the part of
            // the contract the parity tests hold both venues to.
            role: OrderRole::Entry,
            oco: None,
            reduce_only: false,
            origin: None,
        }
    }

    /// Apply one execution to the net position, closing before opening.
    fn execute(
        &mut self,
        order: &Order,
        price: Decimal,
        role: FillRole,
        events: &mut Vec<VenueEvent>,
    ) {
        let fill = Fill {
            timestamp_ms: self.last_ms,
            agg_id: self.last_agg_id,
            side: order.side,
            price,
            quantity: order.quantity,
            role,
        };
        events.push(VenueEvent::Filled(fill));
        let closed = self
            .book
            .fill(&fill, ExitReason::Reversal, order.origin.as_ref());
        events.extend(closed.map(closed_event));
        if let Some(position) = self.book.position_mut()
            && !order.bracket.is_empty()
        {
            position.stop_loss = order.bracket.stop_loss();
            position.take_profit = order.bracket.take_profit();
        }
    }

    /// Close `quantity` of the position at the last mark, or at its entry
    /// before any mark. No fill event: the fake answers a close at once.
    fn close_at_mark(&mut self, quantity: Decimal, reason: ExitReason) -> Option<VenueEvent> {
        let open = self.book.position()?;
        let fill = Fill {
            timestamp_ms: self.last_ms,
            agg_id: self.last_agg_id,
            side: open.side.opposite(),
            price: self.mark.unwrap_or(open.avg_price),
            quantity,
            role: FillRole::Close,
        };
        self.book.fill(&fill, reason, None).map(closed_event)
    }
}

fn closed_event(trade: ClosedTrade) -> VenueEvent {
    VenueEvent::Closed {
        trade,
        broker_account: None,
    }
}

impl TradingVenue for FakeVenue {
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        self.submitted.push(intent);
        if self.halted {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        if let Some(refusal) = self.refused() {
            return refusal;
        }
        let order = self.allocate(intent);
        let placed = VenueEvent::Placed(order.clone());
        if intent.rests() {
            self.resting.push(order);
        } else {
            self.queued.push(order);
        }
        vec![placed]
    }

    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        if let Some(refusal) = self.refused() {
            return refusal;
        }
        let Some(order) = self.resting.iter_mut().find(|order| order.id == id) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        order.price = Some(price);
        vec![VenueEvent::Updated(order.clone())]
    }

    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        if let Some(refusal) = self.refused() {
            return refusal;
        }
        match target {
            BracketTarget::Position => {
                let Some(position) = self.book.position_mut() else {
                    return vec![VenueEvent::Rejected(RejectReason::NoPosition)];
                };
                position.stop_loss = bracket.stop_loss();
                position.take_profit = bracket.take_profit();
                vec![VenueEvent::BracketSet {
                    stop_loss: bracket.stop_loss(),
                    take_profit: bracket.take_profit(),
                }]
            }
            BracketTarget::Order(id) => {
                let Some(order) = self.resting.iter_mut().find(|order| order.id == id) else {
                    return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
                };
                order.bracket = bracket;
                vec![VenueEvent::Updated(order.clone())]
            }
        }
    }

    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        if let Some(refusal) = self.refused() {
            return refusal;
        }
        let Some(index) = self.resting.iter().position(|order| order.id == id) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        vec![VenueEvent::Cancelled {
            order: self.resting.remove(index),
            reason: CancelReason::User,
        }]
    }

    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        if let Some(refusal) = self.refused() {
            return refusal;
        }
        let Some(open) = self.book.position().map(|open| open.quantity) else {
            return vec![VenueEvent::Rejected(RejectReason::NoPosition)];
        };
        let wanted = match amount {
            CloseAmount::All => open,
            CloseAmount::Partial(quantity) => quantity.min(open),
        };
        self.close_at_mark(wanted, ExitReason::Manual)
            .into_iter()
            .collect()
    }

    fn flatten(&mut self) -> Vec<VenueEvent> {
        let mut events: Vec<VenueEvent> = self
            .resting
            .drain(..)
            .chain(self.queued.drain(..))
            .map(|order| VenueEvent::Cancelled {
                order,
                reason: CancelReason::Flatten,
            })
            .collect();
        if self.book.position().is_some() {
            events.extend(self.close(CloseAmount::All));
        }
        events
    }

    fn halt(&mut self) -> Vec<VenueEvent> {
        self.halted = true;
        self.flatten()
    }

    fn resume(&mut self) -> Vec<VenueEvent> {
        self.halted = false;
        Vec::new()
    }

    fn halted(&self) -> bool {
        self.halted
    }

    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        self.seed(trade);
        // The only automatic behaviour the fake has: a market order was
        // accepted for "the next print", so the next print is when it
        // happens. A resting order waits for an explicit `fill`.
        let queued = std::mem::take(&mut self.queued);
        let mut events = Vec::new();
        for order in queued {
            self.execute(&order, trade.price, FillRole::Entry(order.id), &mut events);
        }
        events
    }

    fn seed(&mut self, trade: &Trade) {
        self.mark = Some(trade.price);
        self.last_ms = trade.timestamp_ms;
        self.last_agg_id = trade.agg_id;
        self.book.observe(trade.price);
    }

    fn reset(&mut self) -> Vec<VenueEvent> {
        let mut events: Vec<VenueEvent> = self
            .resting
            .drain(..)
            .chain(self.queued.drain(..))
            .map(|order| VenueEvent::Cancelled {
                order,
                reason: CancelReason::Reset,
            })
            .collect();
        if let Some(quantity) = self.book.position().map(|open| open.quantity) {
            events.extend(self.close_at_mark(quantity, ExitReason::Reset));
        }
        self.mark = None;
        events
    }

    fn mark_price(&self) -> Option<Decimal> {
        self.mark
    }

    fn mark_timestamp_ms(&self) -> Option<i64> {
        self.mark.map(|_| self.last_ms)
    }

    fn book(&self) -> &Book {
        &self.book
    }

    fn working_orders(&self) -> &[Order] {
        &self.resting
    }

    fn in_flight(&self) -> usize {
        self.queued.len()
    }

    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        // Everything this venue queues is an entry: it answers a close at
        // once, against its own last mark.
        out.extend(self.queued.iter().map(|order| order.id));
    }

    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        self.queued.iter().find(|order| order.id == id)
    }
}

/// A print, for tests that need to move a fake venue's market.
#[must_use]
pub fn print_at(agg_id: u64, price: Decimal, timestamp_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}
