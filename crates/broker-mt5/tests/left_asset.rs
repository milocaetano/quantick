//! An asset the venue stopped reading and came back to: every deal made
//! meanwhile is booked once, and none from before.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_trading::{TradingVenue, VenueEvent};
use serde_json::Value;
use support::{LOGIN, MAGIC, SYMBOL, Snapshot, account, connected, deal, dec, position, venue};

const OTHER: &str = "WDOZ26";

/// The entry deal, then the stop that closes it 300 points lower.
fn entry() -> Value {
    deal(901, 501, 501, "buy", "in", "expert", 2, 125_000)
}
fn stop() -> Value {
    deal(902, 502, 501, "sell", "out", "sl", 2, 124_700)
}

fn on(symbol: &str) -> Snapshot {
    Snapshot {
        symbol: symbol.into(),
        ..Snapshot::new()
    }
}

/// Long 2, the entry deal seen.
fn long() -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = connected();
    let held = position(501, "buy", 2, 125_000, MAGIC);
    bridge.push(&on(SYMBOL).deal(entry()).position(held).line());
    venue.poll();
    assert!(venue.position().is_some());
    (venue, bridge)
}

/// The points of every round trip `state` closes.
fn closed(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> Vec<String> {
    bridge.push(&state.line());
    let mut points = Vec::new();
    for event in venue.poll() {
        if let VenueEvent::Closed { trade, .. } = event {
            points.push(trade.pnl_points.to_string());
        }
    }
    points
}

#[test]
fn a_stop_filled_while_another_asset_was_read_is_booked_once() {
    let (mut venue, bridge) = long();
    for (back, expected) in [
        // As the bridge does: a new watch sends its whole window again.
        (on(SYMBOL).deal(entry()).deal(stop()), vec!["-600"]),
        (on(SYMBOL).deal(entry()).deal(stop()), vec![]),
    ] {
        let _ = venue.set_symbol(OTHER);
        assert!(venue.position().is_none(), "nothing of {SYMBOL} shows here");
        assert!(closed(&mut venue, &bridge, &on(OTHER)).is_empty());
        let _ = venue.set_symbol(SYMBOL);
        assert_eq!(closed(&mut venue, &bridge, &back), expected);
        assert!(venue.position().is_none());
        assert!(closed(&mut venue, &bridge, &back).is_empty(), "sent again");
    }
}

#[test]
fn a_position_left_and_still_open_is_the_same_one_on_return() {
    let (mut venue, bridge) = long();
    let _ = venue.set_symbol(OTHER);
    closed(&mut venue, &bridge, &on(OTHER));
    let _ = venue.set_symbol(SYMBOL);
    let half = deal(903, 503, 501, "sell", "out", "expert", 1, 125_100);
    let back = on(SYMBOL).deal(entry()).deal(half);
    let back = back.position(position(501, "buy", 1, 125_000, MAGIC));
    assert_eq!(closed(&mut venue, &bridge, &back), ["100"]);
    assert_eq!(venue.position().expect("open").quantity, dec(1));
}

#[test]
fn a_stop_filled_while_logged_out_is_booked_at_the_next_log_in() {
    let (mut venue, bridge) = long();
    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    assert!(closed(&mut venue, &bridge, &out).is_empty(), "still out");
    assert_eq!(
        closed(&mut venue, &bridge, &on(SYMBOL).deal(stop())),
        ["-600"]
    );
    assert!(closed(&mut venue, &bridge, &on(SYMBOL)).is_empty());
}

#[test]
fn another_login_never_books_the_deals_of_the_first() {
    let (mut venue, bridge) = long();
    let other = || on(SYMBOL).account(account(LOGIN + 1, "demo", "exchange"));
    let history = other().deal(stop());
    assert!(closed(&mut venue, &bridge, &history).is_empty());
    let back = on(SYMBOL).deal(entry()).deal(stop());
    assert_eq!(closed(&mut venue, &bridge, &back), ["-600"]);
}

#[test]
fn deals_from_before_the_first_log_in_are_history() {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    let first = on(SYMBOL).deal(entry()).deal(stop());
    assert!(closed(&mut venue, &bridge, &first).is_empty());
}
