//! The words on a bracket leg's in-plot tag, in a resting order's grammar:
//! a pill at rest, the whole statement under the pointer.
//!
//! The pill says what the leg is and what it is worth (`SL -77.29`), never its
//! price (the gutter chip's job). The ✕ waits for the pointer: a stop cleared
//! by one stray press beside the axis is protection lost. A leg on an unfilled
//! order names its order (`#1 SL -5`), since two resting orders' legs are
//! otherwise identical and proximity lies, and paints as an outlined ghost,
//! since `SL -5` in a solid pill reads exactly like a live position's stop.

use quantick_engine::Side;
use quantick_trading::{BracketTarget, signed_points};
use rust_decimal::Decimal;

use crate::account::Leg;
use crate::format::{fmt_decimal, fmt_points};
use crate::pnl::SymbolPnl;

/// One protective leg, as its tag and line read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegPaint {
    /// Whose leg this is. Also the drag identity: a leg being moved and a
    /// leg being created differ only in whether it existed a frame ago.
    pub owner: BracketTarget,
    /// The broker's ticket for the owner, when a broker holds it: the tag
    /// names that number (`#88412094 TP`) instead of the account's own.
    pub owner_ref: Option<u64>,
    pub leg: Leg,
    /// Side of the trade the leg protects.
    pub side: Side,
    /// The price the leg is measured against: the position's average entry,
    /// or the order's own resting price.
    pub reference: Decimal,
    /// Size, so a level can be read as points rather than as a price.
    pub quantity: Decimal,
    /// This leg's level today, `None` while it does not exist yet.
    pub level: Option<Decimal>,
    /// The other leg's level, for the R:R read while dragging.
    pub other_level: Option<Decimal>,
    /// Whether the leg belongs to an order that has not filled: it is a
    /// promise, not a live exit, and paints dashed and ghosted to say so.
    pub pending: bool,
}

/// The words on a leg's tag. At rest: the order's id while unfilled, the leg,
/// and its worth in the ticket's leading figure (`#1 SL -5 pts × 1`,
/// `TP +2.00 BRL`). Open: `on fill` after it, and the R:R while `dragging`.
#[must_use]
pub fn leg_tag_text(
    paint: &LegPaint,
    shown: Decimal,
    open: bool,
    dragging: bool,
    pnl: SymbolPnl<'_>,
) -> String {
    let owner = match (paint.owner_ref, paint.owner) {
        (Some(ticket), _) => format!("#{ticket} "),
        (None, BracketTarget::Order(id)) => format!("#{} ", id.0),
        (None, BracketTarget::Position) => String::new(),
    };
    let at = signed_points(paint.side, paint.reference, shown, paint.quantity);
    let figure = pnl.reader.compact(pnl.symbol, at, paint.quantity);
    let mut text = format!("{owner}{} {figure}", paint.leg.word());
    if !open {
        return text;
    }
    if paint.pending {
        text.push_str(" · on fill");
    }
    if dragging && let Some(ratio) = rr_ratio(paint, shown) {
        text.push_str(&format!(" · R:R {ratio}"));
    }
    text
}

/// The words on one rung of a laddered bracket: the leg, its level, the
/// slice it closes and that slice's worth (`TP 210215 · 2 · +184.00 BRL`).
/// A rung with no quantity of its own covers the whole fill, so it reads
/// `all` and is worth the owner's `whole` size: a size the trader never set
/// would be a worth they act on.
#[must_use]
pub fn rung_tag_text(
    leg: Leg,
    side: Side,
    reference: Decimal,
    level: Decimal,
    slice: Option<Decimal>,
    whole: Decimal,
    pnl: SymbolPnl<'_>,
) -> String {
    let quantity = slice.unwrap_or(whole);
    let at = signed_points(side, reference, level, quantity);
    let figure = pnl.reader.compact(pnl.symbol, at, quantity);
    let slice = slice.map_or_else(|| "all".to_owned(), fmt_decimal);
    format!("{} {} · {slice} · {figure}", leg.word(), fmt_decimal(level))
}

/// One leg the aim would carry, as its chip reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AimLeg {
    pub leg: Leg,
    /// Side of the order being aimed.
    pub side: Side,
    /// The aimed price: where the order would rest.
    pub entry: Decimal,
    pub level: Decimal,
    /// The size the click would send; see [`super::CmdPreview::quantity`].
    pub quantity: Option<Decimal>,
}

/// The words on one leg the aim carries, before the click: its worth if the
/// order fills and the leg is hit, money and points, the leading figure first
/// (`TP +92.00 BRL · +460 pts × 1`). `slice` names a ladder rung's part (`all`
/// for the rest); `even` closes with the ruler's `1:1`. With no size, only the
/// word stands: a worth for a size nobody can send is a number the trader
/// would act on.
#[must_use]
pub fn aim_leg_text(aim: &AimLeg, slice: Option<&str>, even: bool, pnl: SymbolPnl<'_>) -> String {
    let mut text = aim.leg.word().to_owned();
    if let Some(quantity) = aim.quantity {
        let at = signed_points(aim.side, aim.entry, aim.level, quantity);
        text.push(' ');
        text.push_str(&pnl.reader.trade(pnl.symbol, at, quantity));
    }
    if let Some(slice) = slice {
        text.push_str(&format!(" · {slice}"));
    }
    if even {
        text.push_str(" · 1:1");
    }
    text
}

/// Reward over risk at the dragged level, against the other leg — the read
/// that turns a drag into a decision. `None` until both legs are known or
/// while the risk is zero.
fn rr_ratio(paint: &LegPaint, dragged: Decimal) -> Option<String> {
    let other = paint.other_level?;
    let entry = paint.reference;
    let (stop, target) = match paint.leg {
        Leg::StopLoss => (dragged, other),
        Leg::TakeProfit => (other, dragged),
    };
    let risk = entry.saturating_sub(stop).abs();
    let reward = target.saturating_sub(entry).abs();
    (risk > Decimal::ZERO).then(|| fmt_points(reward / risk))
}
