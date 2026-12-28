//! The simulator core: prints and commands in, fills and closures out.

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use quantick_trading::{
    Book, CancelReason, ClosedTrade, Command, EntryKind, ExitReason, Fill, FillCosts, FillRole,
    Order, OrderId, Position, TradeOrigin, VenueEvent,
};

#[path = "simulator_commands.rs"]
mod commands;
#[path = "simulator_fills.rs"]
mod fills;

/// A market action waiting for the next print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedAction {
    /// A market entry order. Boxed: an entry carries its exit ladder and
    /// dwarfs the other variants, and the queue is walked once per print.
    Entry(Box<Order>),
    /// A close of the whole position, booked with its reason (the user's,
    /// or the kill switch's). If the position is already gone when the
    /// print arrives (a bracket fired first), the close dissolves — there
    /// is nothing left for it to close.
    Close(ExitReason),
    /// A user partial close, clamped to the open quantity at fill time.
    /// Dissolves like [`QueuedAction::Close`] when the position is gone.
    ClosePartial { quantity: Decimal },
}

/// The last print seen — the only "now" the simulator knows.
#[derive(Debug, Clone, Copy)]
struct Mark {
    timestamp_ms: i64,
    agg_id: u64,
    price: Decimal,
}

/// Deterministic paper-trading state machine for one instrument. See the
/// crate doc for the fill model and the per-print processing order.
#[derive(Debug, Default)]
pub struct Simulator {
    next_id: u64,
    next_oco: u64,
    mark: Option<Mark>,
    /// Market actions awaiting the next print, in command order.
    queue: Vec<QueuedAction>,
    /// Resting limit/stop entries, in placement order.
    resting: Vec<Order>,
    /// The position and its round trips, and what each fill costs beyond
    /// its print (free by default).
    book: Book,
    /// Who the entries placed from now on are for. Unrecorded until a host
    /// says: a backtest's strategy is nobody's hand, and its trades say so.
    origin: Option<TradeOrigin>,
    /// Placed orders that may only reduce the position now, as told last.
    pub(crate) only_reduce: Vec<OrderId>,
    /// The kill switch is latched: entries and loosened stops are refused.
    pub(crate) halted: bool,
}

impl Simulator {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stamp the entries placed from now on with `origin`; an order already
    /// working keeps the one it was placed with.
    pub fn set_origin(&mut self, origin: TradeOrigin) {
        self.origin = Some(origin);
    }

    /// A simulator whose fills pay `costs`.
    #[must_use]
    pub fn with_costs(costs: FillCosts) -> Self {
        let mut sim = Self::default();
        sim.book.set_costs(costs);
        sim
    }

    /// Price fills from the next print on with `costs`, for
    /// [`TradingVenue::set_fill_costs`](quantick_trading::TradingVenue::set_fill_costs).
    /// A trade already open closes under the new costs: they apply where a
    /// fill happens.
    pub(crate) fn set_costs(&mut self, costs: FillCosts) {
        self.book.set_costs(costs);
    }

    /// Update the mark from history without ever filling against it —
    /// backfill happened before the session; trading on it would be
    /// look-ahead.
    pub fn seed(&mut self, trade: &Trade) {
        self.mark = Some(Mark {
            timestamp_ms: trade.timestamp_ms,
            agg_id: trade.agg_id,
            price: trade.price,
        });
    }

    /// Last price seen (live or seeded), if any.
    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.mark.map(|mark| mark.price)
    }

    /// Venue time of the last print seen (live or seeded), if any — the
    /// only "now" an open trade's age can honestly be measured against.
    #[must_use]
    pub fn mark_timestamp_ms(&self) -> Option<i64> {
        self.mark.map(|mark| mark.timestamp_ms)
    }

    #[must_use]
    pub fn position(&self) -> Option<&Position> {
        self.book.position()
    }

    /// The position bookkeeping the reads are answered from.
    #[must_use]
    pub fn book(&self) -> &Book {
        &self.book
    }

    /// Resting limit/stop entries, in placement order.
    #[must_use]
    pub fn orders(&self) -> &[Order] {
        &self.resting
    }

    /// Market actions awaiting the next print, in command order.
    #[must_use]
    pub fn queued(&self) -> &[QueuedAction] {
        &self.queue
    }

    /// Every round trip completed this session, oldest first.
    #[must_use]
    pub fn closed_trades(&self) -> &[ClosedTrade] {
        self.book.closed_trades()
    }

    /// Sum of closed-trade profits after fees, in points.
    #[must_use]
    pub fn realized_points(&self) -> Decimal {
        self.book.realized_points()
    }

    /// Apply a user command. Refusals come back as a single
    /// [`VenueEvent::Rejected`] whose reason says what to do instead.
    pub fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        match self.dispatch(command) {
            Ok(events) => events,
            Err(reason) => vec![VenueEvent::Rejected(reason)],
        }
    }

    /// Process one print. The processing order is fixed and documented in
    /// the crate doc: brackets, then queued market actions, then resting
    /// orders; the mark updates last, so entries filled by this print arm
    /// their brackets from the next one.
    pub fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        let price = trade.price;

        // 1) Position brackets, armed on prints before this one. The stop
        //    is checked first; validation keeps stop < take profit apart,
        //    so one print can never satisfy both.
        if let Some(position) = self.book.position() {
            let stop_hit = position.stop_loss.is_some_and(|level| match position.side {
                Side::Buy => price <= level,
                Side::Sell => price >= level,
            });
            let exit_side = position.side.opposite();
            let target = position
                .take_profit
                .filter(|level| self.book.costs().limit_reached(exit_side, *level, price));
            if stop_hit {
                // A stop is a market order once touched: it fills at the
                // print, so a gap fills honestly worse than the trigger.
                self.exit_position(
                    self.book.costs().slipped(exit_side, price),
                    trade,
                    ExitReason::StopLoss,
                    FillRole::StopLoss,
                    &mut events,
                );
            } else if let Some(level) = target {
                // A take profit is a resting limit: it fills at its own
                // price.
                self.exit_position(
                    level,
                    trade,
                    ExitReason::TakeProfit,
                    FillRole::TakeProfit,
                    &mut events,
                );
            }
        }

        // 1b) The ladder's protective legs, armed on prints before this
        //     one and walked in the order the trader listed their parts. A
        //     print can reach several - a gap through two stops fires both -
        //     and each reduces the position by its own part's quantity.
        self.fire_protective_legs(price, trade, &mut events);

        // 2) Queued market actions, in command order.
        for action in std::mem::take(&mut self.queue) {
            match action {
                QueuedAction::Entry(order) => {
                    let at = self.book.costs().slipped(order.side, price);
                    if let Some(rest) = self.fill_order_at(*order, at, trade, &mut events) {
                        self.queue.push(QueuedAction::Entry(Box::new(rest)));
                    }
                }
                QueuedAction::Close(reason) => {
                    if let Some(side) = self.book.position().map(|open| open.side.opposite()) {
                        self.exit_position(
                            self.book.costs().slipped(side, price),
                            trade,
                            reason,
                            FillRole::Close,
                            &mut events,
                        );
                    }
                }
                QueuedAction::ClosePartial { quantity } => {
                    if let Some(side) = self.book.position().map(|open| open.side.opposite()) {
                        let at = self.book.costs().slipped(side, price);
                        self.close_partial_at(quantity, at, trade, &mut events);
                    }
                }
            }
        }

        // 3) Resting orders, in placement order. The cancel-at check comes
        //    first, but never races the fill: placement validation keeps the
        //    two levels on opposite sides of the market, so one print price
        //    cannot satisfy both. Protective legs had their turn in phase 1b
        //    and never fill as entries: they stay in the list, where a fill
        //    below finds those of the position it ends.
        let (legs, entries) = std::mem::take(&mut self.resting)
            .into_iter()
            .partition(Order::is_protective);
        self.resting = legs;
        let mut kept = Vec::new();
        for order in entries {
            // Resting orders always carry a price by construction.
            let Some(level) = order.price else {
                kept.push(order);
                continue;
            };
            let price_cancelled = order.kind == EntryKind::Limit
                && order.cancel_at.is_some_and(|cancel| match order.side {
                    Side::Buy => price >= cancel,
                    Side::Sell => price <= cancel,
                });
            if price_cancelled {
                events.push(VenueEvent::Cancelled {
                    order,
                    reason: CancelReason::PriceTouched,
                });
                continue;
            }
            let fill_at = match (order.kind, order.side) {
                (EntryKind::Limit, side) if self.book.costs().limit_reached(side, level, price) => {
                    Some(level)
                }
                (EntryKind::Stop, Side::Buy) if price >= level => {
                    Some(self.book.costs().slipped(Side::Buy, price))
                }
                (EntryKind::Stop, Side::Sell) if price <= level => {
                    Some(self.book.costs().slipped(Side::Sell, price))
                }
                _ => None,
            };
            match fill_at {
                // A flat-only order whose moment arrives over an open
                // position stands down at that moment — never before it
                // (the position may close first), never after (filling
                // would trade against a position its owner never saw).
                Some(_) if order.flat_only && self.book.position().is_some() => {
                    events.push(VenueEvent::Cancelled {
                        order,
                        reason: CancelReason::AccountOccupied,
                    });
                }
                Some(at) => kept.extend(self.fill_order_at(order, at, trade, &mut events)),
                None => kept.push(order),
            }
        }
        // Back in placement order, which is the order of the ids.
        self.resting.append(&mut kept);
        self.resting.sort_by_key(|order| order.id);

        // No protective leg outlives the position it protects: an orphan
        // would exit a position nobody holds on some later print.
        if self.book.position().is_none() {
            self.sweep_protective(CancelReason::PositionClosed, &mut events);
        }

        // 4) The mark updates last; a position that survived the print has
        //    been exposed to its price, which the excursions must remember.
        self.book.observe(price);
        self.mark = Some(Mark {
            timestamp_ms: trade.timestamp_ms,
            agg_id: trade.agg_id,
            price,
        });
        events
    }

    /// Discard pending state and flatten at the last mark. For when the
    /// source rebuilds its timeline (a replay seek): closed bars cannot be
    /// un-closed, and a position cannot honestly survive into a rewritten
    /// past. Completed trades and realized points are kept — they happened.
    pub fn reset(&mut self) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        for action in std::mem::take(&mut self.queue) {
            if let QueuedAction::Entry(order) = action {
                events.push(VenueEvent::Cancelled {
                    order: *order,
                    reason: CancelReason::Reset,
                });
            }
        }
        for order in std::mem::take(&mut self.resting) {
            events.push(VenueEvent::Cancelled {
                order,
                reason: CancelReason::Reset,
            });
        }
        // A position can only exist after a print, so the mark is present
        // whenever the position is.
        if let (Some(position), Some(mark)) = (self.book.position(), self.mark) {
            // A forced flatten is a market close like any other.
            let side = position.side.opposite();
            let fill = Fill {
                timestamp_ms: mark.timestamp_ms,
                agg_id: mark.agg_id,
                side,
                price: self.book.costs().slipped(side, mark.price),
                quantity: position.quantity,
                role: FillRole::Reset,
            };
            self.book_exit(fill, ExitReason::Reset, &mut events);
        }
        // Nothing open outlives the timeline, mark or no mark.
        self.book.set_position(None);
        self.mark = None;
        events
    }
}

#[cfg(test)]
#[path = "simulator_tests.rs"]
mod simulator_tests;
