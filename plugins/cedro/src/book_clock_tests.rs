use std::time::{Duration, Instant};

use super::BookClock;

/// The feed's lag in the fixture: every line reaches the PC this late.
const LAG_MS: i64 = 200;

enum Line {
    Print { exchange_ms: i64, price: i64 },
    Book { bid: i64, ask: i64 },
}

/// A fast WIN move down, in stream order with each line's local offset in ms:
/// every print takes out the bid, and the book line that follows shows it.
fn fast_move() -> Vec<(u64, Line)> {
    vec![
        (
            0,
            Line::Print {
                exchange_ms: 10_000,
                price: 1_000,
            },
        ),
        (
            2,
            Line::Book {
                bid: 1_000,
                ask: 1_005,
            },
        ),
        (
            5,
            Line::Book {
                bid: 995,
                ask: 1_000,
            },
        ),
        (
            10,
            Line::Print {
                exchange_ms: 10_010,
                price: 995,
            },
        ),
        (15, Line::Book { bid: 990, ask: 995 }),
        (
            20,
            Line::Print {
                exchange_ms: 10_020,
                price: 990,
            },
        ),
        (25, Line::Book { bid: 985, ask: 990 }),
        (
            30,
            Line::Print {
                exchange_ms: 10_030,
                price: 985,
            },
        ),
    ]
}

/// Prints after the first that the chart would paint outside the spread band
/// in force at the print's time, given each book line's stamp.
fn prints_off_the_trail(stamp_book: impl Fn(&mut BookClock, Instant, i64) -> i64) -> Vec<i64> {
    let start = Instant::now();
    let mut clock = BookClock::default();
    let mut book: Vec<(i64, i64, i64)> = Vec::new();
    let mut prints = Vec::new();
    for (offset, line) in fast_move() {
        let at = start + Duration::from_millis(offset);
        // Local wall clock: the exchange's, plus the feed's lag.
        let arrival_ms = 10_000 + LAG_MS + offset as i64;
        match line {
            Line::Print { exchange_ms, price } => {
                clock.note_print(exchange_ms, at);
                prints.push((exchange_ms, price));
            }
            Line::Book { bid, ask } => {
                book.push((stamp_book(&mut clock, at, arrival_ms), bid, ask))
            }
        }
    }
    prints
        .into_iter()
        .skip(1)
        .filter(|&(time, price)| {
            let band = book.iter().rev().find(|(stamp, _, _)| *stamp <= time);
            !band.is_some_and(|&(_, bid, ask)| bid <= price && price <= ask)
        })
        .map(|(_, price)| price)
        .collect()
}

#[test]
fn a_lagging_fast_move_keeps_every_print_on_the_spread_it_traded_against() {
    let by_arrival = prints_off_the_trail(|_, _, arrival_ms| arrival_ms);
    assert_eq!(
        by_arrival,
        vec![995, 990, 985],
        "the arrival-stamped book should reproduce the bubbles off the trail"
    );
    let by_tape = prints_off_the_trail(|clock, at, arrival_ms| clock.stamp(at, arrival_ms));
    assert!(
        by_tape.is_empty(),
        "prints off the trail on the tape's clock: {by_tape:?}"
    );
}

#[test]
fn before_any_print_a_change_is_stamped_on_arrival() {
    let mut clock = BookClock::default();
    assert_eq!(clock.stamp(Instant::now(), 42_000), 42_000);
}

#[test]
fn a_change_is_the_newest_print_carried_forward_by_elapsed_time() {
    let start = Instant::now();
    let mut clock = BookClock::default();
    clock.note_print(10_000, start);
    clock.note_print(10_000, start + Duration::from_millis(30));
    clock.note_print(9_900, start + Duration::from_millis(40));
    assert_eq!(
        clock.stamp(start + Duration::from_millis(50), 99_999),
        10_050,
        "a same-millisecond or older print must not move the anchor"
    );
}

#[test]
fn stamps_never_rewind() {
    let start = Instant::now();
    let mut clock = BookClock::default();
    assert_eq!(
        clock.stamp(start, 10_300),
        10_300,
        "arrival before the first print"
    );
    clock.note_print(10_000, start + Duration::from_millis(10));
    assert_eq!(
        clock.stamp(start + Duration::from_millis(20), 10_320),
        10_300,
        "an anchor behind the last stamp holds it"
    );
    assert_eq!(
        clock.stamp(start + Duration::from_millis(400), 10_700),
        10_390
    );
}
