//! Command dispatch: validating a command and turning it into orders, legs or queued actions.

use quantick_engine::Side;
use rust_decimal::Decimal;

use quantick_trading::{
    Bracket, CancelReason, Command, EntryKind, ExitReason, OcoId, Order, OrderId, OrderRole,
    RejectReason, VenueEvent,
};

use super::{QueuedAction, Simulator};

impl Simulator {
    /// Latch the kill switch: cancel what works and close the position on
    /// the next print, booked as the kill switch's unless a close was
    /// already queued by hand.
    pub(crate) fn latch_kill(&mut self) -> Vec<VenueEvent> {
        self.halted = true;
        let by_hand = (self.queue.iter())
            .any(|action| matches!(action, QueuedAction::Close(ExitReason::Manual)));
        let events = self.apply(Command::Flatten);
        if let (false, Some(QueuedAction::Close(reason))) = (by_hand, self.queue.last_mut()) {
            *reason = ExitReason::KillSwitch;
        }
        events
    }

    pub(super) fn dispatch(&mut self, command: Command) -> Result<Vec<VenueEvent>, RejectReason> {
        let entry = matches!(
            command,
            Command::PlaceMarket { .. } | Command::PlaceLimit { .. } | Command::PlaceStop { .. }
        );
        if entry && self.halted {
            return Err(RejectReason::KillHalted);
        }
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
                let bracket = Bracket::whole(stop_loss, take_profit);
                if self.halted && bracket.loosens_stop(position.side, position.stop_loss) {
                    return Err(RejectReason::KillHalted);
                }
                validate_bracket(position.side, mark.price, bracket)?;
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
                self.queue.push(QueuedAction::Close(ExitReason::Manual));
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
                    self.queue.push(QueuedAction::Close(ExitReason::Manual));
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
    pub(super) fn make_leg(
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
