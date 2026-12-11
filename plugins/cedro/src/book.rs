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
    orders: u64,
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
    published_bids: BTreeMap<Decimal, Decimal>,
    published_asks: BTreeMap<Decimal, Decimal>,
    /// Consecutive post-snapshot mutations that left the book crossed or locked.
    crossed_streak: u32,
}

/// Mutations a crossed or locked book may last before the local image is
/// treated as drifted and rebuilt from a fresh `SAB` snapshot. Cedro sends one
/// line per level, so a trade can lock the book for a line or two (the new
/// bid lands before the consumed ask leaves); a cross that outlives this many
/// lines is no longer that.
pub const CROSSED_RESYNC_AFTER: u32 = 64;

impl OrderBookState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_snapshot_complete(&self) -> bool {
        self.snapshot_complete
    }

    /// True once the book has stayed crossed or locked for
    /// [`CROSSED_RESYNC_AFTER`] mutations: the caller should resubscribe.
    pub fn needs_resync(&self) -> bool {
        self.crossed_streak >= CROSSED_RESYNC_AFTER
    }

    /// Apply `Z:<sym>:A:...` (insert at position, shifting existing entries at `>= pos` down).
    pub fn apply_add(&mut self, entry: &RawBookEntry) -> Option<BookOutput> {
        let side_vec = self.side_mut(entry.side);
        let level = PositionalLevel {
            price: entry.price,
            qty: entry.qty,
            orders: entry.orders,
        };
        if entry.position <= side_vec.len() {
            side_vec.insert(entry.position, level);
        } else {
            side_vec.push(level);
        }
        self.maybe_emit_delta()
    }

    /// Apply `Z:<sym>:U:...` (update level at position in place).
    pub fn apply_update(&mut self, entry: &RawBookEntry) -> Option<BookOutput> {
        let side_vec = self.side_mut(entry.side);
        let level = PositionalLevel {
            price: entry.price,
            qty: entry.qty,
            orders: entry.orders,
        };
        if entry.position < side_vec.len() {
            side_vec[entry.position] = level;
        } else {
            side_vec.push(level);
        }
        self.maybe_emit_delta()
    }

    /// Apply `Z:<sym>:D:...` (type 1 single, type 2 better-or-equal, type 3 clear entire book).
    pub fn apply_delete(&mut self, kind: &BookDeleteKind) -> Option<BookOutput> {
        match kind {
            BookDeleteKind::Single { side, position } => {
                let side_vec = self.side_mut(*side);
                if *position < side_vec.len() {
                    side_vec.remove(*position);
                }
            }
            BookDeleteKind::BetterOrEqual { side, position } => {
                let side_vec = self.side_mut(*side);
                let remove_count = position.saturating_add(1).min(side_vec.len());
                side_vec.drain(0..remove_count);
            }
            BookDeleteKind::ClearAll => {
                self.bids.clear();
                self.asks.clear();
            }
        }
        self.maybe_emit_delta()
    }

    /// Apply `Z:<sym>:E` (end of initial book snapshot).
    pub fn apply_snapshot_end(&mut self) -> BookOutput {
        self.snapshot_complete = true;
        let agg_bids = aggregate_levels(&self.bids);
        let agg_asks = aggregate_levels(&self.asks);

        let bids: Vec<PluginBookLevelWire> = agg_bids
            .iter()
            .rev()
            .map(|(p, q)| PluginBookLevelWire {
                price: p.normalize(),
                quantity: q.normalize(),
            })
            .collect();
        let asks: Vec<PluginBookLevelWire> = agg_asks
            .iter()
            .map(|(p, q)| PluginBookLevelWire {
                price: p.normalize(),
                quantity: q.normalize(),
            })
            .collect();

        self.published_bids = agg_bids;
        self.published_asks = agg_asks;

        BookOutput::Snapshot { bids, asks }
    }

    fn side_mut(&mut self, side: BookSide) -> &mut Vec<PositionalLevel> {
        match side {
            BookSide::Bid => &mut self.bids,
            BookSide::Ask => &mut self.asks,
        }
    }

    fn maybe_emit_delta(&mut self) -> Option<BookOutput> {
        if !self.snapshot_complete {
            return None;
        }
        let next_bids = aggregate_levels(&self.bids);
        let next_asks = aggregate_levels(&self.asks);

        // A crossed or locked image is never published as live liquidity: the
        // change is held back and goes out as part of the next uncrossed diff.
        if is_crossed(&next_bids, &next_asks) {
            self.crossed_streak = self.crossed_streak.saturating_add(1);
            return None;
        }
        self.crossed_streak = 0;

        let bid_deltas = diff_levels(&self.published_bids, &next_bids, true);
        let ask_deltas = diff_levels(&self.published_asks, &next_asks, false);

        self.published_bids = next_bids;
        self.published_asks = next_asks;

        if bid_deltas.is_empty() && ask_deltas.is_empty() {
            return None;
        }

        Some(BookOutput::Delta {
            bids: bid_deltas,
            asks: ask_deltas,
        })
    }
}

fn is_crossed(bids: &BTreeMap<Decimal, Decimal>, asks: &BTreeMap<Decimal, Decimal>) -> bool {
    match (bids.last_key_value(), asks.first_key_value()) {
        (Some((best_bid, _)), Some((best_ask, _))) => best_bid >= best_ask,
        _ => false,
    }
}

fn aggregate_levels(levels: &[PositionalLevel]) -> BTreeMap<Decimal, Decimal> {
    let mut map: BTreeMap<Decimal, Decimal> = BTreeMap::new();
    for lvl in levels {
        if lvl.qty <= Decimal::ZERO {
            continue;
        }
        map.entry(lvl.price)
            .and_modify(|q| *q = q.saturating_add(lvl.qty))
            .or_insert(lvl.qty);
    }
    map
}

fn diff_levels(
    prev: &BTreeMap<Decimal, Decimal>,
    next: &BTreeMap<Decimal, Decimal>,
    descending: bool,
) -> Vec<PluginBookLevelWire> {
    let mut changed: BTreeMap<Decimal, Decimal> = BTreeMap::new();

    for (price, prev_qty) in prev {
        match next.get(price) {
            None => {
                changed.insert(*price, Decimal::ZERO);
            }
            Some(next_qty) if next_qty != prev_qty => {
                changed.insert(*price, *next_qty);
            }
            Some(_) => {}
        }
    }
    for (price, next_qty) in next {
        if !prev.contains_key(price) {
            changed.insert(*price, *next_qty);
        }
    }

    if descending {
        changed
            .iter()
            .rev()
            .map(|(p, q)| PluginBookLevelWire {
                price: p.normalize(),
                quantity: q.normalize(),
            })
            .collect()
    } else {
        changed
            .iter()
            .map(|(p, q)| PluginBookLevelWire {
                price: p.normalize(),
                quantity: q.normalize(),
            })
            .collect()
    }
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
            BookOutput::Snapshot {
                bids: vec![lvl(131845, 20), lvl(131840, 35)],
                asks: vec![lvl(131850, 15), lvl(131855, 50)],
            }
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
        assert!(!book.needs_resync());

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
    fn a_lasting_cross_asks_for_a_resync() {
        let mut book = OrderBookState::new();
        book.apply_add(&entry(BookSide::Bid, 0, 100, 1));
        book.apply_add(&entry(BookSide::Ask, 0, 101, 1));
        book.apply_snapshot_end();

        book.apply_add(&entry(BookSide::Bid, 0, 102, 1));
        assert!(!book.needs_resync());
        for _ in 1..CROSSED_RESYNC_AFTER {
            assert_eq!(book.apply_update(&entry(BookSide::Bid, 0, 102, 2)), None);
        }
        assert!(book.needs_resync());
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
