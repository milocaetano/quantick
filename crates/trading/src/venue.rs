//! The port every execution backend implements.
//!
//! One trait stands between the surfaces a trader touches — the chart's
//! order-entry gestures, the ticket, the control-plane actions — and the
//! thing that actually executes. Today the only implementation is the
//! deterministic paper simulator in `quantick-sim`; a real broker adapter
//! docks here without any of those surfaces learning a second vocabulary.
//!
//! # What the trait is careful *not* to assume
//!
//! - **Not that the caller drives time.** [`TradingVenue::on_trade`] hands
//!   the venue the tape. A paper venue *is* the tape and fills from it; a
//!   real venue takes it as the market it quotes against and reports its own
//!   fills through the same event stream whenever they arrive. Either way the
//!   caller's loop is the same, and neither kind reads a wall clock.
//! - **Not that a command succeeds.** Every write returns the events it
//!   caused, and a refusal is one of them ([`VenueEvent::Rejected`]) rather
//!   than an error type the caller may forget to render. Refusals are the
//!   curriculum: they are meant to reach the trader verbatim.
//! - **Not that reads are cheap to build.** Every read borrows what the venue
//!   already holds. A chart repaints these per frame, per pane, so a port
//!   that made the caller allocate to ask "am I in?" would be the wrong port.

use quantick_engine::Trade;
use rust_decimal::Decimal;

use crate::costs::FillCosts;
use crate::events::VenueEvent;
use crate::intent::{BracketTarget, CloseAmount, OrderIntent};
use crate::order::{Bracket, Order, OrderId};
use crate::origin::TradeOrigin;
use crate::position::{Book, ClosedTrade, Position};

/// What a venue that lists a position it could not read says, and why it
/// refuses an entry then ([`TradingVenue::position_unknown`]).
pub const POSITION_UNKNOWN: &str = "the broker lists a position here that could not be read: its side, size, price or stop is unknown, so new orders are refused and the trading lock does not count its result - check the terminal; Flatten still asks the broker to close it";

/// An execution backend: orders in, fills and refusals out.
///
/// Object-safe on purpose — a chart holds one of these behind a `Box` and
/// must not be generic over which venue it is talking to.
pub trait TradingVenue {
    // --- writes -------------------------------------------------------

    /// Place an order. The returned events say whether it was accepted
    /// ([`VenueEvent::Placed`]) or refused ([`VenueEvent::Rejected`]).
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent>;

    /// Move a working order to a new price, validated as if it were being
    /// placed there.
    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent>;

    /// Replace the protective prices of a position or a working order,
    /// wholesale — a `None` leg clears that side.
    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent>;

    /// Remove a working order without filling it.
    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent>;

    /// Close all or part of the open position at the market.
    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent>;

    /// Cancel every working order and close the position.
    fn flatten(&mut self) -> Vec<VenueEvent>;

    /// Latch the kill switch: take what is working and open off, and refuse
    /// every new entry and every price move ([`RejectReason::KillHalted`])
    /// until [`Self::resume`]. Cancels, closes and tightened stops still go.
    ///
    /// [`RejectReason::KillHalted`]: crate::RejectReason::KillHalted
    fn halt(&mut self) -> Vec<VenueEvent>;

    /// Ask to clear the kill switch. A venue whose latch lives elsewhere
    /// stays [`Self::halted`] until that latch says it is clear.
    fn resume(&mut self) -> Vec<VenueEvent>;

    /// Whether the kill switch is latched.
    fn halted(&self) -> bool;

    /// Price later fills with `costs`. A simulator applies them; a broker
    /// charges what it charges, so the default ignores them.
    fn set_fill_costs(&mut self, costs: FillCosts) {
        let _ = costs;
    }

    /// Stamp the orders submitted from now on, and what they open, with
    /// `origin` until told otherwise. A venue that cannot record who placed
    /// an order ignores it, and its orders and trades carry none.
    fn set_origin(&mut self, origin: TradeOrigin) {
        let _ = origin;
    }

    /// From now on `orders`, and no others, may only reduce the position: one
    /// reached fills for no more than is open and its rest is cancelled
    /// ([`CancelReason::PositionClosed`](crate::CancelReason::PositionClosed)).
    /// A venue whose orders fill elsewhere cannot promise it and ignores it.
    fn only_reduce(&mut self, orders: Vec<OrderId>) {
        let _ = orders;
    }

    // --- the market ---------------------------------------------------

    /// Show the venue a trade. See the module doc for why this is not
    /// "advance the simulation".
    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent>;

    /// Show the venue a price without letting it act on one: backfill and
    /// paged history establish where the market is, and filling against
    /// them would be trading on the past.
    fn seed(&mut self, trade: &Trade);

    /// Abandon everything: the timeline the position was built on is gone
    /// (a replay seek, a symbol switch). The venue closes at the last mark
    /// and says so rather than pretending a continuity it cannot have.
    fn reset(&mut self) -> Vec<VenueEvent>;

    // --- reads --------------------------------------------------------

    /// The last price the venue was shown, or `None` before the first one.
    fn mark_price(&self) -> Option<Decimal>;

    /// Venue time of that last price. Not a wall clock: it is the market's
    /// own timestamp, so a replay and a live session read the same way.
    fn mark_timestamp_ms(&self) -> Option<i64>;

    /// The venue's position bookkeeping, which the reads below are answered
    /// from. A decorator forwards this one read and inherits them.
    fn book(&self) -> &Book;

    /// The open net position, if there is one.
    fn position(&self) -> Option<&Position> {
        self.book().position()
    }

    /// Whether the venue lists an own position it could not read: then
    /// [`Self::position`] is `None` and does not mean flat. Until a state
    /// reads, entries are refused, no close is sized, and a flatten still
    /// goes out. No default: a venue that cannot list one says so itself.
    fn position_unknown(&self) -> bool;

    /// Orders resting at a price, in placement order.
    fn working_orders(&self) -> &[Order];

    /// Actions accepted but not yet answered by the market — a market
    /// order between the click and the print that fills it, a close
    /// waiting for the same; at a broker, everything sent that may still
    /// change the position. A count rather than the actions themselves:
    /// nothing paints them, and most callers only ask whether the account
    /// is truly idle.
    fn in_flight(&self) -> usize;

    /// How much of the open position closes on their way may still take off:
    /// those sent and not yet seen in [`Self::position`], and all of it while
    /// an exit waits. Never more than it holds, and zero while flat. An unclear
    /// close ([`crate::BrokerVenue::unclear_closes`]) whose answer is not waited
    /// for any more is not in it. No default: a
    /// venue that says nothing lets the entry pause and the trading lock take
    /// an order that opens the other side for one that only reduces.
    fn closing(&self) -> Decimal;

    /// The *entries* among those, appended to `out`, oldest first. A
    /// caller-owned buffer rather than a returned `Vec` because the one
    /// surface that needs the ids ("cancel everything working") is also
    /// the one that must not allocate a vector per frame to find out
    /// there is nothing to cancel. Venues with nothing in flight append
    /// nothing.
    fn in_flight_entries(&self, out: &mut Vec<OrderId>);

    /// The in-flight entry `id`, side and size included, while the venue
    /// still holds it unanswered. Every venue answers it: the entry pause
    /// counts these against the position, so a silent `None` would let an
    /// order that grows exposure through.
    fn in_flight_entry(&self, id: OrderId) -> Option<&Order>;

    /// Round trips completed this session, oldest first.
    fn closed_trades(&self) -> &[ClosedTrade] {
        self.book().closed_trades()
    }

    /// Realized profit this session, in points, after fees.
    fn realized_points(&self) -> Decimal {
        self.book().realized_points()
    }

    // --- derived ------------------------------------------------------

    /// Nothing open, nothing working, nothing in flight.
    fn is_idle(&self) -> bool {
        self.position().is_none()
            && !self.position_unknown()
            && self.working_orders().is_empty()
            && self.in_flight() == 0
    }

    /// The working order with this id, if it is still working.
    fn working_order(&self, id: OrderId) -> Option<&Order> {
        self.working_orders().iter().find(|order| order.id == id)
    }
}
