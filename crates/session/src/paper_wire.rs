//! The `trade.*` calls' own words: each call's input states one
//! [`TradeCommand`] through `TryFrom`, and every call answers with a
//! [`TradeResult`]. These are the wire: the control plane decodes the input,
//! runs the command through [`super::TabPaper::execute`] like any other
//! surface, and sends back the result as this module shapes it. Nothing
//! between the two restates them.

use crate::error::SessionError;
use quantick_paper::PaperAccount;
use quantick_paper::account::ExitChoice;
use quantick_paper::desk::PositionActions;
use quantick_paper::format::PositionSummary;
use quantick_trading::{
    ActionEntryKind, ActionSide, Bracket, EntryKind, OrderId, OrderIntent, POSITION_UNKNOWN,
    VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::TradeCommand;

/// The journal kinds each call appends. An order that something other
/// than the trader's own hand asked for has to be distinguishable from one
/// they placed themselves — the same data-honesty rule that labels an
/// inferred aggressor side, applied to authorship.
pub const PLACE_EVENT_KIND: &str = "trade.order.placed";

pub const BRACKET_EVENT_KIND: &str = "trade.order.bracketed";

pub const CANCEL_EVENT_KIND: &str = "trade.order.cancelled";

/// The two one-shot position calls' journal kinds.
pub const FLATTEN_EVENT_KIND: &str = "trade.position.flattened";

pub const REVERSE_EVENT_KIND: &str = "trade.position.reversed";

/// The position card's calls' journal kinds.
pub const CLOSE_EVENT_KIND: &str = "trade.position.closed";

pub const PROTECT_EVENT_KIND: &str = "trade.position.protected";

pub const CANCEL_ALL_EVENT_KIND: &str = "trade.order.cancelled_all";

/// Why a close of nothing, or of less, is refused.
pub const CLOSE_QUANTITY_NOT_POSITIVE: &str =
    "quantity: a close takes off more than zero - leave it out to close the whole position";

/// Why a protect call is refused while flat.
pub const NOTHING_TO_PROTECT: &str = "the account is flat: there is no position to protect";

/// Why a protect call that names no leg is refused.
pub const NOTHING_TO_CHANGE: &str =
    "name a stop_loss, a take_profit or breakeven - a protect call that names none changes nothing";

/// Why a protect call that would keep one leg of a ladder is refused: a
/// ladder has no one level to keep.
pub const LADDER_NAMES_BOTH: &str = "the position's exits are a ladder - name both legs (stop_loss or breakeven, and take_profit) to replace it with one stop and target";

/// Why a protect call naming both a stop and break-even is refused.
pub const BREAKEVEN_OR_STOP: &str =
    "breakeven is a stop at the entry - name it or a stop_loss, not both";

/// Why an order with no quantity was refused: only the ticket sizes one, and
/// only a market order with no levels of its own.
pub const TICKET_SIZES_A_BARE_MARKET: &str = "name the quantity, or leave it out on a market order with no price, stop or target for the ticket to size";

/// Prices arrive as strings, not as JSON numbers.
///
/// A price is a decimal, and a decimal that has been through an IEEE double
/// is not the decimal that was sent — 0.1 + 0.2 is the classic, but on a
/// tick grid it shows up as an order resting one tick from where it was
/// asked for. The whole engine is `Decimal` for this reason; the wire
/// keeps it.
fn decimal(field: &str, text: &str) -> Result<Decimal, SessionError> {
    text.trim()
        .parse::<Decimal>()
        .map_err(|error| SessionError::input(format!("{field}: {error}")))
}

fn optional(field: &str, text: Option<&str>) -> Result<Option<Decimal>, SessionError> {
    text.map(|text| decimal(field, text)).transpose()
}

/// Both legs, replaced wholesale: an absent leg is a cleared one.
fn bracket(stop_loss: Option<&str>, take_profit: Option<&str>) -> Result<Bracket, SessionError> {
    Ok(Bracket::whole(
        optional("stop_loss", stop_loss)?,
        optional("take_profit", take_profit)?,
    ))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceInput {
    pub side: ActionSide,
    pub kind: ActionEntryKind,
    /// Size, as a decimal string. Left out on a `market` order with no
    /// price, stop or target, the ticket sizes it as BUY and SELL do: its
    /// quantity under the risk per trade, and its offsets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
    /// Limit price or stop trigger, as a decimal string. Required for
    /// `limit` and `stop`; refused for `market`, which has no price of its
    /// own by definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
    /// Protective stop to attach to the fill, as a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<String>,
    /// Protective target to attach to the fill, as a decimal string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<String>,
}

/// The armed bracket, the risk per trade and the ruler stay the tab's
/// decisions, made where a click makes them; this only states the order. An
/// error names why the input states no order, in words a caller can correct.
impl TryFrom<PlaceInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(input: PlaceInput) -> Result<Self, SessionError> {
        let side = input.side.into_engine();
        let Some(quantity) = input.quantity.as_deref() else {
            let levels = [&input.price, &input.stop_loss, &input.take_profit];
            let bare = matches!(input.kind.into_engine(), EntryKind::Market)
                && levels.iter().all(|level| level.is_none());
            return bare
                .then_some(Self::Market { side })
                .ok_or_else(|| SessionError::input(TICKET_SIZES_A_BARE_MARKET));
        };
        let quantity = decimal("quantity", quantity)?;
        let price = optional("price", input.price.as_deref())?;
        let intent = match (input.kind.into_engine(), price) {
            (EntryKind::Market, None) => OrderIntent::market(side, quantity),
            (EntryKind::Limit, Some(price)) => OrderIntent::limit(side, quantity, price),
            (EntryKind::Stop, Some(trigger)) => OrderIntent::stop(side, quantity, trigger),
            (EntryKind::Market, Some(_)) => {
                return Err(SessionError::input(
                    "a market order has no price of its own - drop `price`, or ask for a limit or a stop",
                ));
            }
            (EntryKind::Limit | EntryKind::Stop, None) => {
                return Err(SessionError::input(
                    "a limit or stop needs the price it rests at",
                ));
            }
        };
        let named = bracket(input.stop_loss.as_deref(), input.take_profit.as_deref())?;
        Ok(Self::Place {
            intent: Box::new(intent.with_bracket(named)),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BracketInput {
    /// The working order to amend.
    pub order_id: u64,
    /// New protective stop, as a decimal string. Absent clears that leg —
    /// the amendment replaces both wholesale, exactly as the chart's drag
    /// does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<String>,
    /// New protective target; see `stop_loss`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<String>,
}

impl TryFrom<BracketInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(input: BracketInput) -> Result<Self, SessionError> {
        Ok(Self::Amend {
            id: OrderId(input.order_id),
            bracket: Box::new(bracket(
                input.stop_loss.as_deref(),
                input.take_profit.as_deref(),
            )?),
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelInput {
    pub order_id: u64,
}

impl TryFrom<CancelInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(input: CancelInput) -> Result<Self, SessionError> {
        Ok(Self::Cancel {
            id: OrderId(input.order_id),
        })
    }
}

/// The one-shot position calls take nothing: the position is the account's.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "PositionInput")]
pub struct FlattenInput {}

impl TryFrom<FlattenInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(_: FlattenInput) -> Result<Self, SessionError> {
        Ok(Self::Flatten)
    }
}

/// The one-shot position calls take nothing: the position is the account's.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "PositionInput")]
pub struct ReverseInput {}

/// Refused while flat, by the tab, because a reversal of nothing is a caller
/// working from a stale read.
impl TryFrom<ReverseInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(_: ReverseInput) -> Result<Self, SessionError> {
        Ok(Self::Reverse)
    }
}

/// `trade.position.close`: the whole open position, or at most `quantity`
/// of it, at the next print. It never reverses.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClosePositionInput {
    /// How much to close, as a decimal string; more than the position
    /// closes it all. Left out, the whole position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
}

/// The card's Close, or its Close 50% at the quantity named.
impl TryFrom<ClosePositionInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(input: ClosePositionInput) -> Result<Self, SessionError> {
        let Some(quantity) = optional("quantity", input.quantity.as_deref())? else {
            return Ok(Self::Close);
        };
        if quantity <= Decimal::ZERO {
            return Err(SessionError::input(CLOSE_QUANTITY_NOT_POSITIVE));
        }
        Ok(Self::ClosePartial { quantity })
    }
}

/// `trade.position.protect`: the open position's stop and target, one leg
/// at a time as the card moves them.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProtectInput {
    /// The new protective stop, as a decimal string; `null` removes it.
    /// Left out, the stop stays where it is.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_loss: Option<Option<String>>,
    /// The new profit target; see `stop_loss`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub take_profit: Option<Option<String>>,
    /// Move the stop to the average entry, as the card's Breakeven does:
    /// refused unless the position is in profit at the last print.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub breakeven: bool,
}

/// A field that was sent, `null` included, as `Some`; one left out stays
/// `None` through `default`.
fn present<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// A leg the call names, or the level the position has.
fn leg(
    field: &str,
    named: Option<Option<String>>,
    kept: Option<Decimal>,
) -> Result<Option<Decimal>, SessionError> {
    match named {
        Some(level) => optional(field, level.as_deref()),
        None => Ok(kept),
    }
}

/// The bracket the card would send for the same press, read against what
/// guards the account's open position (`PaperAccount::position_bracket`):
/// the legs not named stay, and break-even's stop is the desk's
/// (`quantick_paper::desk::PositionActions::breakeven_stop`). Under a
/// ladder no leg can stay, so both must be named.
impl TryFrom<(ProtectInput, &PaperAccount)> for TradeCommand {
    type Error = SessionError;

    fn try_from((input, account): (ProtectInput, &PaperAccount)) -> Result<Self, SessionError> {
        let Some(position) = account.venue().position() else {
            return Err(SessionError::input(if account.venue().position_unknown() {
                POSITION_UNKNOWN
            } else {
                NOTHING_TO_PROTECT
            }));
        };
        let names_stop = input.stop_loss.is_some() || input.breakeven;
        if !names_stop && input.take_profit.is_none() {
            return Err(SessionError::input(NOTHING_TO_CHANGE));
        }
        if input.breakeven && input.stop_loss.is_some() {
            return Err(SessionError::input(BREAKEVEN_OR_STOP));
        }
        let guard = account.position_bracket(position);
        if guard.is_laddered() && !(names_stop && input.take_profit.is_some()) {
            return Err(SessionError::input(LADDER_NAMES_BOTH));
        }
        let stop_loss = if input.breakeven {
            Some(PositionActions::breakeven_stop(account).map_err(SessionError::input)?)
        } else {
            leg("stop_loss", input.stop_loss, guard.stop_loss())?
        };
        Ok(Self::SetBracket {
            stop_loss,
            take_profit: leg("take_profit", input.take_profit, guard.take_profit())?,
        })
    }
}

/// `trade.order.cancel_all` takes nothing: every working order, resting or
/// in flight, is the account's.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelAllInput {}

impl TryFrom<CancelAllInput> for TradeCommand {
    type Error = SessionError;

    fn try_from(_: CancelAllInput) -> Result<Self, SessionError> {
        Ok(Self::CancelAll)
    }
}

/// What every `trade.*` action answers with.
///
/// `accepted` is the one field a caller must read. A refusal is not an
/// error return here for the same reason it is not one in the venue port:
/// the venue's messages are written to teach, and a result that carried
/// only a status code would throw away the sentence that says what to do
/// instead.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TradeResult {
    /// Whether the venue took the request.
    pub accepted: bool,
    /// The venue's own words when it did not. Absent when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rejected_because: Option<String>,
    /// What else the venue said of it, such as a part that still waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The order this call is about, once the venue has named it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order_id: Option<u64>,
    /// Every order working after the call, so a caller never has to guess
    /// what the account looks like now.
    pub working_orders: Vec<WorkingOrderView>,
    /// The last price the venue had been shown when this call landed.
    ///
    /// Every refusal in this family is a statement about a price relative to
    /// the market, so a caller that got one needs the market to understand
    /// it — and a caller that got an acceptance needs it to know what its
    /// order is resting away from. Absent before the first print, which is
    /// also when nothing can be placed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark_price: Option<String>,
    /// The named exit ladder the ticket is set to, if any. Every call in
    /// this family reports it, because it is what the *next* order will
    /// carry and a caller that placed one needs to know which ladder it
    /// just armed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_strategy: Option<String>,
    /// True while the ticket's exit plan is None: no stop and no target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_exits: Option<bool>,
    /// How far the aim's ruler stands from an entry, in ticks; zero when it
    /// is not in use.
    pub ruler_ticks: u32,
    /// The open position after the call, with its protection; absent while
    /// flat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<PositionView>,
    /// True when the broker lists a position that could not be read: then
    /// `position` is absent and that does not mean flat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_unknown: bool,
    /// A reminder in every result: these fills are simulated.
    pub simulated: bool,
}

/// One working order, as a caller reads it back.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingOrderView {
    pub order_id: u64,
    pub side: String,
    pub kind: String,
    /// Resting price, absent only for an order that has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<String>,
    pub quantity: String,
    /// The protective stop riding this order, armed on its fill.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<String>,
    /// The protective target riding this order; see `stop_loss`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<String>,
    /// How much it would open the other way if it fills whole now: it went
    /// because it only reduced, and less is open since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub would_open: Option<String>,
}

/// The open position, as a caller reads it back.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PositionView {
    pub side: String,
    pub quantity: String,
    pub average_entry_price: String,
    /// The protective stop, absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<String>,
    /// The profit target, absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<String>,
    /// True when exits are split into rungs, each rung's stop and target a
    /// working order; the two levels then show only a whole level the
    /// position holds besides them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub laddered: bool,
    /// True while the broker's account cannot be read: this is the position
    /// as it was read last, not confirmed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub last_read: bool,
}

impl From<PositionSummary> for PositionView {
    fn from(summary: PositionSummary) -> Self {
        Self {
            side: summary.side.as_str().to_owned(),
            quantity: summary.quantity.to_string(),
            average_entry_price: summary.avg_price.to_string(),
            stop_loss: summary.stop_loss.map(|level| level.to_string()),
            take_profit: summary.take_profit.map(|level| level.to_string()),
            laddered: summary.laddered,
            last_read: summary.last_read,
        }
    }
}

impl TradeResult {
    /// What `account` looks like after the venue answered `events`, with the
    /// ruler at `ruler_ticks`: the call's answer, whatever the call was.
    #[must_use]
    pub fn of(account: &PaperAccount, ruler_ticks: u32, events: &[VenueEvent]) -> Self {
        let rejected_because = events.iter().find_map(|event| match event {
            VenueEvent::Rejected(reason) => Some(reason.to_string()),
            _ => None,
        });
        let order_id = events.iter().find_map(|event| match event {
            VenueEvent::Placed(order) | VenueEvent::Updated(order) => Some(order.id.0),
            VenueEvent::Cancelled { order, .. } => Some(order.id.0),
            _ => None,
        });
        let said: Vec<_> = (events.iter())
            .filter_map(|event| match event {
                VenueEvent::Notice(VenueNotice::Acknowledged { .. }) => None,
                VenueEvent::Notice(notice) => Some(notice.to_string()),
                _ => None,
            })
            .collect();
        Self {
            accepted: rejected_because.is_none(),
            rejected_because,
            note: (!said.is_empty()).then(|| said.join(". ")),
            order_id,
            working_orders: account
                .working_orders()
                .iter()
                .map(|order| WorkingOrderView {
                    order_id: order.id.0,
                    side: order.side.as_str().to_owned(),
                    kind: order.kind.as_str().to_owned(),
                    price: order.price.map(|price| price.to_string()),
                    quantity: order.quantity.to_string(),
                    stop_loss: order.bracket.stop_loss().map(|level| level.to_string()),
                    take_profit: order.bracket.take_profit().map(|level| level.to_string()),
                    would_open: account
                        .would_open(order)
                        .map(|quantity| quantity.to_string()),
                })
                .collect(),
            mark_price: account.mark_price().map(|price| price.to_string()),
            selected_strategy: account
                .selected_order_strategy()
                .map(|strategy| strategy.name.clone()),
            no_exits: (account.exit_choice() == ExitChoice::None).then_some(true),
            ruler_ticks,
            position: account.position_summary().map(PositionView::from),
            position_unknown: account.venue().position_unknown(),
            simulated: true,
        }
    }
}

#[cfg(test)]
#[path = "paper_wire_tests.rs"]
mod tests;
