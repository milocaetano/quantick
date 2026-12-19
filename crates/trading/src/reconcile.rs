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

/// The broker's own exposure on a symbol other than the watched one, as a
/// summary rather than lines.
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
    pub kind: Kind,
}

/// What disagrees, with the broker's and the local numbers verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The broker holds a position the local book does not.
    PositionUnbooked { broker: Decimal },
    /// Both hold a position on the symbol, with different net volumes.
    QtyDiffers { broker: Decimal, local: Decimal },
    /// The local book holds a position the broker does not.
    PositionMissing { local: Decimal },
    /// A local working order the broker does not hold (a ghost): the local
    /// line.
    OrderMissing(OrderLine),
    /// An own order at the broker the local view does not know: the
    /// broker's line.
    OrderUnknown(OrderLine),
    /// Own exposure on another symbol that the local view does not account
    /// for: the broker's summary beside the local net and order count.
    ExposureElsewhere {
        broker: SymbolSummary,
        local_net: Decimal,
        local_orders: usize,
    },
}

impl Mismatch {
    fn at(symbol: &str, ticket: Option<u64>, kind: Kind) -> Self {
        Self {
            symbol: symbol.to_owned(),
            ticket,
            kind,
        }
    }

    /// Symbol, kind (in declaration order) and ticket: the sort order, and
    /// what identifies a mismatch across snapshots whatever its numbers.
    #[must_use]
    pub fn key(&self) -> (String, u8, Option<u64>) {
        let rank = match self.kind {
            Kind::PositionUnbooked { .. } => 0,
            Kind::QtyDiffers { .. } => 1,
            Kind::PositionMissing { .. } => 2,
            Kind::OrderMissing(_) => 3,
            Kind::OrderUnknown(_) => 4,
            Kind::ExposureElsewhere { .. } => 5,
        };
        (self.symbol.clone(), rank, self.ticket)
    }
}

/// A net volume and the lowest ticket known for it.
type Net = (Decimal, Option<u64>);

/// The [`Net`] per symbol.
fn nets(lines: &[PositionLine]) -> BTreeMap<&str, Net> {
    let mut nets: BTreeMap<&str, Net> = BTreeMap::new();
    for line in lines {
        let entry = nets.entry(&line.symbol).or_default();
        entry.0 = entry.0.saturating_add(line.net);
        entry.1 = entry.1.into_iter().chain(line.ticket).min();
    }
    nets
}

/// The position mismatch on `symbol` between a local and a broker net, each
/// with its ticket, if the nets differ.
fn position(symbol: &str, (local, mine): Net, (broker, theirs): Net) -> Option<Mismatch> {
    if local == broker {
        return None;
    }
    Some(if local.is_zero() {
        Mismatch::at(symbol, theirs, Kind::PositionUnbooked { broker })
    } else if broker.is_zero() {
        Mismatch::at(symbol, mine, Kind::PositionMissing { local })
    } else {
        Mismatch::at(symbol, theirs.or(mine), Kind::QtyDiffers { broker, local })
    })
}

/// Every disagreement between `expected` and `observed`, sorted by
/// [`Mismatch::key`]. Empty when they agree.
#[must_use]
pub fn reconcile(expected: &Expected, observed: &Observed) -> Vec<Mismatch> {
    let watched = observed.watched.as_str();
    let mut local = nets(&expected.positions);
    let here = local.remove(watched).unwrap_or_default();
    let there = nets(&observed.positions).remove(watched);
    let mut out = Vec::from_iter(position(watched, here, there.unwrap_or_default()));

    let (mine, away): (Vec<&OrderLine>, Vec<_>) =
        expected.orders.iter().partition(|o| o.symbol == watched);
    let theirs: Vec<&OrderLine> = observed.orders.iter().collect();
    let held = |orders: &[&OrderLine], ticket| orders.iter().any(|o| o.ticket == ticket);
    let missing: fn(OrderLine) -> Kind = Kind::OrderMissing;
    for (orders, others, kind) in [
        (&mine, &theirs, missing),
        (&theirs, &mine, Kind::OrderUnknown),
    ] {
        for o in orders.iter().filter(|o| !held(others, o.ticket)) {
            out.push(Mismatch::at(&o.symbol, Some(o.ticket), kind((*o).clone())));
        }
    }

    let mut summaries: BTreeMap<&str, SymbolSummary> = BTreeMap::new();
    for line in observed.elsewhere.iter().filter(|s| s.symbol != watched) {
        let sum = summaries.entry(&line.symbol).or_default();
        sum.net = sum.net.saturating_add(line.net);
        sum.positions += line.positions;
        sum.orders += line.orders;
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
            let kind = Kind::ExposureElsewhere {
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
    previous: BTreeSet<(String, u8, Option<u64>)>,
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
