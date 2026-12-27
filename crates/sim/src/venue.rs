//! The paper venue: [`Simulator`] as an implementation of
//! [`TradingVenue`].
//!
//! There is no wrapper type here on purpose. A `PaperVenue(Simulator)`
//! newtype would add a layer with no behaviour of its own — the simulator
//! *is* the paper venue, and every method below is the translation from a
//! venue-neutral request into the [`Command`] the simulator already
//! understood. Keeping [`Command`] is deliberate too: the strategy kernel
//! and the backtest harness speak it directly, and they are not talking to
//! a venue through a port — they are driving this specific simulator.
//!
//! What the translation is allowed to do is *nothing*. Every arm below maps
//! one request to one command; there is no validation, no defaulting and no
//! clamping in this file, because a second implementation of the port that
//! silently corrected its caller would make the two venues disagree about
//! the same gesture.

use quantick_engine::Trade;
use rust_decimal::Decimal;

use quantick_trading::{
    Book, Bracket, BracketTarget, CloseAmount, Command, EntryKind, FillCosts, Order, OrderId,
    OrderIntent, RejectReason, TradeOrigin, TradingVenue, VenueEvent,
};

use crate::simulator::{QueuedAction, Simulator};

impl TradingVenue for Simulator {
    fn set_fill_costs(&mut self, costs: FillCosts) {
        self.set_costs(costs);
    }

    fn set_origin(&mut self, origin: TradeOrigin) {
        Simulator::set_origin(self, origin);
    }

    fn only_reduce(&mut self, orders: Vec<OrderId>) {
        self.only_reduce = orders;
    }

    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        let command = match (intent.kind, intent.price) {
            (EntryKind::Market, _) => Command::PlaceMarket {
                side: intent.side,
                quantity: intent.quantity,
                bracket: intent.bracket,
            },
            (EntryKind::Limit, Some(price)) => Command::PlaceLimit {
                side: intent.side,
                quantity: intent.quantity,
                price,
                bracket: intent.bracket,
                cancel_at: intent.cancel_at,
                flat_only: intent.flat_only,
            },
            (EntryKind::Stop, Some(trigger)) => Command::PlaceStop {
                side: intent.side,
                quantity: intent.quantity,
                trigger,
                bracket: intent.bracket,
            },
            // `OrderIntent`'s constructors cannot build a priceless resting
            // order, so this is unreachable through the public API. It
            // refuses rather than panicking: an intent that arrived over a
            // wire one day must not be able to take a session down.
            (EntryKind::Limit | EntryKind::Stop, None) => {
                return vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)];
            }
        };
        self.apply(command)
    }

    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        self.apply(Command::ModifyOrder { id, price })
    }

    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        let command = match target {
            BracketTarget::Position => Command::SetBracket {
                stop_loss: bracket.stop_loss(),
                take_profit: bracket.take_profit(),
            },
            // The whole bracket travels, ladder and all: flattening it to
            // two levels here would make a ladder unreachable through the
            // very port that exists so callers need one vocabulary.
            BracketTarget::Order(id) => Command::SetOrderBracket { id, bracket },
        };
        self.apply(command)
    }

    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        self.apply(Command::CancelOrder { id })
    }

    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        self.apply(match amount {
            CloseAmount::All => Command::ClosePosition,
            CloseAmount::Partial(quantity) => Command::ClosePartial { quantity },
        })
    }

    fn flatten(&mut self) -> Vec<VenueEvent> {
        self.apply(Command::Flatten)
    }

    /// Working orders are cancelled at once; the position closes on the
    /// next print, like any market close, booked as the kill switch's.
    fn halt(&mut self) -> Vec<VenueEvent> {
        self.latch_kill()
    }

    fn resume(&mut self) -> Vec<VenueEvent> {
        self.halted = false;
        Vec::new()
    }

    fn halted(&self) -> bool {
        self.halted
    }

    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        Simulator::on_trade(self, trade)
    }

    fn seed(&mut self, trade: &Trade) {
        Simulator::seed(self, trade);
    }

    fn reset(&mut self) -> Vec<VenueEvent> {
        Simulator::reset(self)
    }

    fn mark_price(&self) -> Option<Decimal> {
        Simulator::mark_price(self)
    }

    fn mark_timestamp_ms(&self) -> Option<i64> {
        Simulator::mark_timestamp_ms(self)
    }

    fn book(&self) -> &Book {
        Simulator::book(self)
    }

    fn position_unknown(&self) -> bool {
        false
    }

    fn working_orders(&self) -> &[Order] {
        self.orders()
    }

    fn in_flight(&self) -> usize {
        self.queued().len()
    }

    fn closing(&self) -> Decimal {
        let open = (self.position()).map_or(Decimal::ZERO, |open| open.quantity);
        let closes = self.queued().iter().map(|action| match action {
            QueuedAction::Close(_) => open,
            QueuedAction::ClosePartial { quantity } => *quantity,
            QueuedAction::Entry(_) => Decimal::ZERO,
        });
        closes
            .fold(Decimal::ZERO, Decimal::saturating_add)
            .min(open)
    }

    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        out.extend(self.queued().iter().filter_map(|action| match action {
            QueuedAction::Entry(order) => Some(order.id),
            QueuedAction::Close(_) | QueuedAction::ClosePartial { .. } => None,
        }));
    }

    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        self.queued().iter().find_map(|action| match action {
            QueuedAction::Entry(order) if order.id == id => Some(order.as_ref()),
            _ => None,
        })
    }
}

#[cfg(test)]
#[path = "venue_tests.rs"]
mod venue_tests;
