//! The order command the strategy kernel, the backtest harness and the
//! paper ticket speak, and its one translation onto any [`TradingVenue`].

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::{Bracket, BracketTarget, CloseAmount, OrderId, OrderIntent, TradingVenue, VenueEvent};

/// A user command, applied between prints. Commands and prints interleave
/// deterministically: same tape + same commands at the same points → same
/// fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Buy or sell at the next print.
    PlaceMarket {
        side: Side,
        quantity: Decimal,
        bracket: Bracket,
    },
    /// Rest at `price` until the tape trades at or through it. A limit that
    /// would fill immediately is rejected with advice instead.
    PlaceLimit {
        side: Side,
        quantity: Decimal,
        price: Decimal,
        bracket: Bracket,
        /// Optional price-cancel level: a print trading at or through it
        /// before the fill removes the order
        /// ([`CancelReason::PriceTouched`](crate::CancelReason::PriceTouched)). Must sit on the far side of
        /// the market from `price` — above it for a buy, below it for a
        /// sell — so fill and cancel can never share a print.
        cancel_at: Option<Decimal>,
        /// Fill only into an account with no open position; if the fill
        /// print arrives while one is open, the order cancels instead
        /// ([`CancelReason::AccountOccupied`](crate::CancelReason::AccountOccupied)). For entries whose owner
        /// (the strategy kernel) promised never to trade against a
        /// position it did not open.
        flat_only: bool,
    },
    /// Arm at `trigger` until the tape trades at or through it, then fill
    /// at that print's price.
    PlaceStop {
        side: Side,
        quantity: Decimal,
        trigger: Decimal,
        bracket: Bracket,
    },
    /// Move a resting order to a new price (same validation as placing it).
    ModifyOrder { id: OrderId, price: Decimal },
    /// Replace a *working* order's protective prices wholesale — `None`
    /// clears that side.
    ///
    /// The levels are validated against the order's **own resting price**,
    /// not the mark: the bracket protects a fill that has not happened yet,
    /// and the price it will happen at is the order's. That is the same
    /// reference [`Command::PlaceLimit`] and [`Command::PlaceStop`] already
    /// validate their brackets against, so an order amended here obeys
    /// exactly the rules it was placed under.
    ///
    /// Unlike [`Command::SetBracket`] this touches no position. The legs
    /// ride the order and arm the moment it fills — and are re-checked
    /// against the *actual* fill price then, so a level the tape outran
    /// while the order rested is dropped and reported
    /// ([`VenueEvent::BracketDropped`]) rather than kept wearing a
    /// lying label.
    SetOrderBracket { id: OrderId, bracket: Bracket },
    /// Remove a pending order without filling it.
    CancelOrder { id: OrderId },
    /// Replace the open position's protective prices wholesale — `None`
    /// clears that side.
    SetBracket {
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
    },
    /// Close the open position at the next print. Emits no event of its
    /// own; the fill (or its quiet dissolution, if a bracket got there
    /// first) is the answer.
    ClosePosition,
    /// Close up to `quantity` of the open position at the next print. Closes
    /// at most what is open — a partial close never reverses — and the
    /// remainder keeps its average entry price, protective prices and
    /// opening time. Like [`Command::ClosePosition`] it emits no event of
    /// its own and dissolves quietly if the position is gone by the time
    /// the print arrives.
    ClosePartial { quantity: Decimal },
    /// Cancel every pending order and close the position at the next print.
    Flatten,
}

impl Command {
    /// Deliver this command to whatever venue is attached.
    ///
    /// The strategy kernel and the backtest harness emit [`Command`]s, and
    /// the chart hosts a [`TradingVenue`] it does not name. This is the one
    /// place the two meet, so a command reaching a broker one day travels
    /// the same road as one reaching the simulator — there is no second
    /// translation to keep in step with this one.
    #[must_use]
    pub fn dispatch(self, venue: &mut dyn TradingVenue) -> Vec<VenueEvent> {
        match self {
            Self::PlaceMarket {
                side,
                quantity,
                bracket,
            } => venue.submit(OrderIntent::market(side, quantity).with_bracket(bracket)),
            Self::PlaceLimit {
                side,
                quantity,
                price,
                bracket,
                cancel_at,
                flat_only,
            } => {
                let mut intent = OrderIntent::limit(side, quantity, price)
                    .with_bracket(bracket)
                    .with_cancel_at(cancel_at);
                if flat_only {
                    intent = intent.only_when_flat();
                }
                venue.submit(intent)
            }
            Self::PlaceStop {
                side,
                quantity,
                trigger,
                bracket,
            } => venue.submit(OrderIntent::stop(side, quantity, trigger).with_bracket(bracket)),
            Self::ModifyOrder { id, price } => venue.amend_price(id, price),
            Self::CancelOrder { id } => venue.cancel(id),
            Self::SetOrderBracket { id, bracket } => {
                venue.amend_bracket(BracketTarget::Order(id), bracket)
            }
            Self::SetBracket {
                stop_loss,
                take_profit,
            } => venue.amend_bracket(
                BracketTarget::Position,
                Bracket::whole(stop_loss, take_profit),
            ),
            Self::ClosePosition => venue.close(CloseAmount::All),
            Self::ClosePartial { quantity } => venue.close(CloseAmount::Partial(quantity)),
            Self::Flatten => venue.flatten(),
        }
    }
}
