use super::*;
use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

fn trade(ms: i64) -> Trade {
    Trade {
        agg_id: ms.unsigned_abs(),
        timestamp_ms: ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

fn print(ms: i64) -> FeedEvent {
    FeedEvent::Live(trade(ms))
}

fn batch(from_ms: i64, to_ms: i64) -> FeedEvent {
    FeedEvent::Backfilled(vec![trade(from_ms), trade(to_ms)])
}

fn gap(from_ms: i64, to_ms: i64) -> FeedEvent {
    FeedEvent::Continuity(FeedContinuity::unrecorded(FeedGap { from_ms, to_ms }))
}

/// What the subscriber hears: a stretch, and whether prints cover it.
fn heard(events: &mut mpsc::Receiver<FeedEvent>) -> Vec<(bool, i64, i64)> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| span(&event))
        .map(|told| (told.prints, told.gap.from_ms, told.gap.to_ms))
        .collect()
}

#[test]
fn what_found_no_room_is_told_as_gaps_once_there_is_some() {
    type Case = (&'static str, Vec<FeedEvent>, Vec<(bool, i64, i64)>);
    let cases: [Case; 6] = [
        (
            "one gap for prints in a row",
            vec![print(11), print(12)],
            vec![(false, 10, 12)],
        ),
        ("a whole batch", vec![batch(20, 30)], vec![(false, 10, 30)]),
        (
            "a window sent again",
            vec![batch(1, 30)],
            vec![(false, 10, 30)],
        ),
        ("a late print", vec![print(8)], vec![(false, 8, 10)]),
        (
            "a source gap keeps its bounds",
            vec![gap(2, 5), print(12)],
            vec![(false, 2, 5), (false, 10, 12)],
        ),
        (
            "prints after a source gap start where it ends",
            vec![print(11), gap(11, 90), print(95)],
            vec![(false, 10, 11), (false, 11, 90), (false, 90, 95)],
        ),
    ];
    for (name, lost, expected) in cases {
        let (tx, mut events) = mpsc::channel(3);
        let mut out = TapeOut::new(tx);
        for ms in 8..=10 {
            out.send("X", print(ms));
        }
        for event in lost {
            out.send("X", event);
        }
        assert!(!out.mark_gap(), "{name}: still no room");
        assert_eq!(heard(&mut events).len(), 3, "{name}: what had room");
        assert!(out.mark_gap(), "{name}: told with no print after it");
        assert_eq!(heard(&mut events), expected, "{name}");
        assert!(out.mark_gap() && events.is_empty(), "{name}: told once");
    }
}

#[test]
fn a_gap_goes_ahead_of_the_next_print_and_one_it_leaves_no_room_for_is_lost_too() {
    let (tx, mut events) = mpsc::channel(1);
    let mut out = TapeOut::new(tx);
    out.send("X", print(1));
    out.send("X", print(2));
    heard(&mut events);
    out.send("X", print(3));
    assert_eq!(heard(&mut events), [(false, 1, 2)]);
    out.mark_gap();
    assert_eq!(heard(&mut events), [(false, 2, 3)]);
    out.send("X", print(4));
    assert_eq!(heard(&mut events), [(true, 4, 4)]);
}

#[test]
fn a_subscriber_that_never_reads_owes_a_bounded_list() {
    let (tx, mut events) = mpsc::channel(1);
    let mut out = TapeOut::new(tx);
    out.send("X", print(1));
    for ms in (10..10_000).step_by(10) {
        out.send("X", gap(ms, ms + 1));
        out.send("X", print(ms + 5));
    }
    assert_eq!(out.owed.len(), MOST_OWED);
    let mut last = 0;
    while !out.mark_gap() || !events.is_empty() {
        last = heard(&mut events).last().map_or(last, |told| told.2);
    }
    assert_eq!(last, 9_995, "the last gap covers the rest");
}
