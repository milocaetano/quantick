//! Position bookkeeping, pinned: scripted broker deals folded into the
//! venue, each state recorded (events, position, round trips, realized
//! points) against a golden transcript.
//!
//! Several deals ride one state, so the round trips show what netting did
//! between snapshots: open, average in, partial close, a reversal through
//! zero, a protective exit, long and short. The transcript is what the
//! broker venue did before its bookkeeping was shared, so it must not
//! change.

mod support;

use std::fmt::Write as _;

use quantick_trading::TradingVenue;
use quantick_trading::fake::print_at;
use serde_json::Value;
use support::{MAGIC, Snapshot, connected, deal, dec, position};

#[test]
fn the_broker_venue_books_the_scripted_deals_as_before() {
    let (mut venue, bridge) = connected();
    let mut text = String::new();
    let mut seen_closed = 0;
    let mut state = |name: &str, price: i64, at_ms: i64, snapshot: Snapshot| {
        venue.seed(&print_at(
            u64::try_from(at_ms).unwrap_or(0),
            dec(price),
            at_ms,
        ));
        bridge.push(&snapshot.line());
        let events = venue.poll();
        let _ = writeln!(text, "## {name}");
        for event in &events {
            let _ = writeln!(text, "event {event:?}");
        }
        let _ = writeln!(text, "position {:?}", venue.position());
        for trade in &venue.closed_trades()[seen_closed..] {
            let _ = writeln!(text, "closed {trade:?}");
        }
        seen_closed = venue.closed_trades().len();
        let _ = writeln!(text, "realized {}", venue.realized_points());
    };
    let with = |deals: Vec<Value>, positions: Vec<Value>| {
        let snapshot = deals.into_iter().fold(Snapshot::new(), Snapshot::deal);
        positions.into_iter().fold(snapshot, Snapshot::position)
    };
    state(
        "open, add, part out, reverse to short 1",
        100,
        1000,
        with(
            vec![
                deal(901, 501, 501, "buy", "in", "expert", 2, 100),
                deal(902, 502, 501, "buy", "in", "expert", 1, 103),
                deal(903, 503, 501, "sell", "out", "expert", 1, 110),
                deal(904, 504, 504, "sell", "in", "expert", 3, 108),
            ],
            vec![position(504, "sell", 1, 108, MAGIC)],
        ),
    );
    state(
        "add short, stopped out",
        104,
        2000,
        with(
            vec![
                deal(905, 505, 504, "sell", "in", "expert", 1, 104),
                deal(906, 506, 504, "buy", "out", "sl", 2, 112),
            ],
            Vec::new(),
        ),
    );
    state(
        "open long, reverse through zero",
        100,
        3000,
        with(
            vec![
                deal(907, 507, 507, "buy", "in", "expert", 1, 100),
                deal(908, 508, 508, "sell", "in", "expert", 2, 99),
            ],
            vec![position(508, "sell", 1, 99, MAGIC)],
        ),
    );
    state(
        "take profit",
        96,
        4000,
        with(
            vec![deal(909, 509, 508, "buy", "out", "tp", 1, 95)],
            Vec::new(),
        ),
    );
    state(
        "open and close in full",
        100,
        5000,
        with(
            vec![
                deal(910, 510, 510, "buy", "in", "expert", 2, 101),
                deal(911, 511, 510, "sell", "out", "expert", 2, 105),
            ],
            Vec::new(),
        ),
    );
    assert_eq!(
        text,
        include_str!("fixtures/book_parity_mt5.txt").replace("\r\n", "\n"),
        "the broker venue's bookkeeping transcript changed"
    );
}
