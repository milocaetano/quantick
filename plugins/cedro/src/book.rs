//! Pure, deterministic Cedro `SAB` positional L2 book -> Quantick `book_snapshot` / `book_delta`.
//!
//! Maintains position-indexed bid (`A`) and ask (`V`) tables and computes exact price-level diffs
//! so price removals always emit quantity `0`.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::protocol::{BookDeleteKind, BookSide, RawBookEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
struct PositionalLevel {
    price: Decimal,
    qty: Decimal,
}

/// Wire order-book price level (`quantity == 0` removes a level in a delta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginBookLevelWire {
    pub price: Decimal,
    pub quantity: Decimal,
}

/// Output emitted by `OrderBookState` after processing a Cedro `Z:` message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookOutput {
    /// Emitted once on `Z:<sym>:E`. Bids sorted descending, asks sorted ascending.
    Snapshot {
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    /// Emitted on post-snapshot `A`/`U`/`D` mutations. Removed price levels emit quantity `0`.
    Delta {
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
}

/// Per-symbol aggregated L2 order book driven by Cedro `SAB` (`Z:`) messages.
#[derive(Debug, Clone, Default)]
pub struct OrderBookState {
    bids: Vec<PositionalLevel>,
    asks: Vec<PositionalLevel>,
    snapshot_complete: bool,
    bid_totals: BTreeMap<Decimal, Decimal>,
    ask_totals: BTreeMap<Decimal, Decimal>,
    /// Prices changed since the last output, with the total each had before.
    dirty_bids: BTreeMap<Decimal, Decimal>,
    dirty_asks: BTreeMap<Decimal, Decimal>,
    /// The snapshot ended crossed (an auction): it goes out whole once the
    /// book uncrosses, instead of a delta.
    snapshot_pending: bool,
}

impl OrderBookState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_snapshot_complete(&self) -> bool {
        self.snapshot_complete
    }

    /// Apply an `A` message (insert at position, shifting existing entries at `>= pos` down).
    pub fn apply_add(&mut self, entry: &RawBookEntry) -> Option<BookOutput> {
        self.insert(entry.side, entry.position, level_of(entry));
        self.maybe_emit_delta()
    }

    /// Apply a `Z:<sym>:U:...` message (update level at position in place).
    pub fn apply_update(&mut self, entry: &RawBookEntry) -> Option<BookOutput> {
        self.remove(entry.side, entry.position);
        self.insert(entry.side, entry.position, level_of(entry));
        self.maybe_emit_delta()
    }

    /// Apply a `B:<sym>:U:<new>:<old>:...` message (the order leaves `old`, enters `new`).
    pub fn apply_move(&mut self, old_position: usize, entry: &RawBookEntry) -> Option<BookOutput> {
        self.remove(entry.side, old_position);
        self.insert(entry.side, entry.position, level_of(entry));
        self.maybe_emit_delta()
    }

    /// Apply a `D` message (type 1 single, type 2 better-or-equal, type 3 clear entire book).
    pub fn apply_delete(&mut self, kind: &BookDeleteKind) -> Option<BookOutput> {
        match kind {
            BookDeleteKind::Single { side, position } => self.remove(*side, *position),
            BookDeleteKind::BetterOrEqual { side, position } => {
                let (levels, totals, dirty) = self.side_mut(*side);
                let count = position.saturating_add(1).min(levels.len());
                for level in levels.drain(0..count) {
                    adjust(totals, dirty, level.price, -level.qty.max(Decimal::ZERO));
                }
            }
            BookDeleteKind::ClearAll => {
                for side in [BookSide::Bid, BookSide::Ask] {
                    let (levels, totals, dirty) = self.side_mut(side);
                    levels.clear();
                    for (price, qty) in std::mem::take(totals) {
                        dirty.entry(price).or_insert(qty);
                    }
                }
            }
        }
        self.maybe_emit_delta()
    }

    /// Apply the `E` message that ends the initial book snapshot.
    ///
    /// A crossed snapshot (B3 auctions cross the book for minutes) is held and
    /// published whole by the first mutation that uncrosses it.
    pub fn apply_snapshot_end(&mut self) -> Option<BookOutput> {
        self.snapshot_complete = true;
        self.snapshot_pending = true;
        self.maybe_emit_delta()
    }

    fn snapshot(&mut self) -> BookOutput {
        self.dirty_bids.clear();
        self.dirty_asks.clear();
        let bids = self.bid_totals.iter().rev().map(wire).collect();
        let asks = self.ask_totals.iter().map(wire).collect();
        BookOutput::Snapshot { bids, asks }
    }

    fn side_mut(&mut self, side: BookSide) -> SideMut<'_> {
        match side {
            BookSide::Bid => (&mut self.bids, &mut self.bid_totals, &mut self.dirty_bids),
            BookSide::Ask => (&mut self.asks, &mut self.ask_totals, &mut self.dirty_asks),
        }
    }

    fn insert(&mut self, side: BookSide, position: usize, level: PositionalLevel) {
        let (levels, totals, dirty) = self.side_mut(side);
        adjust(totals, dirty, level.price, level.qty.max(Decimal::ZERO));
        levels.insert(position.min(levels.len()), level);
    }

    fn remove(&mut self, side: BookSide, position: usize) {
        let (levels, totals, dirty) = self.side_mut(side);
        if position < levels.len() {
            let level = levels.remove(position);
            adjust(totals, dirty, level.price, -level.qty.max(Decimal::ZERO));
        }
    }

    fn maybe_emit_delta(&mut self) -> Option<BookOutput> {
        if !self.snapshot_complete {
            return None;
        }
        // A crossed or locked image is never published as live liquidity: the
        // changed prices stay dirty and go out with the next uncrossed diff.
        if is_crossed(&self.bid_totals, &self.ask_totals) {
            return None;
        }
        if self.snapshot_pending {
            self.snapshot_pending = false;
            return Some(self.snapshot());
        }
        let bids = drain_changes(&self.bid_totals, &mut self.dirty_bids);
        let asks = drain_changes(&self.ask_totals, &mut self.dirty_asks);
        if bids.is_empty() && asks.is_empty() {
            return None;
        }
        Some(BookOutput::Delta {
            bids: bids.into_iter().rev().collect(),
            asks,
        })
    }
}

type SideMut<'a> = (
    &'a mut Vec<PositionalLevel>,
    &'a mut BTreeMap<Decimal, Decimal>,
    &'a mut BTreeMap<Decimal, Decimal>,
);

fn level_of(entry: &RawBookEntry) -> PositionalLevel {
    PositionalLevel {
        price: entry.price,
        qty: entry.qty,
    }
}

fn adjust(
    totals: &mut BTreeMap<Decimal, Decimal>,
    dirty: &mut BTreeMap<Decimal, Decimal>,
    price: Decimal,
    change: Decimal,
) {
    let before = totals.get(&price).copied().unwrap_or(Decimal::ZERO);
    dirty.entry(price).or_insert(before);
    let after = before.saturating_add(change);
    if after > Decimal::ZERO {
        totals.insert(price, after);
    } else {
        totals.remove(&price);
    }
}

fn wire((price, qty): (&Decimal, &Decimal)) -> PluginBookLevelWire {
    PluginBookLevelWire {
        price: price.normalize(),
        quantity: qty.normalize(),
    }
}

fn is_crossed(bids: &BTreeMap<Decimal, Decimal>, asks: &BTreeMap<Decimal, Decimal>) -> bool {
    match (bids.last_key_value(), asks.first_key_value()) {
        (Some((best_bid, _)), Some((best_ask, _))) => best_bid >= best_ask,
        _ => false,
    }
}

/// Dirty prices whose total really changed, ascending.
fn drain_changes(
    totals: &BTreeMap<Decimal, Decimal>,
    dirty: &mut BTreeMap<Decimal, Decimal>,
) -> Vec<PluginBookLevelWire> {
    std::mem::take(dirty)
        .into_iter()
        .filter_map(|(price, before)| {
            let now = totals.get(&price).copied().unwrap_or(Decimal::ZERO);
            (now != before).then(|| wire((&price, &now)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(side: BookSide, position: usize, price: i64, qty: i64) -> RawBookEntry {
        RawBookEntry {
            symbol: "WINFUT".into(),
            position,
            side,
            price: Decimal::from(price),
            qty: Decimal::from(qty),
            orders: 1,
            timestamp: "15040900".into(),
        }
    }

    fn lvl(price: i64, qty: i64) -> PluginBookLevelWire {
        PluginBookLevelWire {
            price: Decimal::from(price),
            quantity: Decimal::from(qty),
        }
    }

    #[test]
    fn builds_snapshot_and_emits_deltas_for_add_update_and_delete() {
        let mut book = OrderBookState::new();

        // Snapshot accumulation emits nothing until Z:<sym>:E.
        assert!(
            book.apply_add(&entry(BookSide::Bid, 0, 131845, 20))
                .is_none()
        );
        assert!(
            book.apply_add(&entry(BookSide::Bid, 1, 131840, 35))
                .is_none()
        );
        assert!(
            book.apply_add(&entry(BookSide::Ask, 0, 131850, 15))
                .is_none()
        );
        assert!(
            book.apply_add(&entry(BookSide::Ask, 1, 131855, 50))
                .is_none()
        );

        let snap = book.apply_snapshot_end();
        assert_eq!(
            snap,
            Some(BookOutput::Snapshot {
                bids: vec![lvl(131845, 20), lvl(131840, 35)],
                asks: vec![lvl(131850, 15), lvl(131855, 50)],
            })
        );

        // Update best bid qty.
        let delta_u = book.apply_update(&entry(BookSide::Bid, 0, 131845, 30));
        assert_eq!(
            delta_u,
            Some(BookOutput::Delta {
                bids: vec![lvl(131845, 30)],
                asks: vec![],
            })
        );

        // Delete type 1: remove best ask -> emits qty 0.
        let delta_d1 = book.apply_delete(&BookDeleteKind::Single {
            side: BookSide::Ask,
            position: 0,
        });
        assert_eq!(
            delta_d1,
            Some(BookOutput::Delta {
                bids: vec![],
                asks: vec![lvl(131850, 0)],
            })
        );

        // Delete type 2: delete better-or-equal position 1 on bids (removes both 0 and 1).
        let delta_d2 = book.apply_delete(&BookDeleteKind::BetterOrEqual {
            side: BookSide::Bid,
            position: 1,
        });
        assert_eq!(
            delta_d2,
            Some(BookOutput::Delta {
                bids: vec![lvl(131845, 0), lvl(131840, 0)],
                asks: vec![],
            })
        );

        // Delete type 3: clear remaining ask level.
        let delta_d3 = book.apply_delete(&BookDeleteKind::ClearAll);
        assert_eq!(
            delta_d3,
            Some(BookOutput::Delta {
                bids: vec![],
                asks: vec![lvl(131855, 0)],
            })
        );
    }

    #[test]
    fn a_transient_lock_is_held_back_and_published_as_one_uncrossed_diff() {
        let mut book = OrderBookState::new();
        book.apply_add(&entry(BookSide::Bid, 0, 166850, 10));
        book.apply_add(&entry(BookSide::Ask, 0, 166855, 7));
        book.apply_add(&entry(BookSide::Ask, 1, 166860, 4));
        book.apply_snapshot_end();

        // The new bid lands on the ask price before the consumed ask leaves.
        assert_eq!(book.apply_add(&entry(BookSide::Bid, 0, 166855, 3)), None);

        let out = book.apply_delete(&BookDeleteKind::Single {
            side: BookSide::Ask,
            position: 0,
        });
        assert_eq!(
            out,
            Some(BookOutput::Delta {
                bids: vec![lvl(166855, 3)],
                asks: vec![lvl(166855, 0)],
            })
        );
    }

    #[test]
    fn a_crossed_snapshot_is_held_until_the_book_uncrosses() {
        let mut book = OrderBookState::new();
        book.apply_add(&entry(BookSide::Bid, 0, 102, 1));
        book.apply_add(&entry(BookSide::Ask, 0, 101, 1));
        assert_eq!(book.apply_snapshot_end(), None);
        assert_eq!(
            book.apply_add(&entry(BookSide::Ask, 0, 101, 2)),
            None,
            "still crossed"
        );

        // The auction uncrosses: both crossed asks leave at once (D type 2).
        let out = book.apply_delete(&BookDeleteKind::BetterOrEqual {
            side: BookSide::Ask,
            position: 1,
        });
        assert!(
            matches!(out, Some(BookOutput::Snapshot { .. })),
            "expected the held snapshot, got {out:?}"
        );
    }

    #[test]
    fn handles_out_of_bounds_positions_without_panicking() {
        let mut book = OrderBookState::new();
        book.apply_snapshot_end();
        assert!(
            book.apply_delete(&BookDeleteKind::Single {
                side: BookSide::Bid,
                position: 99,
            })
            .is_none()
        );
        assert!(
            book.apply_delete(&BookDeleteKind::BetterOrEqual {
                side: BookSide::Ask,
                position: 99,
            })
            .is_none()
        );
    }
}
