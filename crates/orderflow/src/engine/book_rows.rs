//! The resting book summed by the depth map's rows over the view, for a
//! reading of what rests now. The ladder beside it stops at its nearest levels,
//! which on a fine tick is a small part of the view.
use std::ops::Bound;

use quantick_orderbook::{BookCoverage, BookSide, OrderBook};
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
    /// Each row's lower price and all the size resting in it. A row that may
    /// hold more than was read is left out.
    pub rows: Vec<(Decimal, Decimal)>,
    /// The row edge past which this side is unknown, where the source or the
    /// reading ends before the book does. Not the same as an empty book.
    pub known_to: Option<Decimal>,
}

impl BookRows {
    /// The rows of `step` that `window` touches, or every row without one;
    /// `None` for no step to sum by.
    pub(super) fn of(
        book: &OrderBook,
        window: Option<(Decimal, Decimal)>,
        step: Decimal,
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
        let partial = book.coverage() != Some(BookCoverage::Full);
        let (bids, asks) = (book.bids(), book.asks());
        let last = [bids.keys().next(), asks.keys().next_back()];
        let [last_bid, last_ask] = last.map(|price| price.filter(|_| partial).copied());
        Some(Self {
            step,
            sides: [
                side_rows(bids.range(window).rev(), last_bid, step, BookSide::Bid),
                side_rows(asks.range(window), last_ask, step, BookSide::Ask),
            ],
        })
    }
}

fn row_of(price: Decimal, step: Decimal) -> Decimal {
    (price / step).floor() * step
}

/// Sum `levels`, nearest first, of a side the source reports up to `last`.
fn side_rows<'a>(
    mut levels: impl Iterator<Item = (&'a Decimal, &'a Decimal)>,
    last: Option<Decimal>,
    step: Decimal,
    side: BookSide,
) -> SideRows {
    let mut rows: Vec<(Decimal, Decimal)> = Vec::new();
    let (mut shared, mut read_to) = (false, None);
    for (&price, &size) in levels.by_ref().take(LEVELS_PER_SIDE) {
        read_to = Some(price);
        match rows.last_mut() {
            Some((row, sum)) if *row <= price && price < *row + step => {
                *sum += size;
                shared = true;
            }
            _ => rows.push((row_of(price, step), size)),
        }
    }
    let known_to = read_to.filter(|_| levels.next().is_some()).or(last);
    let known_to = known_to.map(|price| {
        let row = row_of(price, step);
        // Rows that hold several levels may hold more past the last one read; a
        // book with one level a row has that row whole.
        if shared {
            rows.pop_if(|(last, _)| *last == row);
        }
        // The edge nearer the touch, or the far one where the row was kept.
        if shared == (side == BookSide::Bid) {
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
