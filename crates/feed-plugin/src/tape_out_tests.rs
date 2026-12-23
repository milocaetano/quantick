#![allow(clippy::unwrap_used)]
use super::*;
use quantick_engine::Side;
use rust_decimal::Decimal;

fn print(ms: i64) -> FeedEvent {
    FeedEvent::Live(Trade {
        agg_id: ms.unsigned_abs(),
        timestamp_ms: ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    })
}

fn gap(from_ms: i64, to_ms: i64) -> FeedEvent {
    FeedEvent::Continuity(FeedContinuity::unrecorded(FeedGap { from_ms, to_ms }))
}

fn drain(events: &mut mpsc::Receiver<FeedEvent>) -> Vec<String> {
    std::iter::from_fn(|| events.try_recv().ok())
        .map(|event| format!("{event:?}"))
        .collect()
}

fn text(events: &[FeedEvent]) -> Vec<String> {
    events.iter().map(|event| format!("{event:?}")).collect()
}

#[test]
fn prints_that_found_no_room_are_one_gap_ahead_of_the_next_print() {
    let (tx, mut events) = mpsc::channel(2);
    let mut out = TapeOut::new(tx);
    for ms in 1..=5 {
        out.send("X", print(ms));
    }
    assert!(!out.mark_gap(), "still no room");
    assert_eq!(drain(&mut events), text(&[print(1), print(2)]));
    out.send("X", print(6));
    assert_eq!(drain(&mut events), text(&[gap(2, 5), print(6)]));
}

#[test]
fn the_gap_is_told_without_waiting_for_another_print() {
    let (tx, mut events) = mpsc::channel(1);
    let mut out = TapeOut::new(tx);
    out.send("X", print(1));
    out.send("X", print(2));
    drain(&mut events);
    assert!(out.mark_gap());
    assert_eq!(drain(&mut events), text(&[gap(1, 2)]));
    assert!(out.mark_gap());
    assert!(drain(&mut events).is_empty(), "told once");
}

#[test]
fn room_for_the_gap_alone_loses_the_print_after_it_as_a_new_gap() {
    let (tx, mut events) = mpsc::channel(1);
    let mut out = TapeOut::new(tx);
    out.send("X", print(1));
    out.send("X", print(2));
    drain(&mut events);
    out.send("X", print(3));
    assert_eq!(drain(&mut events), text(&[gap(1, 2)]));
    out.mark_gap();
    assert_eq!(drain(&mut events), text(&[gap(2, 3)]));
}

#[test]
fn a_batch_and_a_source_gap_that_found_no_room_are_covered_whole() {
    let (tx, mut events) = mpsc::channel(1);
    let mut out = TapeOut::new(tx);
    out.send("X", print(1));
    let FeedEvent::Live(first) = print(10) else {
        unreachable!()
    };
    let FeedEvent::Live(last) = print(20) else {
        unreachable!()
    };
    out.send("X", FeedEvent::LiveBatch(vec![first, last]));
    out.send("X", gap(20, 90));
    drain(&mut events);
    out.mark_gap();
    assert_eq!(drain(&mut events), text(&[gap(1, 90)]));
}
