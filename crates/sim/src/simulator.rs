//! The simulator core: prints and commands in, fills and closures out.

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use quantick_trading::{
    Book, Bracket, CancelReason, ClosedTrade, Command, EntryKind, ExitPart, ExitReason, Fill,
    FillCosts, FillRole, OcoId, Order, OrderId, OrderRole, Position, RejectReason, TradeOrigin,
    VenueEvent,
};

/// A market action waiting for the next print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedAction {
    /// A market entry order. Boxed: an entry carries its exit ladder and
    /// dwarfs the other variants, and the queue is walked once per print.
    Entry(Box<Order>),
    /// A user close. If the position is already gone when the print
    /// arrives (a bracket fired first), the close dissolves — there is
    /// nothing left for it to close.
    Close,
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
                    self.fill_entry_at(&order, at, trade, &mut events);
                }
                QueuedAction::Close => {
                    if let Some(side) = self.book.position().map(|open| open.side.opposite()) {
                        self.exit_position(
                            self.book.costs().slipped(side, price),
                            trade,
                            ExitReason::Manual,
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
        //    cannot satisfy both.
        let resting = std::mem::take(&mut self.resting);
        let mut kept = Vec::with_capacity(resting.len());
        for order in resting {
            // Protective legs had their turn in phase 1b; they never fill as
            // entries, whatever their price says.
            if order.is_protective() {
                kept.push(order);
                continue;
            }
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
                Some(at) => self.fill_entry_at(&order, at, trade, &mut events),
                None => kept.push(order),
            }
        }
        // An entry filled by this print installed its legs into the list
        // while it was taken, so they are collected here rather than
        // overwritten. They are the newest orders, so they sit last.
        kept.extend(std::mem::take(&mut self.resting));
        self.resting = kept;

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

    fn dispatch(&mut self, command: Command) -> Result<Vec<VenueEvent>, RejectReason> {
        match command {
            Command::PlaceMarket {
                side,
                quantity,
                bracket,
            } => {
                let mark = self.mark.ok_or(RejectReason::NoMarketPrice)?;
                require_positive_quantity(quantity)?;
                validate_bracket(side, mark.price, bracket)?;
                let order = self.make_order(
                    side,
                    EntryKind::Market,
                    None,
                    quantity,
                    bracket,
                    None,
                    false,
                    mark.timestamp_ms,
                );
                let placed = VenueEvent::Placed(order.clone());
                self.queue.push(QueuedAction::Entry(Box::new(order)));
                Ok(vec![placed])
            }
            Command::PlaceLimit {
                side,
                quantity,
                price,
                bracket,
                cancel_at,
                flat_only,
            } => {
                let mark = self.mark.ok_or(RejectReason::NoMarketPrice)?;
                require_positive_quantity(quantity)?;
                require_positive_price(price)?;
                validate_limit_side(side, price, mark.price)?;
                validate_bracket(side, price, bracket)?;
                if let Some(cancel) = cancel_at {
                    require_positive_price(cancel)?;
                    validate_cancel_at_side(side, cancel, mark.price)?;
                }
                let order = self.make_order(
                    side,
                    EntryKind::Limit,
                    Some(price),
                    quantity,
                    bracket,
                    cancel_at,
                    flat_only,
                    mark.timestamp_ms,
                );
                let placed = VenueEvent::Placed(order.clone());
                self.resting.push(order);
                Ok(vec![placed])
            }
            Command::PlaceStop {
                side,
                quantity,
                trigger,
                bracket,
            } => {
                let mark = self.mark.ok_or(RejectReason::NoMarketPrice)?;
                require_positive_quantity(quantity)?;
                require_positive_price(trigger)?;
                validate_stop_side(side, trigger, mark.price)?;
                validate_bracket(side, trigger, bracket)?;
                let order = self.make_order(
                    side,
                    EntryKind::Stop,
                    Some(trigger),
                    quantity,
                    bracket,
                    None,
                    false,
                    mark.timestamp_ms,
                );
                let placed = VenueEvent::Placed(order.clone());
                self.resting.push(order);
                Ok(vec![placed])
            }
            Command::ModifyOrder { id, price } => {
                let mark = self.mark.ok_or(RejectReason::NoMarketPrice)?;
                require_positive_price(price)?;
                let Some(order) = self.resting.iter_mut().find(|order| order.id == id) else {
                    return Err(RejectReason::UnknownOrder(id));
                };
                match order.kind {
                    EntryKind::Limit => validate_limit_side(order.side, price, mark.price)?,
                    EntryKind::Stop => validate_stop_side(order.side, price, mark.price)?,
                    // Market orders never rest, so they cannot be here.
                    EntryKind::Market => return Err(RejectReason::UnknownOrder(id)),
                }
                validate_bracket(order.side, price, order.bracket)?;
                order.price = Some(price);
                Ok(vec![VenueEvent::Updated(order.clone())])
            }
            Command::SetOrderBracket { id, bracket } => {
                let Some(order) = self.resting.iter_mut().find(|order| order.id == id) else {
                    return Err(RejectReason::UnknownOrder(id));
                };
                // A resting order always carries a price — only a market
                // order is priceless, and a market order never rests. The
                // `else` is the unreachable arm written out rather than
                // unwrapped, so an impossible state refuses instead of
                // panicking a live session.
                let Some(reference) = order.price else {
                    return Err(RejectReason::UnknownOrder(id));
                };
                validate_bracket(order.side, reference, bracket)?;
                order.bracket = bracket;
                Ok(vec![VenueEvent::Updated(order.clone())])
            }
            Command::CancelOrder { id } => {
                if let Some(index) = self.resting.iter().position(|order| order.id == id) {
                    let order = self.resting.remove(index);
                    return Ok(vec![VenueEvent::Cancelled {
                        order,
                        reason: CancelReason::User,
                    }]);
                }
                let queued = self.queue.iter().position(
                    |action| matches!(action, QueuedAction::Entry(order) if order.id == id),
                );
                if let Some(index) = queued
                    && let QueuedAction::Entry(order) = self.queue.remove(index)
                {
                    return Ok(vec![VenueEvent::Cancelled {
                        order: *order,
                        reason: CancelReason::User,
                    }]);
                }
                Err(RejectReason::UnknownOrder(id))
            }
            Command::SetBracket {
                stop_loss,
                take_profit,
            } => {
                let mark = self.mark.ok_or(RejectReason::NoMarketPrice)?;
                let Some(position) = self.book.position_mut() else {
                    return Err(RejectReason::NoPosition);
                };
                validate_bracket(
                    position.side,
                    mark.price,
                    Bracket::whole(stop_loss, take_profit),
                )?;
                position.stop_loss = stop_loss;
                position.take_profit = take_profit;
                // Replacing the protection replaces all of it. A ladder left
                // armed beside a new whole-position pair would protect the
                // same quantity twice, and whichever fired first would
                // surprise a trader who believed they had just said what
                // protects this position.
                let mut events = Vec::new();
                self.sweep_protective(CancelReason::BracketReplaced, &mut events);
                events.push(VenueEvent::BracketSet {
                    stop_loss,
                    take_profit,
                });
                Ok(events)
            }
            Command::ClosePosition => {
                if self.book.position().is_none() {
                    return Err(RejectReason::NoPosition);
                }
                self.queue.push(QueuedAction::Close);
                Ok(Vec::new())
            }
            Command::ClosePartial { quantity } => {
                require_positive_quantity(quantity)?;
                if self.book.position().is_none() {
                    return Err(RejectReason::NoPosition);
                }
                self.queue.push(QueuedAction::ClosePartial { quantity });
                Ok(Vec::new())
            }
            Command::Flatten => {
                let mut events = Vec::new();
                for action in std::mem::take(&mut self.queue) {
                    if let QueuedAction::Entry(order) = action {
                        events.push(VenueEvent::Cancelled {
                            order: *order,
                            reason: CancelReason::Flatten,
                        });
                    }
                }
                for order in std::mem::take(&mut self.resting) {
                    events.push(VenueEvent::Cancelled {
                        order,
                        reason: CancelReason::Flatten,
                    });
                }
                if self.book.position().is_some() {
                    self.queue.push(QueuedAction::Close);
                }
                Ok(events)
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one order has one natural field list; bundling it into a struct would name nothing"
    )]
    fn make_order(
        &mut self,
        side: Side,
        kind: EntryKind,
        price: Option<Decimal>,
        quantity: Decimal,
        bracket: Bracket,
        cancel_at: Option<Decimal>,
        flat_only: bool,
        placed_ms: i64,
    ) -> Order {
        self.next_id += 1;
        Order {
            id: OrderId(self.next_id),
            side,
            kind,
            price,
            quantity,
            bracket,
            cancel_at,
            flat_only,
            placed_ms,
            role: OrderRole::Entry,
            oco: None,
            reduce_only: false,
            origin: self.origin.clone(),
        }
    }

    /// One protective leg of a ladder part, resting on the reducing side.
    #[expect(
        clippy::too_many_arguments,
        reason = "one leg has one natural field list; bundling it into a struct would name nothing"
    )]
    fn make_leg(
        &mut self,
        side: Side,
        kind: EntryKind,
        price: Decimal,
        quantity: Decimal,
        role: OrderRole,
        oco: OcoId,
        placed_ms: i64,
    ) -> Order {
        self.next_id += 1;
        Order {
            id: OrderId(self.next_id),
            side,
            kind,
            price: Some(price),
            quantity,
            bracket: Bracket::none(),
            cancel_at: None,
            flat_only: false,
            placed_ms,
            role,
            oco: Some(oco),
            reduce_only: true,
            // A leg protects the position, so it is the position's.
            origin: self
                .book
                .position()
                .and_then(|position| position.origin.clone()),
        }
    }

    /// Turn a filled entry's ladder into working protective legs.
    ///
    /// Only a ladder gets legs. A plain whole-fill bracket arms the
    /// position's own pair, which is what the port reports and what every
    /// venue already models - splitting it into orders would change an
    /// answer nothing asked to change.
    ///
    /// Each part becomes an OCO pair on the reducing side: a take profit
    /// resting at its level and a stop armed at its own, sharing one
    /// [`OcoId`] so whichever fills first removes the other.
    fn install_protection(
        &mut self,
        side: Side,
        filled_quantity: Decimal,
        placed_ms: i64,
        bracket: Bracket,
        events: &mut Vec<VenueEvent>,
    ) {
        if !bracket.is_laddered() {
            return;
        }
        let reducing = side.opposite();
        for part in bracket.fitted_parts(filled_quantity) {
            let Some(quantity) = part.quantity else {
                continue;
            };
            self.next_oco += 1;
            let oco = OcoId(self.next_oco);
            if let Some(level) = part.take_profit {
                let leg = self.make_leg(
                    reducing,
                    EntryKind::Limit,
                    level,
                    quantity,
                    OrderRole::TakeProfit,
                    oco,
                    placed_ms,
                );
                events.push(VenueEvent::Placed(leg.clone()));
                self.resting.push(leg);
            }
            if let Some(level) = part.stop_loss {
                let leg = self.make_leg(
                    reducing,
                    EntryKind::Stop,
                    level,
                    quantity,
                    OrderRole::StopLoss,
                    oco,
                    placed_ms,
                );
                events.push(VenueEvent::Placed(leg.clone()));
                self.resting.push(leg);
            }
        }
    }

    /// Fire every protective leg this print reaches, in placement order.
    ///
    /// A leg reduces the position by its own quantity - clamped to what is
    /// actually still open, because a hand close may have got there first -
    /// and cancels the sibling it shares an OCO group with. Parts the print
    /// did not reach carry on untouched: that is the whole point of a
    /// ladder.
    ///
    /// The scan restarts after each fill. An OCO cancellation removes a
    /// sibling from anywhere in the list, and a cursor walking past that is
    /// how a leg gets silently skipped; a ladder is at most four pairs long,
    /// so the rescan costs nothing a per-trade path would notice.
    fn fire_protective_legs(
        &mut self,
        price: Decimal,
        print: &Trade,
        events: &mut Vec<VenueEvent>,
    ) {
        while self.book.position().is_some() {
            let Some(index) = self.resting.iter().position(|order| {
                order.is_protective()
                    && order.price.is_some_and(|level| {
                        leg_reached(self.book.costs(), order.role, order.side, level, price)
                    })
            }) else {
                return;
            };
            let leg = self.resting.remove(index);
            // A stop is a market order once touched and fills at the print,
            // so a gap fills honestly worse than the trigger; a take profit
            // is a resting limit and fills at its own level.
            let level = leg.price.unwrap_or(price);
            let (at, reason, role) = match leg.role {
                OrderRole::StopLoss => (
                    self.book.costs().slipped(leg.side, price),
                    ExitReason::StopLoss,
                    FillRole::StopLoss,
                ),
                _ => (level, ExitReason::TakeProfit, FillRole::TakeProfit),
            };
            self.close_quantity_at(leg.quantity, at, print, reason, role, events);
            if let Some(oco) = leg.oco {
                self.cancel_oco_sibling(oco, events);
            }
        }
    }

    /// Remove the other leg of `oco`: its part is closed, and a lone
    /// survivor would exit a quantity that is no longer open.
    fn cancel_oco_sibling(&mut self, oco: OcoId, events: &mut Vec<VenueEvent>) {
        if let Some(index) = self
            .resting
            .iter()
            .position(|order| order.is_protective() && order.oco == Some(oco))
        {
            let order = self.resting.remove(index);
            events.push(VenueEvent::Cancelled {
                order,
                reason: CancelReason::OcoFilled,
            });
        }
    }

    /// Cancel every protective leg, saying why. User entries are untouched:
    /// an order waiting for its own moment is not protection.
    fn sweep_protective(&mut self, reason: CancelReason, events: &mut Vec<VenueEvent>) {
        let mut index = 0;
        while index < self.resting.len() {
            if self.resting[index].is_protective() {
                let order = self.resting.remove(index);
                events.push(VenueEvent::Cancelled { order, reason });
            } else {
                index += 1;
            }
        }
    }

    /// Keep only the attached protective prices the fill has not strictly
    /// outrun. A market (or stop) order validates its bracket against the
    /// mark it was placed at, but fills at a later print — a level the
    /// tape ran *past* in between would exit on the very next print with a
    /// lying label (`take_profit` on a loss, `stop_loss` on a profit), so
    /// it is dropped and reported; the user re-places it from the fill
    /// they actually got. A level exactly at the fill is kept: it exits at
    /// zero points, an honest break-even, not a lie.
    fn admissible_bracket(
        side: Side,
        at: Decimal,
        bracket: Bracket,
        events: &mut Vec<VenueEvent>,
    ) -> Bracket {
        let parts: Vec<ExitPart> = bracket
            .parts()
            .map(|part| Self::admissible_part(side, at, *part, events))
            .filter(|part| !part.is_empty())
            .collect();
        Bracket::ladder(&parts).unwrap_or_else(|_| Bracket::none())
    }

    /// One part of a ladder, with the levels the fill has already outrun
    /// dropped and reported. See [`Self::admissible_bracket`].
    fn admissible_part(
        side: Side,
        at: Decimal,
        part: ExitPart,
        events: &mut Vec<VenueEvent>,
    ) -> ExitPart {
        let mut kept = part;
        if let Some(level) = kept.stop_loss {
            let lying = match side {
                Side::Buy => level > at,
                Side::Sell => level < at,
            };
            if lying {
                events.push(VenueEvent::BracketDropped {
                    reason: RejectReason::StopLossOnWrongSide(side),
                });
                kept.stop_loss = None;
            }
        }
        if let Some(level) = kept.take_profit {
            let lying = match side {
                Side::Buy => level < at,
                Side::Sell => level > at,
            };
            if lying {
                events.push(VenueEvent::BracketDropped {
                    reason: RejectReason::TakeProfitOnWrongSide(side),
                });
                kept.take_profit = None;
            }
        }
        kept
    }

    /// Execute an entry order at `at` against the print that caused it,
    /// netting against any opposite position.
    fn fill_entry_at(
        &mut self,
        order: &Order,
        at: Decimal,
        print: &Trade,
        events: &mut Vec<VenueEvent>,
    ) {
        let fill = Fill {
            timestamp_ms: print.timestamp_ms,
            agg_id: print.agg_id,
            side: order.side,
            price: at,
            quantity: order.quantity,
            role: FillRole::Entry(order.id),
        };
        events.push(VenueEvent::Filled(fill));
        // Re-check the attached levels against the real fill: a limit's
        // reference *is* its fill price so nothing changes for it, but a
        // market/stop order may have been outrun by the tape.
        let bracket = Self::admissible_bracket(order.side, at, order.bracket, events);
        let held = self.book.position().map(|open| open.side);
        let closed = self
            .book
            .fill(&fill, ExitReason::Reversal, order.origin.as_ref());
        // No exit fill of its own for a netting entry: the entry execution
        // covers both legs.
        events.extend(closed.map(closed_event));
        // A part of the old position that survives a netting entry has been
        // exposed to the fill price too.
        self.book.observe(at);
        let Some(position) = self.book.position_mut() else {
            // Closed flat: the protection goes with the position.
            self.sweep_protective(CancelReason::PositionClosed, events);
            return;
        };
        if position.side != order.side {
            // Part of the old position survives, and so does its
            // protection: the legs still reduce the right side, and each
            // clamps to what is open when it fires.
            return;
        }
        // A new position takes the entry's bracket; an add keeps the level
        // of any side the newest bracket leaves unset.
        if bracket.stop_loss().is_some() {
            position.stop_loss = bracket.stop_loss();
        }
        if bracket.take_profit().is_some() {
            position.take_profit = bracket.take_profit();
        }
        let open = position.quantity;
        match held {
            Some(side) if side == order.side => {
                // A bracketed add re-protects the whole position: a ladder's
                // parts are slices of one entry, and old legs left beside
                // new ones would protect some quantity twice and some not at
                // all. An add carrying no ladder leaves the legs alone.
                if bracket.is_laddered() {
                    self.sweep_protective(CancelReason::BracketReplaced, events);
                    self.install_protection(order.side, open, print.timestamp_ms, bracket, events);
                }
            }
            None => {
                self.install_protection(order.side, open, print.timestamp_ms, bracket, events);
            }
            Some(_) => {
                // Reversed through zero: legs that reduced a long are the
                // wrong side of the short now opening, and left working they
                // would exit it at a price nothing armed for.
                self.sweep_protective(CancelReason::PositionClosed, events);
                self.install_protection(order.side, open, print.timestamp_ms, bracket, events);
            }
        }
    }

    /// Exit the whole position at `at` against the print that caused it.
    fn exit_position(
        &mut self,
        at: Decimal,
        print: &Trade,
        reason: ExitReason,
        role: FillRole,
        events: &mut Vec<VenueEvent>,
    ) {
        let Some(quantity) = self.book.position().map(|open| open.quantity) else {
            return;
        };
        self.close_quantity_at(quantity, at, print, reason, role, events);
    }

    /// Close up to `quantity` of the position at `at` against the print that
    /// caused it, keeping the remainder (average entry, protective prices
    /// and opening time untouched). Dissolves when there is no position.
    fn close_partial_at(
        &mut self,
        quantity: Decimal,
        at: Decimal,
        print: &Trade,
        events: &mut Vec<VenueEvent>,
    ) {
        self.close_quantity_at(
            quantity,
            at,
            print,
            ExitReason::Manual,
            FillRole::Close,
            events,
        );
    }

    /// The one path out of a position: reduce it by up to `quantity` at
    /// `at`, book the closed trade, and keep whatever remains with its
    /// average entry and opening time untouched.
    ///
    /// A ladder's leg, a hand close and a flatten all run through here, so a
    /// rung and a button can never disagree about what closing means.
    /// Dissolves quietly when there is no position: a queued close whose
    /// position a stop already took has nothing left to do.
    fn close_quantity_at(
        &mut self,
        quantity: Decimal,
        at: Decimal,
        print: &Trade,
        reason: ExitReason,
        role: FillRole,
        events: &mut Vec<VenueEvent>,
    ) {
        let Some(position) = self.book.position() else {
            return;
        };
        let fill = Fill {
            timestamp_ms: print.timestamp_ms,
            agg_id: print.agg_id,
            side: position.side.opposite(),
            price: at,
            quantity: position.quantity.min(quantity),
            role,
        };
        self.book_exit(fill, reason, events);
        self.book.observe(at);
    }

    /// Report an exit `fill` and book the round trip it closes.
    fn book_exit(&mut self, fill: Fill, reason: ExitReason, events: &mut Vec<VenueEvent>) {
        events.push(VenueEvent::Filled(fill));
        events.extend(self.book.fill(&fill, reason, None).map(closed_event));
    }
}

fn closed_event(trade: ClosedTrade) -> VenueEvent {
    VenueEvent::Closed {
        trade,
        broker_account: None,
    }
}

/// True when `price` reaches a protective leg resting at `level`.
///
/// The leg's own side is the reducing one - a sell protects a long - so the
/// direction a stop is reached from is the opposite of the direction a take
/// profit is reached from. A take profit is a resting limit, so the limit
/// rule in `costs` decides it.
fn leg_reached(
    costs: &FillCosts,
    role: OrderRole,
    side: Side,
    level: Decimal,
    price: Decimal,
) -> bool {
    match (role, side) {
        (OrderRole::StopLoss, Side::Sell) => price <= level,
        (OrderRole::StopLoss, Side::Buy) => price >= level,
        (OrderRole::TakeProfit, side) => costs.limit_reached(side, level, price),
        (OrderRole::Entry, _) => false,
    }
}

fn require_positive_quantity(quantity: Decimal) -> Result<(), RejectReason> {
    if quantity > Decimal::ZERO {
        Ok(())
    } else {
        Err(RejectReason::QuantityNotPositive)
    }
}

fn require_positive_price(price: Decimal) -> Result<(), RejectReason> {
    if price > Decimal::ZERO {
        Ok(())
    } else {
        Err(RejectReason::PriceNotPositive)
    }
}

/// A limit must rest away from the market: a buy below it, a sell above it.
fn validate_limit_side(side: Side, price: Decimal, mark: Decimal) -> Result<(), RejectReason> {
    let rests = match side {
        Side::Buy => price < mark,
        Side::Sell => price > mark,
    };
    if rests {
        Ok(())
    } else {
        Err(RejectReason::LimitOnWrongSide(side))
    }
}

/// A limit's cancel-at level must sit on the far side of the market from
/// the limit price — above it for a buy (which rests below), below it for a
/// sell. That keeps the two levels on opposite sides of every future print,
/// so no single print can both fill and cancel the order.
fn validate_cancel_at_side(side: Side, cancel: Decimal, mark: Decimal) -> Result<(), RejectReason> {
    let far_side = match side {
        Side::Buy => cancel > mark,
        Side::Sell => cancel < mark,
    };
    if far_side {
        Ok(())
    } else {
        Err(RejectReason::CancelAtOnWrongSide(side))
    }
}

/// A stop must arm beyond the market: a buy above it, a sell below it.
fn validate_stop_side(side: Side, trigger: Decimal, mark: Decimal) -> Result<(), RejectReason> {
    let arms = match side {
        Side::Buy => trigger > mark,
        Side::Sell => trigger < mark,
    };
    if arms {
        Ok(())
    } else {
        Err(RejectReason::StopOnWrongSide(side))
    }
}

/// Protective prices must sit on the correct side of the reference (the
/// entry's own price, or the mark for market orders and open positions):
/// the stop on the losing side, the take profit on the winning side.
fn validate_bracket(side: Side, reference: Decimal, bracket: Bracket) -> Result<(), RejectReason> {
    for part in bracket.parts() {
        if let Some(level) = part.stop_loss {
            require_positive_price(level)?;
            let protective = match side {
                Side::Buy => level < reference,
                Side::Sell => level > reference,
            };
            if !protective {
                return Err(RejectReason::StopLossOnWrongSide(side));
            }
        }
        if let Some(level) = part.take_profit {
            require_positive_price(level)?;
            let winning = match side {
                Side::Buy => level > reference,
                Side::Sell => level < reference,
            };
            if !winning {
                return Err(RejectReason::TakeProfitOnWrongSide(side));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "simulator_tests.rs"]
mod simulator_tests;
