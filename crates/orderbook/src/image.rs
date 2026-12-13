//! Turning full book images into snapshot-plus-delta streams.
//!
//! Venues publish depth in one of two shapes. Some send a starting image and
//! then incremental updates carrying their own sequence ids (Binance). Others
//! send a *complete image every time anything changes* and carry no ids at all
//! — MetaTrader 5's DOM works this way: one `OnBookEvent`, one full
//! `MarketBookGet` result.
//!
//! [`SnapshotDiffer`] converts the second shape into the first. It keeps the
//! last accepted image, and for each new one emits only the levels that
//! actually changed, numbered with synthetic monotonic update ids. Consumers
//! then speak a single dialect: [`OrderBook`](crate::OrderBook) applies the
//! result unchanged, and a run-length history downstream stores one transition
//! per real change instead of a fresh full book many times a second.
//!
//! That is also why the diff lives here rather than in the consumer: a 40-level
//! image republished 50 times a second is 2 000 levels/s of which typically a
//! handful moved. Diffing at the source keeps everything after it proportional
//! to real change.
//!
//! # Determinism
//!
//! Same images in, same events out. Levels are normalized (sorted by exact
//! price, duplicates summed, non-positive prices and quantities dropped) before
//! any comparison, so a source that reorders its levels between events produces
//! no spurious updates.

use rust_decimal::Decimal;

use crate::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

/// One normalized price level: exact price and total resting quantity.
type Level = (Decimal, Decimal);

/// What one observed image means for a snapshot-plus-delta consumer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageOutcome {
    /// First accepted image of this generation. Install it before any delta.
    Snapshot(BookSnapshot),
    /// Levels that changed since the previous image; zero quantity removes.
    Delta(BookDelta),
    /// The image matched the previous one exactly: nothing to publish.
    ///
    /// Real feeds emit these constantly — MT5 fires a book event whenever any
    /// order in the DOM changes, including changes outside the visible depth
    /// or in market-order rows this differ drops.
    Unchanged,
    /// The image was rejected because its best bid is at or above its best ask.
    ///
    /// A crossed image is not a bug to hide: B3 publishes one during the
    /// pre-open auction, when the theoretical price is still forming. The
    /// previous accepted image is kept and the caller decides what to say about
    /// the skip — it must never be presented as live, uncrossed liquidity.
    Crossed {
        /// Highest bid in the rejected image.
        best_bid: Decimal,
        /// Lowest ask in the rejected image.
        best_ask: Decimal,
    },
}

/// Converts successive full book images into a snapshot and absolute deltas.
///
/// One differ tracks one generation. Call [`reset`](Self::reset) when
/// continuity ends (the source restarted, the consumer resubscribed); the next
/// image then starts a fresh [`ImageOutcome::Snapshot`].
#[derive(Debug, Clone)]
pub struct SnapshotDiffer {
    coverage: BookCoverage,
    bids: Vec<Level>,
    asks: Vec<Level>,
    // Scratch for the image being observed, reused so the steady state does not
    // allocate: only the emitted delta's own vectors do.
    next_bids: Vec<Level>,
    next_asks: Vec<Level>,
    last_update_id: u64,
    initialized: bool,
}

impl SnapshotDiffer {
    /// A differ awaiting its first image, declaring `coverage` on the snapshot
    /// it will emit.
    #[must_use]
    pub fn new(coverage: BookCoverage) -> Self {
        Self {
            coverage,
            bids: Vec::new(),
            asks: Vec::new(),
            next_bids: Vec::new(),
            next_asks: Vec::new(),
            last_update_id: 0,
            initialized: false,
        }
    }

    /// Update id carried by the most recently emitted event (0 before the
    /// first snapshot).
    #[must_use]
    pub fn last_update_id(&self) -> u64 {
        self.last_update_id
    }

    /// Whether an image has been accepted since construction or the last reset.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Number of levels currently held per side, as `(bids, asks)`.
    #[must_use]
    pub fn level_counts(&self) -> (usize, usize) {
        (self.bids.len(), self.asks.len())
    }

    /// Forget the current image so the next one starts a new generation.
    ///
    /// Update ids keep advancing across a reset. They are only meaningful
    /// inside one generation, and never reusing an id keeps a late event from a
    /// discarded generation from looking current.
    pub fn reset(&mut self) {
        self.bids.clear();
        self.asks.clear();
        self.initialized = false;
    }

    /// An empty delta confirming the current image, with the next update id.
    ///
    /// For a source that re-reads an unchanged book and says so: the
    /// confirmation is an observation that the book still stood at that
    /// instant, so a consumer can advance its book clock without changing a
    /// level. `None` before the first image of a generation.
    pub fn confirm(&mut self) -> Option<BookDelta> {
        if !self.initialized {
            return None;
        }
        self.last_update_id = self.last_update_id.saturating_add(1);
        Some(BookDelta::new(
            self.last_update_id,
            self.last_update_id,
            Vec::new(),
            Vec::new(),
        ))
    }

    /// Observe one complete image of the book.
    ///
    /// Levels may arrive in any order and may repeat a price (quantities are
    /// summed). Entries with a non-positive price or quantity are dropped: MT5
    /// reports market-order rows with no meaningful price, and an absent level
    /// is exactly what "quantity zero" means in an image.
    pub fn observe(&mut self, bids: &[BookLevel], asks: &[BookLevel]) -> ImageOutcome {
        normalize(bids, &mut self.next_bids);
        normalize(asks, &mut self.next_asks);

        if let (Some(&(best_bid, _)), Some(&(best_ask, _))) =
            (self.next_bids.last(), self.next_asks.first())
            && best_bid >= best_ask
        {
            return ImageOutcome::Crossed { best_bid, best_ask };
        }

        if !self.initialized {
            std::mem::swap(&mut self.bids, &mut self.next_bids);
            std::mem::swap(&mut self.asks, &mut self.next_asks);
            self.initialized = true;
            self.last_update_id = self.last_update_id.saturating_add(1);
            return ImageOutcome::Snapshot(BookSnapshot::new(
                self.last_update_id,
                levels(&self.bids),
                levels(&self.asks),
                self.coverage,
            ));
        }

        let bid_updates = diff_side(&self.bids, &self.next_bids);
        let ask_updates = diff_side(&self.asks, &self.next_asks);
        if bid_updates.is_empty() && ask_updates.is_empty() {
            return ImageOutcome::Unchanged;
        }

        std::mem::swap(&mut self.bids, &mut self.next_bids);
        std::mem::swap(&mut self.asks, &mut self.next_asks);
        self.last_update_id = self.last_update_id.saturating_add(1);
        ImageOutcome::Delta(BookDelta::new(
            self.last_update_id,
            self.last_update_id,
            bid_updates,
            ask_updates,
        ))
    }
}

/// Copy usable entries into `dst`, sorted by price with duplicates summed.
fn normalize(src: &[BookLevel], dst: &mut Vec<Level>) {
    dst.clear();
    dst.extend(
        src.iter()
            .filter(|level| level.price() > Decimal::ZERO && level.quantity() > Decimal::ZERO)
            .map(|level| (level.price(), level.quantity())),
    );
    dst.sort_unstable_by_key(|level| level.0);

    // Fold repeated prices into the first occurrence. A venue may split one
    // price across rows; the book stores one quantity per price.
    let mut write = 0;
    for read in 1..dst.len() {
        if dst[read].0 == dst[write].0 {
            let merged = dst[write].1.saturating_add(dst[read].1);
            dst[write].1 = merged;
        } else {
            write += 1;
            dst[write] = dst[read];
        }
    }
    if !dst.is_empty() {
        dst.truncate(write + 1);
    }
}

/// Absolute updates carrying `next` from `previous`, walking both sorted sides
/// once. A level only present in `previous` is emitted with quantity zero.
fn diff_side(previous: &[Level], next: &[Level]) -> Vec<BookLevel> {
    let mut updates = Vec::new();
    let (mut old, mut new) = (0, 0);
    while old < previous.len() && new < next.len() {
        let (old_price, old_quantity) = previous[old];
        let (new_price, new_quantity) = next[new];
        match old_price.cmp(&new_price) {
            std::cmp::Ordering::Less => {
                updates.push(level(old_price, Decimal::ZERO));
                old += 1;
            }
            std::cmp::Ordering::Greater => {
                updates.push(level(new_price, new_quantity));
                new += 1;
            }
            std::cmp::Ordering::Equal => {
                if old_quantity != new_quantity {
                    updates.push(level(new_price, new_quantity));
                }
                old += 1;
                new += 1;
            }
        }
    }
    updates.extend(
        previous[old..]
            .iter()
            .map(|&(price, _)| level(price, Decimal::ZERO)),
    );
    updates.extend(
        next[new..]
            .iter()
            .map(|&(price, quantity)| level(price, quantity)),
    );
    updates
}

fn levels(side: &[Level]) -> Vec<BookLevel> {
    side.iter()
        .map(|&(price, quantity)| level(price, quantity))
        .collect()
}

/// Build a level whose validity `normalize` already guaranteed (positive price,
/// non-negative quantity), skipping the checked constructor in the hot path.
fn level(price: Decimal, quantity: Decimal) -> BookLevel {
    BookLevel { price, quantity }
}

#[cfg(test)]
#[path = "image_tests.rs"]
mod image_tests;
