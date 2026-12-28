//! Fills and exits: entry fills, protective legs and OCO pairs, closes and booked round trips.

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

use quantick_trading::{
    Bracket, CancelReason, ClosedTrade, EntryKind, ExitPart, ExitReason, Fill, FillCosts, FillRole,
    OcoId, Order, OrderRole, RejectReason, VenueEvent,
};

use super::Simulator;

impl Simulator {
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
    pub(super) fn fire_protective_legs(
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
    pub(super) fn sweep_protective(&mut self, reason: CancelReason, events: &mut Vec<VenueEvent>) {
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

    /// Execute a placed order: whole, or for what is open on the other side
    /// when it may only reduce ([`Simulator::only_reduce`]). Answers what of it
    /// goes on working.
    pub(super) fn fill_order_at(
        &mut self,
        order: Order,
        at: Decimal,
        print: &Trade,
        events: &mut Vec<VenueEvent>,
    ) -> Option<Order> {
        if !self.only_reduce.contains(&order.id) {
            self.fill_entry_at(&order, at, print, events);
            return None;
        }
        let against = (self.book.position()).filter(|open| open.side != order.side);
        let Some(quantity) = against.map(|open| open.quantity.min(order.quantity)) else {
            return Some(order);
        };
        let part = Order {
            quantity,
            ..order.clone()
        };
        self.fill_entry_at(&part, at, print, events);
        let rest = Order {
            quantity: order.quantity - quantity,
            bracket: order.bracket.cut(order.side, order.quantity, quantity),
            ..order
        };
        if rest.quantity.is_zero() {
            return None;
        }
        events.push(VenueEvent::Updated(rest.clone()));
        Some(rest)
    }

    /// Execute an entry order at `at` against the print that caused it,
    /// netting against any opposite position.
    pub(super) fn fill_entry_at(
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
                // all. An add carrying no ladder leaves the legs alone, and so
                // does one whose ladder would take working stops away.
                // A part too many for the position covers nothing.
                let stopless = (bracket.fitted_parts(open).into_iter())
                    .all(|part| part.stop_loss.is_none() || part.quantity.is_none());
                let guarded = (self.resting.iter()).any(|leg| leg.role == OrderRole::StopLoss);
                if bracket.is_laddered() && stopless && guarded {
                    events.push(VenueEvent::BracketDropped {
                        reason: RejectReason::LadderWithoutStop,
                    });
                } else if bracket.is_laddered() {
                    self.sweep_protective(CancelReason::BracketReplaced, events);
                    self.install_protection(order.side, open, print.timestamp_ms, bracket, events);
                }
            }
            _ => {
                // Reversed through zero, or opened on the print that closed
                // the position before it: legs that reduced a long are the
                // wrong side of the short now opening, and left working they
                // would exit it at a price nothing armed for.
                self.sweep_protective(CancelReason::PositionClosed, events);
                self.install_protection(order.side, open, print.timestamp_ms, bracket, events);
            }
        }
    }

    /// Exit the whole position at `at` against the print that caused it.
    pub(super) fn exit_position(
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
    pub(super) fn close_partial_at(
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
    pub(super) fn book_exit(
        &mut self,
        fill: Fill,
        reason: ExitReason,
        events: &mut Vec<VenueEvent>,
    ) {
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
