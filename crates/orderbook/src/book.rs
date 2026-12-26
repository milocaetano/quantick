use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;

use crate::model::validate_level;
use crate::{BookCoverage, BookDelta, BookError, BookLevel, BookSide, BookSnapshot};

/// Result of applying a structurally valid depth event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    /// The event advanced the local book.
    Applied {
        /// First exchange update id in the event.
        first_update_id: u64,
        /// Final exchange update id in the event and new local update id.
        final_update_id: u64,
        /// Number of levels whose stored value actually changed.
        changed_levels: usize,
    },
    /// The event was already fully represented by the local book.
    Stale {
        /// Final update id of the ignored event.
        final_update_id: u64,
        /// Update id already represented by the local book.
        current_update_id: u64,
    },
}

/// A deterministic, locally reconstructed limit order book.
///
/// Levels are ordered by exact [`Decimal`] price. Incoming updates are absolute:
/// a positive quantity replaces the stored quantity and zero removes the level.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OrderBook {
    bids: BTreeMap<Decimal, Decimal>,
    asks: BTreeMap<Decimal, Decimal>,
    last_update_id: Option<u64>,
    coverage: Option<BookCoverage>,
    /// Where a [`BookCoverage::Limited`] snapshot was cut, bids then asks.
    snapshot_ends: [Option<Decimal>; 2],
}

impl OrderBook {
    /// Construct an empty, uninitialized book.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Atomically replace the entire local state with `snapshot`.
    ///
    /// Zero-quantity snapshot entries represent absent levels and are omitted.
    /// Every level, duplicate and crossed-book invariant is validated against
    /// temporary maps before any field in `self` changes.
    ///
    /// # Errors
    ///
    /// Returns a typed [`BookError`] for invalid levels, duplicate side/price
    /// entries, or a crossed/locked resulting book. On error, `self` is
    /// unchanged.
    pub fn install_snapshot(&mut self, snapshot: BookSnapshot) -> Result<(), BookError> {
        let (last_update_id, bids, asks, coverage) = snapshot.into_parts();
        let next_bids = build_side(BookSide::Bid, &bids)?;
        let next_asks = build_side(BookSide::Ask, &asks)?;
        validate_not_crossed(&next_bids, &next_asks)?;

        self.snapshot_ends = match coverage {
            // A side with fewer levels than asked for came whole.
            BookCoverage::Limited { levels_per_side } => [
                next_bids
                    .keys()
                    .next()
                    .filter(|_| bids.len() >= levels_per_side),
                next_asks
                    .keys()
                    .next_back()
                    .filter(|_| asks.len() >= levels_per_side),
            ]
            .map(Option::<&Decimal>::copied),
            BookCoverage::Full | BookCoverage::Window { .. } => [None; 2],
        };
        self.bids = next_bids;
        self.asks = next_asks;
        self.last_update_id = Some(last_update_id);
        self.coverage = Some(coverage);
        Ok(())
    }

    /// Apply one absolute depth event atomically.
    ///
    /// An event is stale when its final update id is already represented. An
    /// overlapping event is accepted when it covers the next required update
    /// id. An event beginning after that id is a typed sequence gap.
    ///
    /// # Errors
    ///
    /// Returns [`BookError::NotInitialized`] before the first snapshot,
    /// [`BookError::InvalidSequence`] for an inverted range,
    /// [`BookError::SequenceGap`] for a hole, or an invariant error. On every
    /// error, the book and its update id remain unchanged.
    pub fn apply_delta(&mut self, delta: &BookDelta) -> Result<ApplyOutcome, BookError> {
        validate_delta(delta)?;

        let Some(current_update_id) = self.last_update_id else {
            return Err(BookError::NotInitialized);
        };

        if delta.final_update_id() <= current_update_id {
            return Ok(ApplyOutcome::Stale {
                final_update_id: delta.final_update_id(),
                current_update_id,
            });
        }

        let expected_update_id = current_update_id.saturating_add(1);
        if let Some(previous) = delta.previous_update_id() {
            if previous != current_update_id {
                return Err(BookError::PreviousUpdateMismatch {
                    expected: current_update_id,
                    got: previous,
                });
            }
        } else if delta.first_update_id() > expected_update_id {
            return Err(BookError::SequenceGap {
                expected_update_id,
                first_update_id: delta.first_update_id(),
                final_update_id: delta.final_update_id(),
            });
        }

        // Every check reads the current book plus the delta, so nothing below
        // can fail once the first level is written.
        let best_bid = best_after(&self.bids, delta.bids(), BookSide::Bid);
        let best_ask = best_after(&self.asks, delta.asks(), BookSide::Ask);
        if let (Some(best_bid), Some(best_ask)) = (best_bid, best_ask)
            && best_bid >= best_ask
        {
            return Err(BookError::CrossedBook { best_bid, best_ask });
        }

        let changed_levels =
            apply_levels(&mut self.bids, delta.bids()) + apply_levels(&mut self.asks, delta.asks());
        self.last_update_id = Some(delta.final_update_id());
        Ok(ApplyOutcome::Applied {
            first_update_id: delta.first_update_id(),
            final_update_id: delta.final_update_id(),
            changed_levels,
        })
    }

    /// Whether a snapshot has initialized the book.
    #[must_use]
    pub fn is_initialized(&self) -> bool {
        self.last_update_id.is_some()
    }

    /// Update id currently represented by the book.
    #[must_use]
    pub fn last_update_id(&self) -> Option<u64> {
        self.last_update_id
    }

    /// Coverage declared by the installed snapshot.
    #[must_use]
    pub fn coverage(&self) -> Option<BookCoverage> {
        self.coverage
    }

    /// The far price each side is complete to, bids then asks; `None` for no
    /// end. Past it only levels that changed since the snapshot are known.
    #[must_use]
    pub fn known_ends(&self) -> [Option<Decimal>; 2] {
        match self.coverage {
            Some(BookCoverage::Window { .. }) => {
                [self.bids.keys().next(), self.asks.keys().next_back()]
                    .map(Option::<&Decimal>::copied)
            }
            _ => self.snapshot_ends,
        }
    }

    /// All bids, ordered from lowest to highest price.
    #[must_use]
    pub fn bids(&self) -> &BTreeMap<Decimal, Decimal> {
        &self.bids
    }

    /// All asks, ordered from lowest to highest price.
    #[must_use]
    pub fn asks(&self) -> &BTreeMap<Decimal, Decimal> {
        &self.asks
    }

    /// Number of stored bid levels.
    #[must_use]
    pub fn bid_count(&self) -> usize {
        self.bids.len()
    }

    /// Number of stored ask levels.
    #[must_use]
    pub fn ask_count(&self) -> usize {
        self.asks.len()
    }

    /// Highest bid, if present.
    #[must_use]
    pub fn best_bid(&self) -> Option<BookLevel> {
        self.bids
            .last_key_value()
            .map(|(&price, &quantity)| BookLevel { price, quantity })
    }

    /// Lowest ask, if present.
    #[must_use]
    pub fn best_ask(&self) -> Option<BookLevel> {
        self.asks
            .first_key_value()
            .map(|(&price, &quantity)| BookLevel { price, quantity })
    }
}

fn build_side(
    side: BookSide,
    levels: &[BookLevel],
) -> Result<BTreeMap<Decimal, Decimal>, BookError> {
    validate_updates(side, levels)?;
    Ok(levels
        .iter()
        .filter(|level| level.quantity > Decimal::ZERO)
        .map(|level| (level.price, level.quantity))
        .collect())
}

fn validate_delta(delta: &BookDelta) -> Result<(), BookError> {
    if delta.first_update_id() > delta.final_update_id() {
        return Err(BookError::InvalidSequence {
            first_update_id: delta.first_update_id(),
            final_update_id: delta.final_update_id(),
        });
    }
    validate_updates(BookSide::Bid, delta.bids())?;
    validate_updates(BookSide::Ask, delta.asks())
}

fn validate_updates(side: BookSide, levels: &[BookLevel]) -> Result<(), BookError> {
    for &level in levels {
        validate_level(side, level)?;
    }
    // A strictly monotone list holds no duplicate: the hot path proves that
    // without allocating.
    if price_order(levels).is_some() {
        return Ok(());
    }
    let mut seen = BTreeSet::new();
    for &level in levels {
        if !seen.insert(level.price) {
            return Err(BookError::DuplicatePrice {
                side,
                price: level.price,
            });
        }
    }
    Ok(())
}

fn apply_levels(book: &mut BTreeMap<Decimal, Decimal>, levels: &[BookLevel]) -> usize {
    let mut changed = 0;
    for level in levels {
        if level.quantity == Decimal::ZERO {
            changed += usize::from(book.remove(&level.price).is_some());
        } else if book.get(&level.price) != Some(&level.quantity) {
            book.insert(level.price, level.quantity);
            changed += 1;
        }
    }
    changed
}

/// The best price `side` would hold after `levels` were applied to `book`,
/// read without writing: the best positive update, or the best stored level
/// the update leaves standing, whichever is better.
fn best_after(
    book: &BTreeMap<Decimal, Decimal>,
    levels: &[BookLevel],
    side: BookSide,
) -> Option<Decimal> {
    let better = |a: Decimal, b: Decimal| match side {
        BookSide::Bid => a > b,
        BookSide::Ask => a < b,
    };
    let mut best: Option<Decimal> = None;
    for level in levels.iter().filter(|level| level.quantity > Decimal::ZERO) {
        if best.is_none_or(|current| better(level.price, current)) {
            best = Some(level.price);
        }
    }
    let order = price_order(levels);
    let updated = |price: Decimal| holds_price(levels, order, price);
    match side {
        BookSide::Bid => best_standing(book.keys().rev(), updated, best, better),
        BookSide::Ask => best_standing(book.keys(), updated, best, better),
    }
}

/// Walk stored prices from the best and return the better of `best` and the
/// first stored price the update leaves standing. Only removed levels are
/// skipped, so the walk ends one level past the last level it removes.
fn best_standing<'a>(
    stored: impl Iterator<Item = &'a Decimal>,
    updated: impl Fn(Decimal) -> bool,
    best: Option<Decimal>,
    better: impl Fn(Decimal, Decimal) -> bool,
) -> Option<Decimal> {
    for &price in stored {
        if best.is_some_and(|current| !better(price, current)) {
            break;
        }
        // An update at a price better than `best` is a removal: a positive
        // one would be `best`.
        if !updated(price) {
            return Some(price);
        }
    }
    best
}

/// `Less` when `levels` rise strictly by price, `Greater` when they fall
/// strictly, the orders venues send; `None` otherwise.
fn price_order(levels: &[BookLevel]) -> Option<Ordering> {
    if levels.windows(2).all(|pair| pair[0].price < pair[1].price) {
        Some(Ordering::Less)
    } else if levels.windows(2).all(|pair| pair[0].price > pair[1].price) {
        Some(Ordering::Greater)
    } else {
        None
    }
}

/// Whether `levels` updates `price`: a binary search on a sorted list, so
/// a delta clearing many top levels stays linear in its size.
fn holds_price(levels: &[BookLevel], order: Option<Ordering>, price: Decimal) -> bool {
    match order {
        Some(Ordering::Less) => levels
            .binary_search_by(|level| level.price.cmp(&price))
            .is_ok(),
        Some(Ordering::Greater) => levels
            .binary_search_by(|level| price.cmp(&level.price))
            .is_ok(),
        _ => levels.iter().any(|level| level.price == price),
    }
}

fn validate_not_crossed(
    bids: &BTreeMap<Decimal, Decimal>,
    asks: &BTreeMap<Decimal, Decimal>,
) -> Result<(), BookError> {
    if let (Some((&best_bid, _)), Some((&best_ask, _))) =
        (bids.last_key_value(), asks.first_key_value())
        && best_bid >= best_ask
    {
        return Err(BookError::CrossedBook { best_bid, best_ask });
    }
    Ok(())
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod book_tests;
