use super::*;
use quantick_engine::test_support::dec;

fn sum(side: BookSide, prices: &[&str], last: Option<&str>) -> (Vec<(String, String)>, String) {
    let levels: Vec<_> = (prices.iter())
        .map(|price| (dec(price), Decimal::TWO))
        .collect();
    let read = side_rows(
        levels.iter().map(|(price, size)| (price, size)),
        last.map(dec),
        Decimal::ONE,
        side,
    );
    let rows = (read.rows.iter())
        .map(|(row, size)| (row.normalize().to_string(), size.to_string()))
        .collect();
    let known_to = read
        .known_to
        .map_or_else(String::new, |edge| edge.normalize().to_string());
    (rows, known_to)
}

#[test]
fn a_side_sums_its_rows_and_ends_at_the_last_whole_one() {
    use BookSide::{Ask, Bid};
    let split_bids = ["99.5", "99.0", "98.5", "98.2"];
    let split_asks = ["101.0", "101.5", "102.2", "102.5"];
    // (what, side, levels, last reported) to (rows, known to)
    for (what, side, levels, last, rows, known_to) in [
        (
            "a whole book has no end",
            Bid,
            &split_bids[..],
            None,
            &[("99", "4"), ("98", "4")][..],
            "",
        ),
        (
            "a bid row that may go on",
            Bid,
            &split_bids,
            Some("98.2"),
            &[("99", "4")],
            "99",
        ),
        (
            "an ask row that may go on",
            Ask,
            &split_asks,
            Some("102.5"),
            &[("101", "4")],
            "102",
        ),
        (
            "one bid a row",
            Bid,
            &["99", "98"],
            Some("98"),
            &[("99", "2"), ("98", "2")],
            "98",
        ),
        (
            "one ask a row",
            Ask,
            &["101", "102"],
            Some("102"),
            &[("101", "2"), ("102", "2")],
            "103",
        ),
        (
            "an end out of view",
            Bid,
            &split_bids,
            Some("90.5"),
            &[("99", "4"), ("98", "4")],
            "91",
        ),
        ("nothing in view", Ask, &[], Some("102"), &[], "103"),
    ] {
        let read = sum(side, levels, last);
        let rows = (rows.iter()).map(|(row, size)| ((*row).to_owned(), (*size).to_owned()));
        assert_eq!(read, (rows.collect(), known_to.to_owned()), "{what}");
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
        Decimal::ONE,
        BookSide::Bid,
    );
    // The last level read stands at 795.3.
    assert_eq!(read.known_to, Some(dec("796")));
    assert_eq!(read.rows.last(), Some(&(dec("796"), Decimal::TEN)));
}
