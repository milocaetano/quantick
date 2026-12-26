use super::*;
use quantick_engine::test_support::dec;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

/// A book and where its snapshot was cut.
type Read = (OrderBook, [Option<Decimal>; 2]);
type Rows = [&'static [(&'static str, &'static str)]; 2];

fn book(coverage: BookCoverage, bids: &[&str], asks: &[&str]) -> Read {
    let levels = |prices: &[&str]| {
        (prices.iter())
            .map(|price| BookLevel::new(dec(price), Decimal::TWO).expect("a valid level"))
            .collect()
    };
    let mut book = OrderBook::new();
    let snapshot = BookSnapshot::new(1, levels(bids), levels(asks), coverage);
    let cut = snapshot_ends(&snapshot);
    book.install_snapshot(snapshot).expect("a valid book");
    (book, cut)
}

/// `book` after one update of absolute sizes.
fn changed((mut book, cut): Read, bids: &[(&str, i64)], asks: &[(&str, i64)]) -> Read {
    let levels = |changes: &[(&str, i64)]| {
        (changes.iter())
            .map(|(price, size)| BookLevel::new(dec(price), Decimal::from(*size)).expect("valid"))
            .collect()
    };
    let delta = BookDelta::new(2, 2, levels(bids), levels(asks));
    book.apply_delta(&delta).expect("a valid book");
    (book, cut)
}

#[test]
fn a_side_sums_its_rows_and_is_known_to_where_a_row_may_go_on() {
    let window = BookCoverage::Window { levels_per_side: 4 };
    let bids = ["99.5", "99.0", "98.5", "98.2"];
    let asks = ["101.0", "101.5", "102.2", "102.5"];
    let every: Rows = [&[("99", "4"), ("98", "4")], &[("101", "4"), ("102", "4")]];
    let ran: Rows = [&[("103", "2"), ("99", "4"), ("98", "4")], &[("104", "2")]];
    let ticks: Rows = [&[("99", "2"), ("98", "2")], &[("101", "2"), ("102", "2")]];
    let one = [["99", "98"], ["101", "102"]];
    let limited = || book(BookCoverage::Limited { levels_per_side: 4 }, &bids, &asks);
    let deeper = changed(limited(), &[("95", 2)], &[("106", 2)]);
    let gone = asks.map(|price| (price, 0));
    let risen = changed(
        limited(),
        &[("103", 2)],
        &[&gone[..], &[("104", 2)]].concat(),
    );
    // (what, book, view, tick) to (rows, known to)
    for (what, book, view, tick, rows, known_to) in [
        (
            "a whole book has no end",
            book(BookCoverage::Full, &bids, &asks),
            None,
            "0.1",
            every,
            [None, None],
        ),
        (
            "the last row may go on",
            book(window, &bids, &asks),
            None,
            "0.1",
            every,
            [Some("99"), Some("102")],
        ),
        (
            "the view's edges cut no row",
            book(BookCoverage::Full, &bids, &asks),
            Some(("98.4", "102.3")),
            "0.1",
            every,
            [None, None],
        ),
        (
            "nor hide that the last may go on",
            book(window, &bids, &asks),
            Some(("98.0", "98.3")),
            "0.1",
            [&[("98", "4")], &[]],
            [Some("99"), Some("102")],
        ),
        (
            "a row of one tick is whole",
            book(window, &one[0], &one[1]),
            None,
            "1",
            ticks,
            [Some("98"), Some("103")],
        ),
        (
            "one level a row proves nothing",
            book(window, &one[0], &one[1]),
            None,
            "0.1",
            ticks,
            [Some("99"), Some("102")],
        ),
        (
            "a snapshot's end stays where it was",
            deeper,
            None,
            "0.1",
            [
                &[("99", "4"), ("98", "4"), ("95", "2")],
                &[("101", "4"), ("102", "4"), ("106", "2")],
            ],
            [Some("99"), Some("102")],
        ),
        (
            "a price past that end is known to the other touch",
            risen,
            None,
            "0.1",
            ran,
            [Some("99"), Some("103")],
        ),
        (
            "a snapshot that came whole has no end",
            book(BookCoverage::Limited { levels_per_side: 5 }, &bids, &asks),
            None,
            "0.1",
            every,
            [None, None],
        ),
    ] {
        let view = view.map(|(low, high)| (dec(low), dec(high)));
        let read =
            BookRows::of((&book.0, book.1), view, Decimal::ONE, Some(dec(tick))).expect("a step");
        for ((side, rows), known_to) in read.sides.iter().zip(rows).zip(known_to) {
            let rows: Vec<_> = (rows.iter())
                .map(|(row, size)| (dec(row), dec(size)))
                .collect();
            assert_eq!(
                (&side.rows, side.known_to),
                (&rows, known_to.map(dec)),
                "{what}"
            );
        }
    }
}

#[test]
fn a_book_deeper_than_one_reading_is_unknown_past_it() {
    let levels: Vec<_> = (0..=LEVELS_PER_SIDE)
        .map(|index| (dec("1000") - Decimal::new(index as i64, 1), Decimal::ONE))
        .collect();
    let read = side_rows(
        levels.iter().map(|(price, size)| (price, size)),
        None,
        (Decimal::ONE, false),
        BookSide::Bid,
    );
    // The last level read stands at 795.3.
    assert_eq!(read.known_to, Some(dec("796")));
    assert_eq!(read.rows.last(), Some(&(dec("795"), dec("7"))));
}
