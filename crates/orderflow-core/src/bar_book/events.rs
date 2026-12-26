//! A bar's prints and recorded depth changes, one by one.
//!
//! Contract:
//! - The two streams share no sequence number, and some venues stamp depth
//!   locally, so the order is by time, never market order: at one instant
//!   prints come first, by id, then depth changes, by side and price; a
//!   bucket that changed twice at one instant keeps the book's own order.
//!   None of it depends on how the streams arrived.
//! - A depth change is a cut in the store's runs: a bucket's new total once
//!   it moved past [`FlowReadMeta::depth_precision`](crate::flow_read::FlowReadMeta::depth_precision),
//!   appeared or vanished. Smaller moves are not recorded, and a bucket that
//!   emptied and filled again at one instant is its last total, once: no
//!   change at all where that is the total it had.
//! - The book at the open is not a change: what changed at the open's own
//!   instant is already in [`BarBook::open`](super::BarBook::open), and only
//!   marks that instant's prints as tied.
//! - The caller has checked that both streams were recorded for the time
//!   read, so every run that starts after the open is a change: a snapshot
//!   there would be a gap, and retention's floor lies at or before the open.

use std::collections::BTreeMap;
use std::ops::{ControlFlow, Range, RangeInclusive};

use rust_decimal::Decimal;

use super::{Span, read_all};
use crate::flow_read::FlowRead;
use crate::history::{Aggression, AggressorSide, LiquidityRun, RestingSide};

/// Most events kept per bar.
pub const MAX_BAR_EVENTS: usize = 4_096;

/// A bar's events in the module's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarEvents {
    pub entries: Vec<BarEvent>,
    /// The bar held more events than the cap; the first by time are kept.
    pub truncated: bool,
    /// The last instant read: a later event of the bar is not known here.
    pub through_ms: i64,
}

/// One print or one depth change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarEvent {
    pub time_ms: i64,
    /// The print's price, or the bucket's inclusive lower edge.
    pub price: Decimal,
    /// The other stream has an event at this instant: which came first is
    /// not known.
    pub tied: bool,
    pub kind: BarEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarEventKind {
    Trade {
        id: u64,
        quantity: Decimal,
        side: AggressorSide,
    },
    Depth {
        side: RestingSide,
        /// The bucket's new total: 0 where the book reported it empty,
        /// `None` where it slid out of a limited ladder's view, so what
        /// rests there is not known.
        total: Option<Decimal>,
    },
}

/// The first `cap` events of `time`, part of the bar that opened at `open`,
/// in the bar's price range.
pub(super) fn events(
    read: &dyn FlowRead,
    open: i64,
    time: Range<i64>,
    prices: &RangeInclusive<Decimal>,
    cap: usize,
) -> BarEvents {
    let trades = trades(read, &time, prices, cap);
    let span = Span::new(&read.meta(), prices.clone());
    let (changes, changed_at_open) = changes(read, open, &time, &span, cap);
    let through_ms = time.end - 1;
    let truncated = trades.len() + changes.len() > cap;

    // Each list holds its stream's first events past the cap, so an entry
    // kept below finds its tie here even when the tie itself is cut.
    let traded: Vec<i64> = trades.iter().map(|trade| trade.time_ms).collect();
    let changed: Vec<i64> = (changed_at_open.then_some(open).into_iter())
        .chain(changes.iter().map(|change| change.time_ms))
        .collect();
    let mut entries = trades;
    entries.extend(changes);
    // Stable: prints stay ahead of depth, each in its own order.
    entries.sort_by_key(|event| event.time_ms);
    entries.truncate(cap);
    for event in &mut entries {
        let other = match event.kind {
            BarEventKind::Trade { .. } => &changed,
            BarEventKind::Depth { .. } => &traded,
        };
        event.tied = other.binary_search(&event.time_ms).is_ok();
    }
    BarEvents {
        entries,
        truncated,
        through_ms,
    }
}

/// The first prints of `time` in `prices`, one past `cap` at most.
fn trades(
    read: &dyn FlowRead,
    time: &Range<i64>,
    prices: &RangeInclusive<Decimal>,
    cap: usize,
) -> Vec<BarEvent> {
    let mut trades = Vec::new();
    read_all(
        time.start,
        time.end,
        |window, visit| read.prints(window, visit),
        &mut |print: &Aggression| {
            if !prices.contains(&print.price) {
                return ControlFlow::Continue(());
            }
            trades.push(BarEvent {
                time_ms: print.timestamp_ms,
                price: print.price,
                tied: false,
                kind: BarEventKind::Trade {
                    id: print.agg_id,
                    quantity: print.quantity,
                    side: print.side,
                },
            });
            if trades.len() > cap {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    );
    trades
}

/// The first depth changes of `time` after `open`, one past `cap` at most,
/// and whether the span's book changed at `open` itself.
fn changes(
    read: &dyn FlowRead,
    open: i64,
    time: &Range<i64>,
    span: &Span,
    cap: usize,
) -> (Vec<BarEvent>, bool) {
    let mut first = First::new(cap);
    let mut changed_at_open = false;
    let listed = |at: i64| at > open && time.contains(&at);
    // Each bucket whose last run ended: a change of its own only if no run
    // takes over at that instant.
    let mut ended: BTreeMap<Bucket, Ended> = BTreeMap::new();
    // A run that ended at the window's first instant is read from just
    // before it. One bucket's runs never overlap, so they are visited in the
    // book's order.
    read_all(
        time.start.saturating_sub(1),
        time.end,
        |window, visit| read.resting(window, visit),
        &mut |run: &LiquidityRun| {
            if !span.holds(run.price_bucket) {
                return ControlFlow::Continue(());
            }
            changed_at_open |= run.start_ms == open || run.end_ms == Some(open);
            let bucket = (run.side == RestingSide::Ask, run.price_bucket);
            let before = ended.remove(&bucket);
            let same = before
                .as_ref()
                .is_some_and(|before| before.at == run.start_ms && before.quantity == run.quantity);
            if let Some(before) = before.filter(|before| run.start_ms > before.at) {
                first.push(before.at, bucket, before.total());
            }
            if listed(run.start_ms) && !same {
                first.push(run.start_ms, bucket, Some(run.quantity));
            }
            if let Some(at) = run.end_ms.filter(|at| listed(*at)) {
                let (left_view, quantity) = (run.left_view, run.quantity);
                let before = Ended {
                    at,
                    left_view,
                    quantity,
                };
                ended.insert(bucket, before);
            }
            ControlFlow::Continue(())
        },
    );
    for (bucket, before) in ended {
        first.push(before.at, bucket, before.total());
    }
    (first.into_events(), changed_at_open)
}

/// The end of a bucket's run.
struct Ended {
    at: i64,
    left_view: bool,
    quantity: Decimal,
}

impl Ended {
    /// The bucket's total once the run ended and none took over.
    fn total(&self) -> Option<Decimal> {
        (!self.left_view).then_some(Decimal::ZERO)
    }
}

/// A bucket's side, bids first, and lower edge.
type Bucket = (bool, Decimal);

/// The first depth changes by time, side and price, one past the cap, held in
/// at most twice that however many the bar has: runs come by their end, so
/// the first change may be the last one visited.
struct First {
    keep: usize,
    /// The instant, the bucket, the order of arrival here and the new total.
    changes: Vec<(i64, Bucket, usize, Option<Decimal>)>,
    pushed: usize,
}

impl First {
    fn new(cap: usize) -> Self {
        Self {
            keep: cap.saturating_add(1),
            changes: Vec::new(),
            pushed: 0,
        }
    }

    fn push(&mut self, time_ms: i64, bucket: Bucket, total: Option<Decimal>) {
        self.changes.push((time_ms, bucket, self.pushed, total));
        self.pushed += 1;
        if self.changes.len() >= self.keep.saturating_mul(2) {
            (self.changes)
                .select_nth_unstable_by_key(self.keep, |change| (change.0, change.1, change.2));
            self.changes.truncate(self.keep);
        }
    }

    fn into_events(mut self) -> Vec<BarEvent> {
        (self.changes).sort_unstable_by_key(|change| (change.0, change.1, change.2));
        self.changes.truncate(self.keep);
        (self.changes.into_iter())
            .map(|(time_ms, (ask, price), _, total)| BarEvent {
                time_ms,
                price,
                tied: false,
                kind: BarEventKind::Depth {
                    side: if ask {
                        RestingSide::Ask
                    } else {
                        RestingSide::Bid
                    },
                    total,
                },
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
