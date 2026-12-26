//! The resting book summed by the depth map's rows over the view, for a
//! reading of what rests now. The ladder beside it stops at its nearest levels,
//! which on a fine tick is a small part of the view.
use std::ops::Bound;

use quantick_orderbook::{BookSide, OrderBook};
use rust_decimal::Decimal;

/// The most levels summed on a side, so a batch never walks a whole deep book.
const LEVELS_PER_SIDE: usize = 2_048;

/// The rows in view, bids then asks, each side nearest the touch first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookRows {
    /// The height of a row, in price.
    pub step: Decimal,
    pub sides: [SideRows; 2],
}

/// One side's rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SideRows {
    /// Each row's lower price and the size read in it: all of it up to
    /// `known_to`, and at least that much past it.
    pub rows: Vec<(Decimal, Decimal)>,
    /// The row edge past which more may rest unseen, where the source or the
    /// reading ends before the book does. Not the same as an empty book.
    pub known_to: Option<Decimal>,
}

impl BookRows {
    /// The rows of `step` that `window` touches, or every row without one;
    /// `None` for no step to sum by. `tick` is the market's price step, if known.
    pub(super) fn of(
        book: &OrderBook,
        window: Option<(Decimal, Decimal)>,
        step: Decimal,
        tick: Option<Decimal>,
    ) -> Option<Self> {
        if step <= Decimal::ZERO {
            return None;
        }
        // Whole rows: a level past the view's edge counts in the row that edge cuts.
        let window = window.map_or((Bound::Unbounded, Bound::Unbounded), |(low, high)| {
            (
                Bound::Included(row_of(low, step)),
                Bound::Excluded(row_of(high, step) + step),
            )
        });
        // A row one tick high is one level, whole wherever the reading ends.
        let single = tick.is_some_and(|tick| step <= tick);
        let (bids, asks) = (book.bids(), book.asks());
        let [last_bid, last_ask] = book.known_ends();
        // A price that ran past the end leaves its side known only at the touch.
        let last_bid = last_bid.map(|end| bids.keys().next_back().map_or(end, |&bid| end.min(bid)));
        let last_ask = last_ask.map(|end| asks.keys().next().map_or(end, |&ask| end.max(ask)));
        Some(Self {
            step,
            sides: [
                side_rows(
                    bids.range(window).rev(),
                    last_bid,
                    (step, single),
                    BookSide::Bid,
                ),
                side_rows(asks.range(window), last_ask, (step, single), BookSide::Ask),
            ],
        })
    }
}

fn row_of(price: Decimal, step: Decimal) -> Decimal {
    (price / step).floor() * step
}

/// Sum `levels`, nearest first, of a side known to `last`, into
/// rows of `step`, each a `single` level or able to hold several.
fn side_rows<'a>(
    mut levels: impl Iterator<Item = (&'a Decimal, &'a Decimal)>,
    last: Option<Decimal>,
    (step, single): (Decimal, bool),
    side: BookSide,
) -> SideRows {
    let mut rows: Vec<(Decimal, Decimal)> = Vec::new();
    let mut read_to = None;
    for (&price, &size) in levels.by_ref().take(LEVELS_PER_SIDE) {
        read_to = Some(price);
        match rows.last_mut() {
            Some((row, sum)) if *row <= price && price < *row + step => {
                *sum += size;
            }
            _ => rows.push((row_of(price, step), size)),
        }
    }
    let known_to = read_to.filter(|_| levels.next().is_some());
    // Whichever ends nearer the touch: the reading or the source.
    let known_to = match side {
        BookSide::Bid => known_to.max(last),
        BookSide::Ask => known_to.into_iter().chain(last).min(),
    };
    let known_to = known_to.map(|price| {
        let row = row_of(price, step);
        // More may rest in that row past the last level read, unless it is one
        // level: its edge nearer the touch, or else the far one.
        if single == (side == BookSide::Ask) {
            row + step
        } else {
            row
        }
    });
    SideRows { rows, known_to }
}

#[cfg(test)]
#[path = "book_rows_tests.rs"]
mod tests;
