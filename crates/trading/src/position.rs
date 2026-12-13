//! The open net position, the completed round trip it becomes, and the
//! [`Book`] every venue keeps them in.

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::TradeOrigin;
use crate::costs::FillCosts;
use crate::events::{ExitReason, Fill};

/// The open net position (netting model, like a futures account): entries on
/// the same side average the price up or down, entries on the opposite side
/// close quantity first and open the remainder. There is never more than one
/// position per simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    /// `Buy` is a long position, `Sell` a short.
    pub side: Side,
    pub quantity: Decimal,
    /// Volume-weighted average entry price across the fills that built the
    /// position.
    pub avg_price: Decimal,
    /// Venue time of the print that opened the position.
    pub opened_ms: i64,
    /// Aggregate id of the print that opened the position — the audit trail
    /// back to the tape, carried into every [`ClosedTrade`] it produces.
    ///
    pub opened_agg_id: u64,
    /// Lowest price the position has been exposed to: its entry fills, every
    /// mark while it was open, and its exit fills. Together with
    /// `high_price` this yields the MAE/MFE recorded on close.
    pub low_price: Decimal,
    /// Highest price the position has been exposed to (see `low_price`).
    pub high_price: Decimal,
    /// Protective stop price; exits the whole position at the print that
    /// trades at or through it.
    pub stop_loss: Option<Decimal>,
    /// Protective limit price; exits the whole position at this price when a
    /// print trades at or through it.
    pub take_profit: Option<Decimal>,
    /// Who placed the order that opened it; an add by someone else does not
    /// change it. `None` where the venue cannot say (see [`Order::origin`]).
    ///
    /// [`Order::origin`]: crate::Order::origin
    pub origin: Option<TradeOrigin>,
}

impl Position {
    /// Signed open profit at `mark`, in points (price units × quantity).
    /// Saturates instead of panicking — prices come from an untrusted feed.
    #[must_use]
    pub fn open_points(&self, mark: Decimal) -> Decimal {
        signed_points(self.side, self.avg_price, mark, self.quantity)
    }

    /// Fold `price` into the exposure range the excursions are measured on.
    pub fn observe(&mut self, price: Decimal) {
        self.low_price = self.low_price.min(price);
        self.high_price = self.high_price.max(price);
    }

    /// Per-unit excursions against the average entry once `exit` joins the
    /// exposure range: `(adverse, favorable)`, both clamped at zero. The
    /// adverse side is where the position loses (below entry for a long,
    /// above it for a short); the favorable side is where it wins.
    #[must_use]
    pub fn excursions(&self, exit: Decimal) -> (Decimal, Decimal) {
        let low = self.low_price.min(exit);
        let high = self.high_price.max(exit);
        let (adverse, favorable) = match self.side {
            Side::Buy => (
                self.avg_price.saturating_sub(low),
                high.saturating_sub(self.avg_price),
            ),
            Side::Sell => (
                high.saturating_sub(self.avg_price),
                self.avg_price.saturating_sub(low),
            ),
        };
        (adverse.max(Decimal::ZERO), favorable.max(Decimal::ZERO))
    }
}

/// Profit in points for closing `quantity` opened at `entry` and exited at
/// `exit`, signed by position side. Saturating, never panicking.
#[must_use]
pub fn signed_points(side: Side, entry: Decimal, exit: Decimal, quantity: Decimal) -> Decimal {
    let per_unit = match side {
        Side::Buy => exit.saturating_sub(entry),
        Side::Sell => entry.saturating_sub(exit),
    };
    per_unit.saturating_mul(quantity)
}

/// One completed round trip: an exit fill closing quantity against the
/// position's average entry at that moment. The unit persisted as history
/// and consumed by the performance report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedTrade {
    /// Side of the position that closed: `Buy` was a long, `Sell` a short.
    pub side: Side,
    pub quantity: Decimal,
    /// Average entry price at the moment of the exit.
    pub entry_price: Decimal,
    pub exit_price: Decimal,
    /// Venue time of the print that opened the position.
    pub opened_ms: i64,
    /// Venue time of the print that closed it.
    pub closed_ms: i64,
    /// Profit in points (price units × quantity), signed. Points, not
    /// currency: the workspace knows no per-instrument tick value, and a
    /// number the simulator cannot compute honestly is not shown.
    pub pnl_points: Decimal,
    pub exit_reason: ExitReason,
    /// Aggregate id of the print that opened the position — the audit trail
    /// back to the tape. `None` only on rows loaded from a version-1 history
    /// file, which did not record it; the simulator always fills it.
    pub entry_agg_id: Option<u64>,
    /// Aggregate id of the print that closed this quantity (see
    /// `entry_agg_id` for why it is optional).
    pub exit_agg_id: Option<u64>,
    /// Maximum adverse excursion in points (≥ 0): the worst the position ran
    /// against its average entry over every price it was exposed to — entry
    /// fills, marks while open, the exit fill — scaled by this trade's
    /// closed quantity. Measured against the average entry at close time,
    /// so a position that averaged in reports its excursion against the
    /// final average. `None` only for version-1 history rows: unknown is
    /// not zero.
    pub mae_points: Option<Decimal>,
    /// Maximum favorable excursion in points (≥ 0); see `mae_points`.
    pub mfe_points: Option<Decimal>,
    /// Commission both sides of this round trip paid, in points (≥ 0).
    /// `pnl_points` is gross of it; see [`ClosedTrade::net_points`]. Zero
    /// for a free fill model and for rows journaled before fees existed.
    pub fees_points: Decimal,
    /// Who opened the position this trade closed. `None` on rows journaled
    /// before the origin was recorded and on a broker's trades: an agent
    /// could already trade then, so unrecorded is unknown, never the trader.
    pub origin: Option<TradeOrigin>,
}

impl ClosedTrade {
    /// A free manual round trip of `quantity` from `entry_price` to
    /// `exit_price`: `pnl_points` is [`signed_points`] of those, no tape ids,
    /// no excursions, no fees, no recorded origin. Every later field defaults here, so a builder
    /// that varies a few fields writes `ClosedTrade { .., ..ClosedTrade::new(..) }`.
    /// [`Book`] and the history parser still spell every field: a new one is
    /// a decision each real producer must make.
    #[must_use]
    pub fn new(
        side: Side,
        quantity: Decimal,
        entry_price: Decimal,
        exit_price: Decimal,
        opened_ms: i64,
        closed_ms: i64,
    ) -> Self {
        Self {
            side,
            quantity,
            entry_price,
            exit_price,
            opened_ms,
            closed_ms,
            pnl_points: signed_points(side, entry_price, exit_price, quantity),
            exit_reason: ExitReason::Manual,
            entry_agg_id: None,
            exit_agg_id: None,
            mae_points: None,
            mfe_points: None,
            fees_points: Decimal::ZERO,
            origin: None,
        }
    }

    /// The trade's points after its fees: what the account kept.
    #[must_use]
    pub fn net_points(&self) -> Decimal {
        self.pnl_points.saturating_sub(self.fees_points)
    }
}

/// A venue's net position and the round trips it closed into.
///
/// The one owner of position bookkeeping: a venue decides when and at what
/// price something fills, and hands the fill to [`Book::fill`], which opens,
/// averages, reduces or reverses the position and books the round trip.
/// Every venue embeds one, so a round trip means the same whichever venue
/// booked it, and a new per-trade field is decided here once.
#[derive(Debug, Clone, Default)]
pub struct Book {
    position: Option<Position>,
    closed: Vec<ClosedTrade>,
    /// Sum of the round trips' points after fees.
    realized: Decimal,
    /// What a round trip pays in fees; free by default.
    costs: FillCosts,
    /// The fills are not prints on the tape the venue is shown (a broker's
    /// deals), so the round trips carry no print ids.
    off_tape: bool,
}

impl Book {
    /// A book whose fills are prints on the tape its venue is shown.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A book whose fills happen elsewhere (a broker's deals): no print on
    /// this tape proves them, so its round trips record no print ids.
    #[must_use]
    pub fn off_tape() -> Self {
        Self {
            off_tape: true,
            ..Self::default()
        }
    }

    /// What a fill costs beyond its print.
    #[must_use]
    pub fn costs(&self) -> &FillCosts {
        &self.costs
    }

    /// Charge `costs` on the round trips booked from now on, a position
    /// already open included.
    pub fn set_costs(&mut self, costs: FillCosts) {
        self.costs = costs;
    }

    /// The open net position, if there is one.
    #[must_use]
    pub fn position(&self) -> Option<&Position> {
        self.position.as_ref()
    }

    /// The open position, to change what is not bookkeeping: its protective
    /// prices.
    pub fn position_mut(&mut self) -> Option<&mut Position> {
        self.position.as_mut()
    }

    /// Take the position out without booking anything, for a venue whose
    /// broker reports the position wholesale.
    pub fn take_position(&mut self) -> Option<Position> {
        self.position.take()
    }

    /// Replace the position without booking anything (see
    /// [`Book::take_position`]).
    pub fn set_position(&mut self, position: Option<Position>) {
        self.position = position;
    }

    /// Round trips booked, oldest first.
    #[must_use]
    pub fn closed_trades(&self) -> &[ClosedTrade] {
        &self.closed
    }

    /// Realized points after fees.
    #[must_use]
    pub fn realized_points(&self) -> Decimal {
        self.realized
    }

    /// Fold `price` into the open position's exposure range.
    pub fn observe(&mut self, price: Decimal) {
        if let Some(position) = self.position.as_mut() {
            position.observe(price);
        }
    }

    /// Fold one execution into the net position, closing before opening.
    ///
    /// Same side (or flat) opens or averages in; the opposite side closes up
    /// to the open quantity at `fill.price` as a round trip exiting for
    /// `reason`, then opens what is left of the fill as a new position. A
    /// new position is stamped with the fill's time and print, `origin`, and
    /// no protective prices: those are the venue's. The round trip is
    /// returned so the venue can report it; it is already booked.
    pub fn fill(
        &mut self,
        fill: &Fill,
        reason: ExitReason,
        origin: Option<&TradeOrigin>,
    ) -> Option<ClosedTrade> {
        match self.position.take() {
            None => {
                self.position = Some(opened(fill, fill.quantity, origin));
                None
            }
            Some(mut open) if open.side == fill.side => {
                let total = open.quantity.saturating_add(fill.quantity);
                if total > Decimal::ZERO {
                    open.avg_price = open
                        .avg_price
                        .saturating_mul(open.quantity)
                        .saturating_add(fill.price.saturating_mul(fill.quantity))
                        / total;
                }
                open.quantity = total;
                open.observe(fill.price);
                self.position = Some(open);
                None
            }
            Some(mut open) => {
                let quantity = open.quantity.min(fill.quantity);
                let trade = self.round_trip(&open, quantity, fill, reason);
                let kept = open.quantity.saturating_sub(quantity);
                let remainder = fill.quantity.saturating_sub(quantity);
                if kept > Decimal::ZERO {
                    open.quantity = kept;
                    self.position = Some(open);
                } else if remainder > Decimal::ZERO {
                    self.position = Some(opened(fill, remainder, origin));
                }
                Some(trade)
            }
        }
    }

    /// Book `quantity` of `open` exiting at the fill: excursions against the
    /// average entry, fees for both sides, the origin of who opened it.
    fn round_trip(
        &mut self,
        open: &Position,
        quantity: Decimal,
        fill: &Fill,
        reason: ExitReason,
    ) -> ClosedTrade {
        let (adverse, favorable) = open.excursions(fill.price);
        let (entry_agg_id, exit_agg_id) = if self.off_tape {
            (None, None)
        } else {
            (Some(open.opened_agg_id), Some(fill.agg_id))
        };
        let trade = ClosedTrade {
            side: open.side,
            quantity,
            entry_price: open.avg_price,
            exit_price: fill.price,
            opened_ms: open.opened_ms,
            closed_ms: fill.timestamp_ms,
            pnl_points: signed_points(open.side, open.avg_price, fill.price, quantity),
            exit_reason: reason,
            entry_agg_id,
            exit_agg_id,
            mae_points: Some(adverse.saturating_mul(quantity)),
            mfe_points: Some(favorable.saturating_mul(quantity)),
            fees_points: self
                .costs
                .round_trip_fees(open.avg_price, fill.price, quantity),
            origin: open.origin.clone(),
        };
        self.realized = self.realized.saturating_add(trade.net_points());
        self.closed.push(trade.clone());
        trade
    }
}

/// A position `fill` opens with `quantity`: its exposure range and audit
/// trail start at the fill.
fn opened(fill: &Fill, quantity: Decimal, origin: Option<&TradeOrigin>) -> Position {
    Position {
        side: fill.side,
        quantity,
        avg_price: fill.price,
        opened_ms: fill.timestamp_ms,
        opened_agg_id: fill.agg_id,
        low_price: fill.price,
        high_price: fill.price,
        stop_loss: None,
        take_profit: None,
        origin: origin.cloned(),
    }
}

#[cfg(test)]
#[path = "position_tests.rs"]
mod tests;
