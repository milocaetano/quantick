//! The local book against the broker's own snapshot: each disagreement is
//! labelled as a [`Mismatch`] with both sides' numbers verbatim, never
//! patched. [`Persisting`] keeps those that survive two snapshots, so an
//! order in flight is not reported. Volumes are [`Decimal`], compared exactly.

use std::collections::BTreeSet;

use quantick_engine::Side;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::VenueNotice;

/// Why entries wait: a persisting mismatch unacknowledged, or the account unread.
pub const UNRECONCILED: &str = "the broker and the book disagree - the trader must acknowledge it in the Trading panel (trade.reconcile.ack)";
/// Why entries wait: a new order got no clear answer, so it may be live.
pub const ORDER_IN_DOUBT: &str = "an order got no clear answer and may be live - check the terminal, then acknowledge it in the Trading panel (trade.reconcile.ack)";
/// Why entries wait: an exit was refused or not sent. The position itself is no
/// less certain for it.
pub const EXIT_UNSENT: &str = "the last exit was not carried out - press it again, or acknowledge it in the Trading panel (trade.reconcile.ack)";
pub const ACCOUNT_UNREAD: &str =
    "the broker's account could not be read - entries wait until it can";

/// A net position on the watched symbol: positive long, negative short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionLine {
    /// The broker's ticket for the position, where one is known.
    pub ticket: Option<u64>,
    pub net: Decimal,
}

/// One own working order on the watched symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OrderLine {
    pub ticket: u64,
    #[serde(with = "SideDef")]
    #[schemars(with = "SideDef")]
    pub side: Side,
    pub volume: Decimal,
    pub price: Decimal,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(remote = "Side", rename_all = "snake_case")]
enum SideDef {
    Buy,
    Sell,
}

/// The broker's own exposure on a symbol other than the watched one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SymbolSummary {
    pub symbol: String,
    pub net: Decimal,
    pub positions: u32,
    pub orders: u32,
}

/// The local view of the watched symbol: the position booked from deals and
/// own working orders. It holds nothing on any other symbol.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Expected {
    pub positions: Vec<PositionLine>,
    pub orders: Vec<OrderLine>,
}

/// The broker's own-magic state from one snapshot: full lines for the
/// watched symbol, a summary per other symbol.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observed {
    pub watched: String,
    pub positions: Vec<PositionLine>,
    pub orders: Vec<OrderLine>,
    pub elsewhere: Vec<SymbolSummary>,
}

/// One disagreement between the local view and the broker: where it is,
/// and what each side says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Mismatch {
    pub symbol: String,
    /// The position's or order's ticket, where one is known.
    pub ticket: Option<u64>,
    pub kind: MismatchKind,
}

/// What disagrees, with the broker's and the local numbers verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MismatchKind {
    /// The broker holds a position the local book does not.
    PositionUnbooked { broker: Decimal },
    /// Both hold a position on the symbol, with different net volumes.
    QtyDiffers { broker: Decimal, local: Decimal },
    /// The local book holds a position the broker does not.
    PositionMissing { local: Decimal },
    /// A local working order the broker does not hold (a ghost).
    OrderMissing(OrderLine),
    /// An own order at the broker the local view does not know.
    OrderUnknown(OrderLine),
    /// Own exposure on another symbol, which the local view never holds.
    ExposureElsewhere(SymbolSummary),
    /// A new order the broker gave no clear answer to: it may be live. `tag`
    /// is the comment it carries at the broker; no `price` is a market order.
    OrderInDoubt {
        tag: String,
        #[serde(with = "SideDef")]
        #[schemars(with = "SideDef")]
        side: Side,
        volume: Decimal,
        price: Option<Decimal>,
    },
    /// An exit waits for a position the broker does not list and no fill shows
    /// closed. An ack ends it unsent. If it `cancels`, resting orders went first.
    ExitUnlisted { cancels: bool },
    /// An exit was refused, or its wait ended without sending it: `said` tells
    /// which. If it `cancels`, resting orders went first.
    ExitUnsent {
        account: Option<u64>,
        said: String,
        cancels: bool,
    },
}

impl Mismatch {
    #[must_use]
    pub fn key(&self) -> MismatchKey {
        let rank = match self.kind {
            MismatchKind::PositionUnbooked { .. } => 0,
            MismatchKind::QtyDiffers { .. } => 1,
            MismatchKind::PositionMissing { .. } => 2,
            MismatchKind::OrderMissing(_) => 3,
            MismatchKind::OrderUnknown(_) => 4,
            MismatchKind::ExposureElsewhere(_) => 5,
            MismatchKind::OrderInDoubt { .. } => 6,
            MismatchKind::ExitUnlisted { .. } => 7,
            MismatchKind::ExitUnsent { .. } => 8,
        };
        MismatchKey(self.symbol.clone(), rank, self.ticket)
    }

    /// Whether it is an order nobody knows the fate of, not a disagreement.
    #[must_use]
    pub fn is_doubt(&self) -> bool {
        matches!(self.kind, MismatchKind::OrderInDoubt { .. })
    }

    /// Whether it is an exit not carried out: an ack ends one that waits.
    #[must_use]
    pub fn is_exit(&self) -> bool {
        matches!(
            self.kind,
            MismatchKind::ExitUnlisted { .. } | MismatchKind::ExitUnsent { .. }
        )
    }

    /// Whether it is an exit that was refused or not sent.
    #[must_use]
    pub fn is_unsent(&self) -> bool {
        matches!(self.kind, MismatchKind::ExitUnsent { .. })
    }

    /// What acking it moves the deal-booked net by: the broker's less the book's.
    pub fn delta(&self) -> Option<Decimal> {
        match self.kind {
            MismatchKind::PositionUnbooked { broker } => Some(broker),
            MismatchKind::QtyDiffers { broker, local } => Some(broker - local),
            MismatchKind::PositionMissing { local } => Some(-local),
            _ => None,
        }
    }
}

impl std::fmt::Display for OrderLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} @ {}", self.side.as_str(), self.volume, self.price)
    }
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use MismatchKind as K;
        let (s, z) = (&self.symbol, Decimal::ZERO);
        let (broker, book) = match &self.kind {
            K::PositionUnbooked { broker } => (*broker, z),
            K::QtyDiffers { broker, local } => (*broker, *local),
            K::PositionMissing { local } => (z, *local),
            K::OrderMissing(o) => return write!(f, "order {} gone at the broker: {o}", o.ticket),
            K::OrderUnknown(o) => return write!(f, "order {} unknown to the book: {o}", o.ticket),
            K::OrderInDoubt {
                tag,
                side,
                volume,
                price,
            } => {
                let side = side.as_str();
                let at = price.map_or("at market".to_owned(), |price| format!("@ {price}"));
                let ticket = (self.ticket).map_or(String::new(), |t| format!("ticket {t}, "));
                return write!(
                    f,
                    "order may be live: {side} {volume} {s} {at} - check the terminal ({ticket}comment {tag})"
                );
            }
            K::ExitUnlisted { cancels } => {
                let waits = VenueNotice::ExitUnlisted { cancels: *cancels };
                return write!(f, "{waits}; acknowledging ends the wait, the exit unsent");
            }
            K::ExitUnsent {
                account,
                said,
                cancels,
            } => {
                let of = account.map_or(String::new(), |login| format!(", account {login}"));
                let stop = if *cancels {
                    "; the orders resting there were cancelled first, so the position may have no stop now"
                } else {
                    ""
                };
                return write!(
                    f,
                    "last exit on {s}{of}: {said}{stop}; no new order until you acknowledge this or press again"
                );
            }
            K::ExposureElsewhere(e) => return write!(f, "own exposure on {s}: net {}", e.net),
        };
        write!(f, "{s} position: broker {broker}, book {book}")
    }
}

/// The book against the broker as a venue last compared them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReconcileReport {
    /// Each mismatch seen in two states in a row, with the newest numbers.
    pub mismatches: Vec<Mismatch>,
    /// Those the trader acknowledged as they stand (`trade.reconcile.ack`).
    pub acked: Vec<Mismatch>,
    /// The bridge could not list the account: never read as flat.
    pub account_unread: bool,
    /// The last state was not compared: a request in flight, or unread.
    pub paused: bool,
    /// Moves whenever `mismatches` does: an ack names the one it saw.
    pub revision: u64,
}

impl ReconcileReport {
    /// What blocks entries until acked; own exposure elsewhere is reported only.
    pub fn unacked(&self) -> impl Iterator<Item = &Mismatch> {
        let blocks = |m: &&Mismatch| !matches!(m.kind, MismatchKind::ExposureElsewhere(_));
        (self.mismatches.iter().filter(blocks)).filter(|m| !self.acked.contains(m))
    }

    /// Why an ack of the mismatches `revision` showed is refused now, if it is.
    pub fn ack_block(&self, revision: u64) -> Option<&'static str> {
        if self.paused {
            return Some("the broker view is settling - acknowledge again in a moment");
        }
        self.doubt_ack_block(revision)
    }

    /// The same for the orders in doubt: only that the list moved. Nothing in
    /// flight or unread can say more of an order whose answer is over.
    pub fn doubt_ack_block(&self, revision: u64) -> Option<&'static str> {
        (revision != self.revision).then_some("the mismatches changed since they were shown")
    }
}

/// What identifies a [`Mismatch`] across snapshots, whatever its numbers, and
/// its sort order: symbol, then kind in declaration order, then ticket.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MismatchKey(String, u8, Option<u64>);

/// The net volume and the lowest known ticket of `lines`.
fn net(lines: &[PositionLine]) -> (Decimal, Option<u64>) {
    let tickets = lines.iter().filter_map(|line| line.ticket);
    (lines.iter().map(|line| line.net).sum(), tickets.min())
}

/// Every disagreement, sorted by [`Mismatch::key`]; empty when the views
/// agree, and when `observed.watched` is empty: call it only once the broker
/// acknowledged the watch. Orders match by ticket only, on purpose: a partial
/// fill shows in the position check, and volume or price would flag every
/// modify in flight. Never call it while a request, an entry or a close is
/// in flight: the views legitimately differ then.
#[must_use]
pub fn reconcile(expected: &Expected, observed: &Observed) -> Vec<Mismatch> {
    let watched = observed.watched.as_str();
    if watched.is_empty() {
        return Vec::new();
    }
    let at = |ticket, kind| Mismatch {
        symbol: watched.to_owned(),
        ticket,
        kind,
    };
    let ((local, mine), (broker, theirs)) = (net(&expected.positions), net(&observed.positions));
    let mut out = Vec::new();
    if local != broker {
        out.push(if local.is_zero() {
            at(theirs, MismatchKind::PositionUnbooked { broker })
        } else if broker.is_zero() {
            at(mine, MismatchKind::PositionMissing { local })
        } else {
            at(theirs.or(mine), MismatchKind::QtyDiffers { broker, local })
        });
    }
    let held = |orders: &[OrderLine], ticket| orders.iter().any(|o| o.ticket == ticket);
    for o in (expected.orders.iter()).filter(|o| !held(&observed.orders, o.ticket)) {
        out.push(at(Some(o.ticket), MismatchKind::OrderMissing(o.clone())));
    }
    for o in (observed.orders.iter()).filter(|o| !held(&expected.orders, o.ticket)) {
        out.push(at(Some(o.ticket), MismatchKind::OrderUnknown(o.clone())));
    }
    let open = |s: &&SymbolSummary| !s.net.is_zero() || s.positions > 0 || s.orders > 0;
    for summary in (observed.elsewhere.iter())
        .filter(|s| s.symbol != watched)
        .filter(open)
    {
        out.push(Mismatch {
            symbol: summary.symbol.clone(),
            ticket: None,
            kind: MismatchKind::ExposureElsewhere(summary.clone()),
        });
    }
    out.sort_by_key(Mismatch::key);
    out
}

/// Keeps the mismatches present in two consecutive snapshots.
#[derive(Debug, Clone, Default)]
pub struct Persisting {
    previous: BTreeSet<MismatchKey>,
}

impl Persisting {
    /// The mismatches in `current` whose [`Mismatch::key`] the previous call
    /// also saw, with this snapshot's numbers: a changing quantity persists.
    pub fn observe(&mut self, mut current: Vec<Mismatch>) -> Vec<Mismatch> {
        let keys = current.iter().map(Mismatch::key).collect();
        let previous = std::mem::replace(&mut self.previous, keys);
        current.retain(|m| previous.contains(&m.key()));
        current
    }
}

#[cfg(test)]
#[path = "reconcile_tests.rs"]
mod tests;
