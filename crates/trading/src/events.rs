//! Everything a venue reports back: fills, closures, refusals.

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::fill::Fill;
use crate::order::{EntryKind, Order, OrderId};
use crate::position::ClosedTrade;

/// How every sentence ends that lets the next flatten send another close.
pub const FLATTEN_AGAIN: &str = "flatten again to send another";

/// Why an order was removed without filling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelReason {
    /// The user cancelled it.
    User,
    /// A flatten command swept it.
    Flatten,
    /// A session reset discarded it.
    Reset,
    /// The tape traded at or through the order's cancel-at price before the
    /// order filled — the move the order was waiting to fade completed
    /// without it, so the order removed itself as instructed.
    PriceTouched,
    /// A flat-only order's price was reached while a position was open:
    /// filling would have traded against (or piled onto) a position the
    /// order's owner never accounted for, so it stood down instead.
    AccountOccupied,
    /// The other leg of this order's OCO pair filled. Its ladder part is
    /// closed, so this leg would have exited a quantity nobody holds.
    OcoFilled,
    /// The position this leg protected is gone - taken by another part, by
    /// a hand close, or reversed by an opposite entry. Protection never
    /// outlives what it protects.
    PositionClosed,
    /// The trader replaced the protection wholesale: a new bracket, or a
    /// bracketed entry averaging into the same position.
    BracketReplaced,
    /// The venue removed it on its own account: it expired, or it was
    /// cancelled at the venue's own terminal. Only a real venue reports
    /// this; a simulator removes nothing it was not told to.
    Venue,
}

/// The most bytes of a venue's own words a [`VenueText`] holds. Sized past
/// every return-code comment MetaTrader writes (the longest are under fifty)
/// and past the bridge's own refusals.
pub const VENUE_TEXT_BYTES: usize = 96;

/// A venue's own words, held inline so a refusal stays `Copy`: the strategy
/// kernel keeps the reason it was refused in plain-`Copy` state, and a heap
/// string here would ripple through every one of those types for one
/// adapter's sake. Longer text is cut at a character boundary and says so
/// ([`VenueText::is_truncated`], and a trailing `...` when displayed) rather
/// than ending silently mid-sentence.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VenueText {
    bytes: [u8; VENUE_TEXT_BYTES],
    len: u8,
    truncated: bool,
}

impl VenueText {
    /// Hold `text`, or as much of it as fits.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut end = text.len().min(VENUE_TEXT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0; VENUE_TEXT_BYTES];
        bytes[..end].copy_from_slice(&text.as_bytes()[..end]);
        Self {
            bytes,
            len: u8::try_from(end).unwrap_or(u8::MAX),
            truncated: end < text.len(),
        }
    }

    /// The words held, exactly as the venue wrote them up to the cut.
    #[must_use]
    pub fn as_str(&self) -> &str {
        let held = &self.bytes[..usize::from(self.len)];
        // `new` only ever cuts at a character boundary, so this never fails;
        // an empty answer is still better than a panic on a refusal path.
        std::str::from_utf8(held).unwrap_or_default()
    }

    /// Whether the venue said more than this holds.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }
}

impl std::fmt::Display for VenueText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())?;
        if self.truncated {
            f.write_str("...")?;
        }
        Ok(())
    }
}

impl std::fmt::Debug for VenueText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_string())
    }
}

/// Which kind of request a venue refused, when its refusal answers one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VenueRequest {
    /// A new order.
    Submit,
    /// A working order's removal.
    Cancel,
    /// A working order's new price or protections.
    Modify,
    /// The open position's stop and target.
    Stops,
    /// A deal taking the position off.
    Close,
}

impl VenueRequest {
    /// The kind in one word, for a log line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Submit => "submit",
            Self::Cancel => "cancel",
            Self::Modify => "modify",
            Self::Stops => "stops",
            Self::Close => "close",
        }
    }

    /// What is said when its answer does not say whether it was carried out.
    #[must_use]
    pub const fn unclear(self) -> &'static str {
        match self {
            Self::Submit => "no answer: the order may be live, check the terminal",
            Self::Cancel => "no answer: the cancel may have gone through, check the terminal",
            Self::Modify => {
                "no answer: the change may have gone through, check the terminal - the prices shown are not confirmed"
            }
            Self::Stops => {
                "no answer: the stop and target change may have gone through, check the terminal - the prices shown are not confirmed"
            }
            Self::Close => "no answer: the close may have gone through, check the terminal",
        }
    }

    /// What is said when the broker never got it.
    #[must_use]
    pub const fn not_sent(self) -> &'static str {
        match self {
            Self::Submit => "nothing was sent: the order never reached the broker",
            Self::Cancel => "nothing was sent: the cancel never reached the broker",
            Self::Modify => "nothing was sent: the change never reached the broker",
            Self::Stops => "nothing was sent: the stop and target change never reached the broker",
            Self::Close => "nothing was sent: the close never reached the broker",
        }
    }
}

/// Why a command was refused. Messages are written for a beginner: they say
/// what was wrong *and* what to do instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// No print has been seen yet — there is no market to trade against.
    NoMarketPrice,
    /// Quantity must be strictly positive.
    QuantityNotPositive,
    /// A price must be strictly positive.
    PriceNotPositive,
    /// A limit at or through the market would fill immediately.
    LimitOnWrongSide(Side),
    /// A stop at or through the market would trigger immediately.
    StopOnWrongSide(Side),
    /// A cancel-at price on the fill side of the market would cancel the
    /// order immediately (or race its own fill).
    CancelAtOnWrongSide(Side),
    /// A stop loss on the profit side of the reference price.
    StopLossOnWrongSide(Side),
    /// A take profit on the losing side of the reference price.
    TakeProfitOnWrongSide(Side),
    /// An add's ladder has targets alone, and would replace working stops.
    LadderWithoutStop,
    /// Close or bracket command with no open position.
    NoPosition,
    /// The order id does not name a pending order (it may have filled).
    UnknownOrder(OrderId),
    /// The venue itself refused: `code` is its numeric answer (a broker
    /// return code), `message` its own comment, reproduced verbatim. No
    /// code means the venue's own gateway refused before asking the venue,
    /// and the message is that gateway's. `request` names what was
    /// refused, when the venue knows.
    Venue {
        code: Option<i64>,
        message: VenueText,
        request: Option<VenueRequest>,
    },
    /// The venue's answer does not say whether it carried `request` out:
    /// neither done nor refused. `code` and `message` as in [`Self::Venue`].
    Unclear {
        code: Option<i64>,
        message: VenueText,
        request: VenueRequest,
    },
    /// The venue adapter will not carry the command to the venue at all:
    /// the link is down, the account cannot be traded here, or the command
    /// asks for something the venue has no native way to do. The sentence
    /// says which, and what to do instead.
    Blocked(&'static str),
    /// The kill switch is latched: no new entry, no price move and no stop
    /// moved away from the price until it is cleared.
    KillHalted,
    /// The kill switch's own close of this position is on its way: this one,
    /// which was not sent, would turn it.
    KillCloses,
}

impl RejectReason {
    /// Why a `kind` entry cannot rest at `price` with the market at `mark`, or
    /// `None` where it can. Asked before an order leaves for any venue: a broker
    /// may fill or turn an order that is already through the market.
    #[must_use]
    pub fn of_resting(
        side: Side,
        kind: EntryKind,
        price: Decimal,
        mark: Option<Decimal>,
    ) -> Option<Self> {
        let Some(mark) = mark else {
            return Some(Self::NoMarketPrice);
        };
        let (above, below) = (price > mark, price < mark);
        let rests = match (kind, side) {
            (EntryKind::Limit, Side::Buy) | (EntryKind::Stop, Side::Sell) => below,
            (EntryKind::Limit, Side::Sell) | (EntryKind::Stop, Side::Buy) => above,
            (EntryKind::Market, _) => true,
        };
        (!rests).then_some(match kind {
            EntryKind::Limit => Self::LimitOnWrongSide(side),
            _ => Self::StopOnWrongSide(side),
        })
    }
}

impl std::fmt::Display for RejectReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoMarketPrice => {
                write!(
                    f,
                    "no trade has printed yet - wait for the first print before placing orders"
                )
            }
            Self::QuantityNotPositive => write!(f, "quantity must be greater than zero"),
            Self::PriceNotPositive => write!(f, "price must be greater than zero"),
            Self::LimitOnWrongSide(Side::Buy) => {
                write!(
                    f,
                    "a buy limit at or above the market would fill immediately - use a market order, or a stop to buy a breakout"
                )
            }
            Self::LimitOnWrongSide(Side::Sell) => {
                write!(
                    f,
                    "a sell limit at or below the market would fill immediately - use a market order, or a stop to sell a breakdown"
                )
            }
            Self::StopOnWrongSide(Side::Buy) => {
                write!(
                    f,
                    "a buy stop must sit above the market (it chases strength) - to buy below the market use a limit"
                )
            }
            Self::StopOnWrongSide(Side::Sell) => {
                write!(
                    f,
                    "a sell stop must sit below the market (it chases weakness) - to sell above the market use a limit"
                )
            }
            Self::CancelAtOnWrongSide(Side::Buy) => {
                write!(
                    f,
                    "a buy limit's cancel-at price must sit above the market - it names the move that makes waiting pointless; below the market it would cancel the order instantly"
                )
            }
            Self::CancelAtOnWrongSide(Side::Sell) => {
                write!(
                    f,
                    "a sell limit's cancel-at price must sit below the market - it names the move that makes waiting pointless; above the market it would cancel the order instantly"
                )
            }
            Self::StopLossOnWrongSide(Side::Buy) => {
                write!(
                    f,
                    "a long's stop loss must sit below the price it protects - above it, it would exit instantly"
                )
            }
            Self::StopLossOnWrongSide(Side::Sell) => {
                write!(
                    f,
                    "a short's stop loss must sit above the price it protects - below it, it would exit instantly"
                )
            }
            Self::TakeProfitOnWrongSide(Side::Buy) => {
                write!(
                    f,
                    "a long's take profit must sit above the price it targets - below it, it would exit instantly"
                )
            }
            Self::TakeProfitOnWrongSide(Side::Sell) => {
                write!(
                    f,
                    "a short's take profit must sit below the price it targets - above it, it would exit instantly"
                )
            }
            Self::LadderWithoutStop => write!(
                f,
                "the added order's targets: they bring no stop of their own and would have removed the stops working now"
            ),
            Self::NoPosition => write!(f, "there is no open position"),
            Self::UnknownOrder(id) => {
                write!(
                    f,
                    "order {id} is not pending - it may have already filled or been cancelled"
                )
            }
            Self::Venue {
                code: Some(code),
                message,
                ..
            } => write!(f, "the broker refused: {message} (code {code})"),
            Self::Venue {
                code: None,
                message,
                ..
            } => write!(f, "the broker bridge refused: {message}"),
            Self::Unclear { request, .. } => f.write_str(request.unclear()),
            Self::Blocked(sentence) => f.write_str(sentence),
            Self::KillHalted => write!(
                f,
                "the kill switch is latched - no new entries, price moves or loosened stops until it is cleared; closes and cancels still go"
            ),
            Self::KillCloses => f.write_str(
                "the kill switch is already closing this position - wait for it, this close was not sent",
            ),
        }
    }
}

/// One thing the simulator did (or refused to do), in the order it happened.
/// The consumer journals fills and closures and surfaces rejections as
/// guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueEvent {
    /// An order was accepted and now rests (or awaits the next print).
    Placed(Order),
    /// A pending order's price was modified.
    Updated(Order),
    /// A pending order was removed without filling.
    Cancelled { order: Order, reason: CancelReason },
    /// A command was refused; the reason says why and what to do instead.
    Rejected(RejectReason),
    /// A simulated execution happened.
    Filled(Fill),
    /// An exit completed a round trip against the average entry.
    Closed {
        trade: ClosedTrade,
        /// The terminal mode at execution. A simulator close has no broker account.
        broker_account: Option<crate::TradeMode>,
    },
    /// The position's protective prices were replaced.
    BracketSet {
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
    },
    /// An attached protective price was dropped at fill time: the market
    /// moved past it between the command and the fill, and a level that
    /// would exit instantly with a lying label is dropped and reported —
    /// never silently kept. Also a ladder of targets that would have
    /// removed the stops of the position it adds to.
    BracketDropped { reason: RejectReason },
    /// Something the venue reports that is no order's fate: its link, its
    /// account, an acknowledgement, what a reset left alone.
    Notice(VenueNotice),
}

/// What a real venue says about itself rather than about one order's fate.
///
/// A simulator never emits these: it has no link to lose, no account to
/// change under it and no acknowledgement to wait for. They exist so a venue
/// that does can say so on the same event stream every surface already
/// reads, rather than through a side channel one of them forgets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VenueNotice {
    /// The venue confirmed an order (or a change to it) and holds it under
    /// its own reference, a broker ticket.
    Acknowledged { id: OrderId, venue_ref: u64 },
    /// A reset (a symbol switch, a replay seek) left the venue's orders and
    /// position exactly where they are: a real account does not rewind with
    /// the chart. Counts what stayed, so the sentence can say so.
    ResetLeftOpen { working: usize, position: bool },
    /// The link to the venue is down. Reads show the last known state,
    /// marked stale; protective prices already at the venue still rest
    /// there.
    LinkLost,
    /// The link is back and the venue's state is current again.
    LinkRestored,
    /// The venue now speaks for a different account than before. Nothing
    /// known about the previous one carries over.
    AccountChanged,
    /// The venue's account cannot be traded from here; the sentence says why.
    AccountRefused(&'static str),
    /// An action was sent but its answer was lost or not clear, and
    /// resending it could repeat it. Its outcome is whatever the venue's own
    /// state shows next, never assumed.
    OutcomeUnknown {
        request: VenueRequest,
        id: Option<OrderId>,
    },
    /// An action never reached the venue, and never will.
    NotSent { request: VenueRequest },
    /// The same, because the venue is not on the account the request was made
    /// for, or could not say which it is on. An `exit` leaves a position the
    /// trader may believe closed or protected.
    OtherAccount {
        request: VenueRequest,
        made_for: Option<String>,
        logged_in: Option<String>,
        exit: bool,
    },
    /// The cancel of `order` was not sent over the account: it still waited for
    /// its ticket when the login changed, or the venue is not on `made_for`.
    CancelNotSent { order: String, made_for: String },
    /// An exit was pressed while an order was still on its way: the rest of it
    /// waits for that order.
    ExitWaits,
    /// A close was sized while the venue's reads of the position kept
    /// changing under it: it may leave some open.
    CloseWhileChanging,
    /// A waiting exit was given up, with its symbol or account or after a gap,
    /// before anything of it was sent.
    ExitDropped,
    /// The same with `sent` of it sent already.
    ExitCut { sent: Decimal },
    /// An exit waits because the broker lists no position while no fill shows
    /// that it closed. If it `cancels`, resting orders went first.
    ExitUnlisted { cancels: bool },
    /// An own position the book no longer held, closed at the broker: no round trip.
    UnattributedClose {
        side: Side,
        volume: Decimal,
        price: Decimal,
        reason: String,
        pnl_points: Option<Decimal>,
    },
    /// A close the broker accepted before the account's deals were read, whose
    /// result they do not surely say: it may be on no round trip or day.
    CloseNotCounted,
    /// A flatten closes `closing`, and leaves `covered` to earlier closes that
    /// may still fill.
    ClosedBeside { closing: Decimal, covered: Decimal },
    /// A second close was sent over one that may still fill.
    SecondClose,
    /// The position was turned over a close that may still fill.
    ReversedBeside,
    /// A close filled over what was open: `quantity` on `side` is open now.
    CloseTurned { side: Side, quantity: Decimal },
    /// Own exposure at the broker in the first state, taken as the baseline.
    AdoptedAtConnect { net: Decimal, orders: usize },
}

impl std::fmt::Display for VenueNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Acknowledged { id, venue_ref } => {
                write!(
                    f,
                    "order {id} acknowledged by the broker as ticket {venue_ref}"
                )
            }
            Self::ResetLeftOpen { working, position } => {
                let held = if *position { "the position and " } else { "" };
                write!(
                    f,
                    "nothing was closed at the broker: {held}{working} working order(s) stay open there"
                )
            }
            Self::LinkLost => write!(
                f,
                "broker link lost - showing the last known state; stops and targets already at the broker still rest there"
            ),
            Self::LinkRestored => write!(f, "broker link restored"),
            Self::AccountChanged => write!(
                f,
                "the terminal is logged into a different account now - nothing from the previous one carries over"
            ),
            Self::AccountRefused(sentence) => f.write_str(sentence),
            Self::OutcomeUnknown {
                request: VenueRequest::Submit,
                id: Some(id),
            } => write!(
                f,
                "no clear answer for order {id}: it may be live at the broker - check the terminal before acting again"
            ),
            Self::OutcomeUnknown { request, .. } => f.write_str(request.unclear()),
            Self::NotSent { request } => f.write_str(request.not_sent()),
            Self::OtherAccount {
                request,
                made_for,
                logged_in,
                ..
            } => {
                let made_for = made_for.as_deref().unwrap_or("no known account");
                let sent = request.not_sent();
                match logged_in {
                    Some(here) => write!(
                        f,
                        "{sent} - it was for account {made_for}, and {here} is logged in"
                    ),
                    None => write!(
                        f,
                        "{sent} - it was for account {made_for}, and the terminal did not say which account is logged in"
                    ),
                }
            }
            Self::CancelNotSent { order, made_for } => write!(
                f,
                "nothing was sent: the cancel of {order} never reached the broker - it was for account {made_for}, where the order may still be resting"
            ),
            Self::ExitWaits => write!(
                f,
                "an order is still on its way - the exit closes what is left as soon as it is answered"
            ),
            Self::CloseWhileChanging => write!(
                f,
                "the position was still changing when it was closed - check what is left"
            ),
            Self::ExitDropped => write!(
                f,
                "the exit that was waiting was NOT sent - check the terminal, and press again if a position is open"
            ),
            Self::ExitCut { sent } => write!(
                f,
                "only {sent} of the exit was sent, the rest was NOT - check the position before you press again"
            ),
            Self::ExitUnlisted { cancels } => write!(
                f,
                "the exit still waits: the broker lists no position, but no fill shows that it closed - {}check the terminal",
                if *cancels {
                    "a flatten cancels the orders resting here, a stop too: "
                } else {
                    ""
                }
            ),
            Self::UnattributedClose {
                side,
                volume,
                price,
                reason,
                pnl_points,
            } => {
                let pnl = pnl_points.map_or("P&L unknown".to_owned(), |p| format!("{p} points"));
                let deal = format!("{} {volume} @ {price} ({reason})", side.as_str());
                write!(f, "unattributed broker close: {deal}, {pnl}")
            }
            Self::CloseNotCounted => f.write_str(
                "the result of a close may NOT be counted, nor be in the day's loss: it could not be read for certain from the account's deals - check the terminal",
            ),
            Self::ClosedBeside { closing, covered } if covered.is_zero() => write!(
                f,
                "closing {}; an earlier close got no answer and may still fill",
                closing.normalize()
            ),
            Self::ClosedBeside { closing, covered } => write!(
                f,
                "closing {}; {} more is waiting on an earlier close with no answer - {FLATTEN_AGAIN}",
                closing.normalize(),
                covered.normalize()
            ),
            Self::SecondClose => f.write_str(
                "a second close was sent - the first may still fill too, check the terminal",
            ),
            Self::ReversedBeside => f.write_str(
                "the reversal was sent - the earlier close may still fill too, check the terminal",
            ),
            Self::CloseTurned { side, quantity } => {
                let side = match side {
                    Side::Buy => "LONG",
                    Side::Sell => "SHORT",
                };
                write!(
                    f,
                    "a late close opened the other side: {side} {quantity} is open now - check the terminal"
                )
            }
            Self::AdoptedAtConnect { net, orders } => write!(
                f,
                "own exposure at the broker at connect, taken as the starting point: net {net}, {orders} working order(s)"
            ),
        }
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
