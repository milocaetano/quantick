//! Where the day locks and where it comes back to zero: the prices the
//! chart's price-axis marks stand at.
//!
//! Owner of the mark math, read off the lock's own day and never off the
//! trade CSVs. The lock mark is the price at which closing the open
//! position would bring the day's counted loss to the daily limit; the
//! break-even mark is the price at which closing it would bring the day's
//! result back to zero.
//!
//! Contract:
//! - Hidden (`None`) while the daily-loss rule is off.
//! - With a position open, one side: its own, from its average entry and
//!   its quantity. Flat, two sides: what an entry of the ticket's quantity
//!   at the last price would face, a long and a short.
//! - No lock price once the day is locked: nothing is left to lose. Flat on
//!   a locked day there are no marks at all, since no entry may open.
//! - Prices sit on the instrument's tick: the lock mark is the best price at
//!   which a close locks the day, the break-even mark the worst price at
//!   which a close leaves the day at or above zero.
//! - Results are points times contracts, the journal's `pnl_points` and the
//!   unit of the limit, so a price distance times the quantity is the
//!   result; no point value enters.
//! - One route's day, one position: another symbol's open position on the
//!   same route is not in it.

use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{LockRules, LossBasis, RouteDay};

/// How the trader wants the marks drawn: each a dashed line, else a tag (name
/// and price at the axis), else a small tick there. New ones are tags; a saved
/// choice without the tick fields is drawn as before. It lives in the paper
/// sidecar, so an unknown field is ignored rather than refused: a newer
/// build's choice must not make an older one drop the whole file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MarkDisplay {
    /// The lock mark as a dashed line across the pane.
    pub lock_dashed: bool,
    /// Whether the break-even mark is shown at all.
    pub break_even: bool,
    /// The break-even mark as a dashed line across the pane.
    pub break_even_dashed: bool,
    /// The lock mark, not dashed, as a tick rather than a tag.
    #[serde(default = "ticked")]
    pub lock_tick: bool,
    /// The same for break-even.
    #[serde(default = "ticked")]
    pub break_even_tick: bool,
}

/// A choice saved before there were tags drew a tick.
fn ticked() -> bool {
    true
}

/// What the marks are measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkBasis {
    /// The open position.
    Position {
        long: bool,
        entry: Decimal,
        quantity: Decimal,
    },
    /// No position: an entry of `quantity` at `price`, either way.
    Flat { price: Decimal, quantity: Decimal },
}

/// The marks one route's day puts on the price axis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct LockMarks {
    /// `sim`, `demo` or `real`.
    pub route: String,
    /// `true` with a position open; `false` while flat, when the marks are
    /// what an entry of `quantity` at `reference` would face.
    pub position: bool,
    /// The position's average entry, or the last price while flat.
    #[schemars(with = "String")]
    pub reference: Decimal,
    /// The position's size, or the ticket's while flat.
    #[schemars(with = "String")]
    pub quantity: Decimal,
    /// The daily limit, in points times contracts.
    #[schemars(with = "String")]
    pub limit_points: Decimal,
    /// The day's result so far, in points times contracts.
    #[schemars(with = "String")]
    pub result_points: Decimal,
    /// The day is locked already: no lock price stands.
    pub locked: bool,
    /// The position's side, or a long then a short while flat.
    pub sides: Vec<SideMarks>,
}

/// One side's two prices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SideMarks {
    /// A long (buy) position or entry; a short one otherwise.
    pub long: bool,
    /// Where a close locks the day; `None` once it is locked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub lock: Option<Decimal>,
    /// Where a close brings the day back to zero; `None` while flat on a
    /// day still at zero, where it would be the entry itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub break_even: Option<Decimal>,
}

impl LockMarks {
    /// Price points per contract from the reference to `price`.
    #[must_use]
    pub fn distance(&self, price: Decimal) -> Decimal {
        (price - self.reference).abs()
    }
}

/// The marks `ledger` puts on `basis` under `rules`, on a `tick` grid.
pub(super) fn of(
    route: &str,
    rules: &LockRules,
    ledger: &RouteDay,
    basis: &MarkBasis,
    tick: Decimal,
) -> Option<LockMarks> {
    let loss = &rules.daily_loss;
    if !loss.enabled {
        return None;
    }
    let locked = ledger.locked.is_some();
    // What the open position may still lose before the day locks.
    let budget = match loss.basis {
        LossBasis::Net => loss.limit_points + ledger.net_points,
        LossBasis::Gross => loss.limit_points - ledger.gross_loss_points,
        LossBasis::Peak => loss.limit_points - (ledger.best_points - ledger.net_points),
    };
    let budget = (!locked && budget > Decimal::ZERO).then_some(budget);
    let net = ledger.net_points;
    let (position, reference, quantity, sides): (bool, Decimal, Decimal, &[bool]) = match *basis {
        MarkBasis::Position {
            long,
            entry,
            quantity,
        } => (true, entry, quantity, if long { &[true] } else { &[false] }),
        MarkBasis::Flat { price, quantity } => (false, price, quantity, &[true, false]),
    };
    if quantity <= Decimal::ZERO || (!position && locked) {
        return None;
    }
    let sides = sides
        .iter()
        .map(|&long| {
            let sign = if long { Decimal::ONE } else { -Decimal::ONE };
            // A long locks below its entry, so its lock rounds down to the
            // best tick that still locks; a short mirrors it.
            let lock =
                budget.map(|budget| on_tick(reference - sign * budget / quantity, tick, !long));
            let break_even = (position || !net.is_zero())
                .then(|| on_tick(reference - sign * net / quantity, tick, long));
            SideMarks {
                long,
                lock,
                break_even,
            }
        })
        .collect();
    Some(LockMarks {
        route: route.to_owned(),
        position,
        reference,
        quantity,
        limit_points: loss.limit_points,
        result_points: net,
        locked,
        sides,
    })
}

/// `price` on the `tick` grid, rounded up or down; a tick of zero leaves it.
fn on_tick(price: Decimal, tick: Decimal, up: bool) -> Decimal {
    if tick <= Decimal::ZERO {
        return price.normalize();
    }
    let strategy = if up {
        RoundingStrategy::ToPositiveInfinity
    } else {
        RoundingStrategy::ToNegativeInfinity
    };
    ((price / tick).round_dp_with_strategy(0, strategy) * tick).normalize()
}
