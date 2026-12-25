//! Pure, deterministic Cedro `SAB` positional L2 book -> Quantick `book_snapshot` / `book_delta`.
//!
//! Maintains position-indexed bid (`A`) and ask (`V`) tables and computes exact price-level diffs
//! so price removals always emit quantity `0`.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::book_clock::BookClock;
use crate::book_hold::CrossHold;
use crate::protocol::{BookDeleteKind, BookSide, RawBookEntry};

/// One order (`BQT`) or price level (`SAB`) at its queue position. An order
/// without a limit price holds its position but no price level.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PositionalLevel {
    price: Option<Decimal>,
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
    /// The price levels last sent to the host, nearest
    /// [`PUBLISHED_LEVELS_PER_SIDE`] a side.
    published_bids: BTreeMap<Decimal, Decimal>,
    published_asks: BTreeMap<Decimal, Decimal>,
    /// Mutations only accumulate; the caller publishes with
    /// [`OrderBookState::take_output`] on its own cadence.
    deferred: bool,
    /// A line was lost: later positions may land on the wrong orders, so
    /// only a fresh snapshot makes the image trustworthy again.
    unreadable: bool,
}

/// Safety bound on the price levels a side the host receives, nearest the
/// touch. WIN's book runs to about 750 levels a side, so the whole depth Cedro
/// sells reaches the host; only a book past this bound is cut.
pub const PUBLISHED_LEVELS_PER_SIDE: usize = 1000;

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
        self.emit()
    }

    /// Apply a `Z:<sym>:U:...` message (update level at position in place).
    pub fn apply_update(&mut self, entry: &RawBookEntry) -> Option<BookOutput> {
        self.remove(entry.side, entry.position);
        self.insert(entry.side, entry.position, level_of(entry));
        self.emit()
    }

    /// Apply a `B:<sym>:U:<new>:<old>:...` message (the order leaves `old`, enters `new`).
    pub fn apply_move(&mut self, old_position: usize, entry: &RawBookEntry) -> Option<BookOutput> {
        self.remove(entry.side, old_position);
        self.insert(entry.side, entry.position, level_of(entry));
        self.emit()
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
        self.emit()
    }

    /// Apply the `E` message that ends the initial book snapshot.
    ///
    /// A crossed snapshot (B3 auctions cross the book for minutes) is held and
    /// published whole by the first mutation that uncrosses it.
    pub fn apply_snapshot_end(&mut self) -> Option<BookOutput> {
        self.snapshot_complete = true;
        self.snapshot_pending = true;
        self.emit()
    }

    /// Stop publishing from each mutation: changes accumulate until
    /// [`OrderBookState::take_output`]. Cedro sends thousands of book lines a
    /// second; one diff per flush carries the same net book at a fraction of
    /// the messages.
    pub fn defer_output(&mut self) {
        self.deferred = true;
    }

    /// The net change since the last output, under the same rules as an
    /// immediate one: a crossed book is held, a pending snapshot goes first.
    pub fn take_output(&mut self) -> Option<BookOutput> {
        self.maybe_emit_delta()
    }

    /// The next output is the snapshot image (not yet published).
    pub fn snapshot_waiting(&self) -> bool {
        self.snapshot_complete && self.snapshot_pending
    }

    /// The price grid the book's levels sit on: the greatest common divisor
    /// of the gaps between them. Needs [`MIN_GRID_LEVELS`] prices, so a thin
    /// book that happens to skip ticks is not read as a coarser grid.
    pub fn price_grid(&self) -> Option<Decimal> {
        let prices: Vec<Decimal> = self
            .bid_totals
            .keys()
            .chain(self.ask_totals.keys())
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        if prices.len() < MIN_GRID_LEVELS {
            return None;
        }
        let grid = prices
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .fold(Decimal::ZERO, gcd);
        (grid > Decimal::ZERO).then(|| grid.normalize())
    }

    /// A book line could not be read; see [`OrderBookState::is_unreadable`].
    pub fn mark_unreadable(&mut self) {
        self.unreadable = true;
    }

    /// A line was lost since this book was created: its positions are
    /// unreliable until it is replaced by a fresh snapshot.
    pub fn is_unreadable(&self) -> bool {
        self.unreadable
    }

    /// The best bid and best ask of the aggregated book, published or not.
    pub fn best_bid_ask(&self) -> (Option<Decimal>, Option<Decimal>) {
        (
            self.bid_totals.last_key_value().map(|(price, _)| *price),
            self.ask_totals.first_key_value().map(|(price, _)| *price),
        )
    }

    /// The best bid reaches the best ask: nothing goes out until it does not.
    pub fn is_crossed(&self) -> bool {
        is_crossed(&self.bid_totals, &self.ask_totals)
    }

    fn emit(&mut self) -> Option<BookOutput> {
        if self.deferred {
            return None;
        }
        self.maybe_emit_delta()
    }

    fn snapshot(&mut self) -> BookOutput {
        self.dirty_bids.clear();
        self.dirty_asks.clear();
        self.published_bids = nearest_bids(&self.bid_totals);
        self.published_asks = nearest_asks(&self.ask_totals);
        let bids = self.published_bids.iter().rev().map(wire).collect();
        let asks = self.published_asks.iter().map(wire).collect();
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
        if self.dirty_bids.is_empty() && self.dirty_asks.is_empty() {
            return None;
        }
        self.dirty_bids.clear();
        self.dirty_asks.clear();
        let next_bids = nearest_bids(&self.bid_totals);
        let next_asks = nearest_asks(&self.ask_totals);
        let bids = diff_levels(&self.published_bids, &next_bids);
        let asks = diff_levels(&self.published_asks, &next_asks);
        self.published_bids = next_bids;
        self.published_asks = next_asks;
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

/// Move one order's quantity in or out of its price level; an unpriced order
/// has none.
fn adjust(
    totals: &mut BTreeMap<Decimal, Decimal>,
    dirty: &mut BTreeMap<Decimal, Decimal>,
    price: Option<Decimal>,
    change: Decimal,
) {
    let Some(price) = price else {
        return;
    };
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

/// Prices a book needs before [`OrderBookState::price_grid`] reads a grid off it.
const MIN_GRID_LEVELS: usize = 20;

fn gcd(a: Decimal, b: Decimal) -> Decimal {
    let (mut a, mut b) = (a.abs(), b.abs());
    while !b.is_zero() {
        (a, b) = (b, a % b);
    }
    a
}

fn nearest_bids(totals: &BTreeMap<Decimal, Decimal>) -> BTreeMap<Decimal, Decimal> {
    (totals.iter().rev().take(PUBLISHED_LEVELS_PER_SIDE))
        .map(|(price, qty)| (*price, *qty))
        .collect()
}

fn nearest_asks(totals: &BTreeMap<Decimal, Decimal>) -> BTreeMap<Decimal, Decimal> {
    (totals.iter().take(PUBLISHED_LEVELS_PER_SIDE))
        .map(|(price, qty)| (*price, *qty))
        .collect()
}

/// Levels that differ between two published images, ascending: a level that
/// left (filled, cancelled or pushed past the published depth) goes out at 0.
fn diff_levels(
    before: &BTreeMap<Decimal, Decimal>,
    after: &BTreeMap<Decimal, Decimal>,
) -> Vec<PluginBookLevelWire> {
    let mut changed: BTreeMap<Decimal, Decimal> = BTreeMap::new();
    for price in before.keys() {
        if !after.contains_key(price) {
            changed.insert(*price, Decimal::ZERO);
        }
    }
    for (price, qty) in after {
        if before.get(price) != Some(qty) {
            changed.insert(*price, *qty);
        }
    }
    changed.iter().map(wire).collect()
}

/// One symbol's book and everything the bridge tracks beside it, so an
/// unsubscribe or a reconnect resets it in one place.
#[derive(Debug, Default)]
pub struct SymbolBook {
    /// The book; `None` until subscribed (or a line arrives) and after an unsubscribe.
    pub book: Option<OrderBookState>,
    /// Changed since the last flush: the stamp from the moment the window's
    /// first change arrived. Survives an unsubscribe and a reconnect.
    pub dirty_since_ms: Option<i64>,
    /// The tape's clock the book is stamped on. Never reset: stamps never rewind.
    pub clock: BookClock,
    /// The last book message's sequence number. Survives a reconnect.
    seq: u64,
    /// How long the book has been held crossed, and when it may resync.
    pub hold: Option<CrossHold>,
    /// Being resubscribed: its lines are dropped until the `GTC` sent after
    /// `UBQ` answers, so no line of the old subscription lands in the fresh image.
    pub barrier: bool,
    /// Its resync was announced to the host; cleared by the fresh image.
    /// Survives a reconnect.
    pub resync_announced: bool,
}

impl SymbolBook {
    pub fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.saturating_add(1);
        self.seq
    }

    /// The Cedro session dropped: an existing book starts empty, and no hold
    /// or barrier outlives the stream it watched.
    pub fn reset_on_reconnect(&mut self) {
        if let Some(book) = self.book.as_mut() {
            *book = OrderBookState::new();
        }
        self.hold = None;
        self.barrier = false;
    }

    /// The host dropped the book; the clock and a pending dirty stamp stay.
    pub fn clear_on_unsubscribe(&mut self) {
        self.book = None;
        self.seq = 0;
        self.hold = None;
        self.barrier = false;
        self.resync_announced = false;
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
            price: Some(Decimal::from(price)),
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

    /// Apply raw Cedro `BQT` lines the way the bridge does.
    fn feed(book: &mut OrderBookState, lines: &[&str]) -> Option<BookOutput> {
        use crate::protocol::{CedroMessage, parse_line};
        let mut last = None;
        for line in lines {
            last = match parse_line(line) {
                CedroMessage::BookAdd(entry) => book.apply_add(&entry),
                CedroMessage::BookMove {
                    old_position,
                    entry,
                } => book.apply_move(old_position, &entry),
                CedroMessage::BookDelete { kind, .. } => book.apply_delete(&kind),
                CedroMessage::BookSnapshotEnd { .. } => book.apply_snapshot_end(),
                other => panic!("not a book line: {line} -> {other:?}"),
            };
        }
        last
    }

    #[test]
    fn an_unpriced_order_keeps_later_positions_on_the_right_orders() {
        let mut book = OrderBookState::new();
        let snap = feed(
            &mut book,
            &[
                "B:WINZ26:A:0:A:165865:2:3:11041005:1:L",
                "B:WINZ26:A:0:V:165870:4:3:11041005:2:L",
                "B:WINZ26:A:1:V:165875:6:3:11041005:3:L",
                "B:WINZ26:E",
            ],
        );
        assert!(matches!(snap, Some(BookOutput::Snapshot { .. })));

        // A market sell queues ahead of every ask with no limit price. It is
        // no price level, but it holds position 0.
        assert_eq!(feed(&mut book, &["B:WINZ26:A:0:V::1:3:11041006:4:M"]), None);
        // It fills and leaves; then the 165,870 ask is cancelled. Had the
        // market order's line been dropped, `D:1:V:0` would take 165,870 and
        // `D:1:V:1` would take 165,875, leaving a ghost at 165,870.
        assert_eq!(feed(&mut book, &["B:WINZ26:D:1:V:0"]), None);
        assert_eq!(
            feed(&mut book, &["B:WINZ26:D:1:V:0"]),
            Some(BookOutput::Delta {
                bids: vec![],
                asks: vec![lvl(165870, 0)],
            })
        );
        // Buyers lift the offer; the bid moves up to 165,875 (`U` new:old).
        book.defer_output();
        feed(
            &mut book,
            &[
                "B:WINZ26:D:2:V:0",
                "B:WINZ26:A:0:V:165880:3:3:11041007:5:L",
                "B:WINZ26:U:0:0:A:165875:2:3:11041007:1:L",
            ],
        );
        assert_eq!(
            book.take_output(),
            Some(BookOutput::Delta {
                bids: vec![lvl(165875, 2), lvl(165865, 0)],
                asks: vec![lvl(165875, 0), lvl(165880, 3)],
            })
        );
        assert!(!book.is_crossed());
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
    fn a_deferred_book_publishes_many_lines_as_one_diff() {
        let mut book = OrderBookState::new();
        book.defer_output();
        assert_eq!(book.apply_add(&entry(BookSide::Bid, 0, 100, 5)), None);
        assert_eq!(book.apply_add(&entry(BookSide::Ask, 0, 105, 3)), None);
        assert_eq!(book.apply_snapshot_end(), None);
        assert_eq!(
            book.take_output(),
            Some(BookOutput::Snapshot {
                bids: vec![lvl(100, 5)],
                asks: vec![lvl(105, 3)],
            })
        );
        assert_eq!(book.apply_add(&entry(BookSide::Bid, 0, 101, 1)), None);
        assert_eq!(book.apply_update(&entry(BookSide::Bid, 0, 101, 4)), None);
        assert_eq!(book.apply_add(&entry(BookSide::Ask, 0, 104, 2)), None);
        assert_eq!(
            book.take_output(),
            Some(BookOutput::Delta {
                bids: vec![lvl(101, 4)],
                asks: vec![lvl(104, 2)],
            })
        );
        assert_eq!(book.take_output(), None);
    }

    #[test]
    fn the_price_grid_is_read_off_a_deep_book_only() {
        let mut book = OrderBookState::new();
        for i in 0..9 {
            book.apply_add(&entry(BookSide::Bid, i, 1000 - (i as i64) * 10, 1));
            book.apply_add(&entry(BookSide::Ask, i, 1005 + (i as i64) * 15, 1));
        }
        assert_eq!(book.price_grid(), None);
        for i in 9..12 {
            book.apply_add(&entry(BookSide::Bid, i, 1000 - (i as i64) * 10, 1));
        }
        assert_eq!(book.price_grid(), Some(Decimal::from(5)));
    }

    #[test]
    fn a_750_level_book_is_published_whole() {
        let mut book = OrderBookState::new();
        for i in 0..750i64 {
            book.apply_add(&entry(BookSide::Bid, i as usize, 10000 - i * 5, 1));
            book.apply_add(&entry(BookSide::Ask, i as usize, 10005 + i * 5, 1));
        }
        let Some(BookOutput::Snapshot { bids, asks }) = book.apply_snapshot_end() else {
            panic!("expected a snapshot");
        };
        assert_eq!(bids.len(), 750);
        assert_eq!(asks.len(), 750);
    }

    #[test]
    fn only_the_nearest_levels_are_published() {
        let mut book = OrderBookState::new();
        let deep = PUBLISHED_LEVELS_PER_SIDE as i64 + 5;
        for i in 0..deep {
            book.apply_add(&entry(BookSide::Bid, i as usize, 1000 - i * 5, 1));
            book.apply_add(&entry(BookSide::Ask, i as usize, 1005 + i * 5, 1));
        }
        let Some(BookOutput::Snapshot { bids, asks }) = book.apply_snapshot_end() else {
            panic!("expected a snapshot");
        };
        assert_eq!(bids.len(), PUBLISHED_LEVELS_PER_SIDE);
        assert_eq!(asks.len(), PUBLISHED_LEVELS_PER_SIDE);

        // A change past the published depth sends nothing.
        assert_eq!(
            book.apply_update(&entry(
                BookSide::Bid,
                (deep - 1) as usize,
                1000 - (deep - 1) * 5,
                9
            )),
            None
        );
        // A new best bid pushes the deepest published bid out at 0.
        let out = book.apply_add(&entry(BookSide::Bid, 0, 1001, 2));
        let deepest = 1000 - (PUBLISHED_LEVELS_PER_SIDE as i64 - 1) * 5;
        assert_eq!(
            out,
            Some(BookOutput::Delta {
                bids: vec![lvl(1001, 2), lvl(deepest, 0)],
                asks: vec![],
            })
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
