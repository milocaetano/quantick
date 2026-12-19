//! The local book against the broker's own snapshot: each disagreement is
//! labelled as a [`Mismatch`] with both sides' numbers verbatim, never
//! patched. [`Persisting`] keeps those that survive two snapshots, so an
//! order in flight is not reported. Volumes are [`Decimal`], compared exactly.

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::Side;
use rust_decimal::Decimal;

/// A net position on one symbol: positive long, negative short.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PositionLine {
    pub symbol: String,
    /// The broker's ticket for the position, where one is known.
    pub ticket: Option<u64>,
    pub net: Decimal,
}

/// One own working order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderLine {
    pub ticket: u64,
    pub symbol: String,
    pub side: Side,
    pub volume: Decimal,
    pub price: Decimal,
}

/// The broker's own exposure on a symbol other than the watched one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SymbolSummary {
    pub symbol: String,
    pub net: Decimal,
    pub positions: usize,
    pub orders: usize,
}

/// The local view: positions booked from deals and own working orders.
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub symbol: String,
    /// The position's or order's ticket, where one is known.
    pub ticket: Option<u64>,
    pub kind: MismatchKind,
}

/// What disagrees, with the broker's and the local numbers verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// Own exposure on another symbol the local view does not account for.
    ExposureElsewhere {
        broker: SymbolSummary,
        local_net: Decimal,
        local_orders: usize,
    },
}

impl Mismatch {
    fn at(symbol: &str, ticket: Option<u64>, kind: MismatchKind) -> Self {
        Self {
            symbol: symbol.to_owned(),
            ticket,
            kind,
        }
    }

    #[must_use]
    pub fn key(&self) -> MismatchKey {
        let rank = match self.kind {
            MismatchKind::PositionUnbooked { .. } => 0,
            MismatchKind::QtyDiffers { .. } => 1,
            MismatchKind::PositionMissing { .. } => 2,
            MismatchKind::OrderMissing(_) => 3,
            MismatchKind::OrderUnknown(_) => 4,
            MismatchKind::ExposureElsewhere { .. } => 5,
        };
        MismatchKey(self.symbol.clone(), rank, self.ticket)
    }
}

/// What identifies a [`Mismatch`] across snapshots, whatever its numbers, and
/// its sort order: symbol, then kind in declaration order, then ticket.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MismatchKey(String, u8, Option<u64>);

type Net = (Decimal, Option<u64>);

/// The net volume and the lowest known ticket per symbol.
fn nets(lines: &[PositionLine]) -> BTreeMap<&str, Net> {
    let mut nets: BTreeMap<&str, Net> = BTreeMap::new();
    for line in lines {
        let entry = nets.entry(&line.symbol).or_default();
        entry.0 += line.net;
        entry.1 = entry.1.into_iter().chain(line.ticket).min();
    }
    nets
}

/// The position mismatch between two nets on `symbol`, if they differ.
fn position(symbol: &str, (local, mine): Net, (broker, theirs): Net) -> Option<Mismatch> {
    if local == broker {
        return None;
    }
    let either = theirs.or(mine);
    Some(if local.is_zero() {
        Mismatch::at(symbol, theirs, MismatchKind::PositionUnbooked { broker })
    } else if broker.is_zero() {
        Mismatch::at(symbol, mine, MismatchKind::PositionMissing { local })
    } else {
        Mismatch::at(symbol, either, MismatchKind::QtyDiffers { broker, local })
    })
}

/// Every disagreement, sorted by [`Mismatch::key`]; empty when the views
/// agree, and when `observed.watched` is empty: call it only once the broker
/// acknowledged the watch. Lines on any other symbol, on either side, compare
/// through its summary. Orders match by ticket only, on purpose: a partial
/// fill shows in the position check, and volume or price would flag every
/// modify in flight. Never call it while a request, an entry or a close is
/// in flight: the views legitimately differ then.
#[must_use]
pub fn reconcile(expected: &Expected, observed: &Observed) -> Vec<Mismatch> {
    let watched = observed.watched.as_str();
    if watched.is_empty() {
        return Vec::new();
    }
    let mut local = nets(&expected.positions);
    let here = local.remove(watched).unwrap_or_default();
    let there = nets(&observed.positions).remove(watched);
    let mut out = Vec::from_iter(position(watched, here, there.unwrap_or_default()));
    let (mine, away): (Vec<&OrderLine>, Vec<_>) =
        expected.orders.iter().partition(|o| o.symbol == watched);
    let (theirs, beyond): (Vec<&OrderLine>, Vec<_>) =
        observed.orders.iter().partition(|o| o.symbol == watched);
    let held = |orders: &[&OrderLine], ticket| orders.iter().any(|o| o.ticket == ticket);
    for o in mine.iter().filter(|o| !held(&theirs, o.ticket)) {
        let kind = MismatchKind::OrderMissing((*o).clone());
        out.push(Mismatch::at(watched, Some(o.ticket), kind));
    }
    for o in theirs.iter().filter(|o| !held(&mine, o.ticket)) {
        let kind = MismatchKind::OrderUnknown((*o).clone());
        out.push(Mismatch::at(watched, Some(o.ticket), kind));
    }

    let mut summaries: BTreeMap<&str, SymbolSummary> = BTreeMap::new();
    let told = (observed.elsewhere.iter()).map(|s| (&s.symbol, s.net, s.positions, s.orders));
    let lines = observed.positions.iter().map(|p| (&p.symbol, p.net, 1, 0));
    let orders = beyond.iter().map(|o| (&o.symbol, Decimal::ZERO, 0, 1));
    let all = told.chain(lines).chain(orders);
    for (symbol, net, positions, orders) in all.filter(|line| line.0 != watched) {
        let sum = summaries.entry(symbol).or_default();
        sum.net += net;
        sum.positions += positions;
        sum.orders += orders;
    }
    let mut symbols: BTreeSet<&str> = local.keys().copied().collect();
    symbols.extend(summaries.keys());
    symbols.extend(away.iter().map(|o| o.symbol.as_str()));
    for symbol in symbols {
        let (net, ticket) = local.get(symbol).copied().unwrap_or_default();
        let orders = away.iter().filter(|o| o.symbol == symbol).count();
        let mut broker = summaries.remove(symbol).unwrap_or_default();
        broker.symbol = symbol.to_owned();
        let unaccounted = net.is_zero() && orders == 0;
        let silent = broker.net.is_zero() && broker.positions == 0 && broker.orders == 0;
        if unaccounted && !silent || !unaccounted && orders != broker.orders {
            let kind = MismatchKind::ExposureElsewhere {
                broker,
                local_net: net,
                local_orders: orders,
            };
            out.push(Mismatch::at(symbol, None, kind));
        } else if !unaccounted {
            out.extend(position(symbol, (net, ticket), (broker.net, None)));
        }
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
