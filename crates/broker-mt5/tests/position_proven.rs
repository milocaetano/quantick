//! #2767: a list with no position in it proves nothing. Only the deals that took
//! the position off do, whatever closed it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use proptest::prelude::*;
use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::{BrokerVenue, OrderIntent, TradingVenue};
use serde_json::{Value, json};
use support::{MAGIC, Snapshot, connected, deal, dec, log_in, only, order, position, reply, venue};

/// The exit that rests in every state.
fn listed(net: i64) -> Snapshot {
    let state = Snapshot::new().order(order(501, "sell", "stop", 2, 123_000, MAGIC));
    match net {
        0 => state,
        _ => {
            let side = if net > 0 { "buy" } else { "sell" };
            state.position(position(77, side, net.abs(), 124_000, MAGIC))
        }
    }
}

/// A deal of `signed` that takes off, for `reason`, with `magic`.
fn out(ticket: u64, signed: i64, reason: &str, magic: u64) -> Value {
    let side = if signed > 0 { "buy" } else { "sell" };
    let mut line = deal(
        ticket,
        ticket,
        77,
        side,
        "out",
        reason,
        signed.abs(),
        124_050,
    );
    line["magic"] = json!(magic);
    line
}

fn read(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> bool {
    bridge.push(&state.line());
    venue.poll();
    venue.position_proven()
}

/// Long 2 from before this session, its exit resting.
fn long_two() -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    bridge.push(&listed(2).line());
    venue.poll();
    venue.tick(0);
    assert!(venue.position_proven());
    (venue, bridge)
}

#[test]
fn a_wrong_empty_list_proves_nothing_for_however_long() {
    let (mut venue, bridge) = long_two();
    for wrong in [1, 2, 30] {
        for _ in 0..wrong {
            assert!(!read(&mut venue, &bridge, &listed(0)), "{wrong} states");
            assert!(venue.position().is_none(), "as listed");
        }
        assert!(read(&mut venue, &bridge, &listed(2)), "after {wrong}");
    }
    // The bridge's link drops, and the terminal logs out and in.
    for instance in ["bridge-1", "bridge-2"] {
        bridge.disconnect();
        venue.poll();
        assert!(!venue.position_proven(), "nothing is read");
        bridge.connect(instance);
        for _ in 0..3 {
            assert!(!read(&mut venue, &bridge, &listed(0)), "{instance}");
        }
    }
    let away = Snapshot::new().account(Value::Null);
    assert!(!read(&mut venue, &bridge, &away));
    log_in(&mut venue, &bridge, &listed(0));
    assert!(!venue.position_proven(), "in again");
    assert!(read(&mut venue, &bridge, &listed(2)));
}

/// The trader accepts that the broker lists nothing: that is no fill.
#[test]
fn an_acknowledgement_is_no_proof_but_the_late_deal_is() {
    let (mut venue, bridge) = long_two();
    for _ in 0..2 {
        read(&mut venue, &bridge, &listed(0));
    }
    let revision = venue.reconcile().revision;
    venue.ack_reconcile(revision).expect("both shown twice");
    assert!(!read(&mut venue, &bridge, &listed(0)));
    let late = listed(0).deal(out(901, -2, "sl", MAGIC));
    read(&mut venue, &bridge, &late);
    assert!(read(&mut venue, &bridge, &listed(0)));
}

/// The list is one state behind a real close when the trader acknowledges:
/// nothing differs yet for him to accept, so nothing is moved.
#[test]
fn an_acknowledgement_of_nothing_leaves_a_real_close_proven() {
    let (mut venue, bridge) = long_two();
    let behind = listed(2).deal(out(901, -2, "client", 0));
    read(&mut venue, &bridge, &behind);
    let revision = venue.reconcile().revision;
    venue.ack_reconcile(revision).expect("the one shown");
    read(&mut venue, &bridge, &listed(0));
    assert!(read(&mut venue, &bridge, &listed(0)));
}

/// The trader accepts a difference while a deal or the list is late.
#[test]
fn an_acknowledged_difference_neither_hides_a_real_close_nor_makes_one() {
    // Closed, the list three states behind: each difference is accepted.
    let (mut venue, bridge) = long_two();
    let accept = |venue: &mut Mt5Venue| {
        let revision = venue.reconcile().revision;
        venue.ack_reconcile(revision).expect("shown twice");
        assert!(venue.reconcile().unacked().next().is_none());
    };
    let closed = listed(2).deal(out(901, -2, "client", 0));
    for state in [closed, listed(2), listed(2)] {
        read(&mut venue, &bridge, &state);
    }
    accept(&mut venue);
    for _ in 0..3 {
        read(&mut venue, &bridge, &listed(0));
    }
    accept(&mut venue);
    assert!(read(&mut venue, &bridge, &listed(0)), "it closed");

    // One of two taken off, its deal late, and then a wrong list.
    let (mut venue, bridge) = long_two();
    for _ in 0..3 {
        read(&mut venue, &bridge, &listed(1));
    }
    accept(&mut venue);
    let late = out(901, -1, "client", 0);
    read(&mut venue, &bridge, &listed(1).deal(late));
    for _ in 0..8 {
        assert!(!read(&mut venue, &bridge, &listed(0)), "one is open");
    }
}

/// Opened by an order sent here and closed between two states after a flat
/// start, it was never listed. One only added to, or opened by an order from
/// before, of which a part may be history, may still be open.
#[test]
fn a_position_seen_to_open_and_close_is_proven_closed() {
    for (sent, position, proven) in [(true, 900, true), (true, 899, false), (false, 900, false)] {
        let (mut venue, bridge) = connected();
        if sent {
            let _ = venue.submit(OrderIntent::market(Side::Buy, dec(2)));
            let asked = only(&bridge.take_sent(), "submit");
            let id = asked["id"].as_str().expect("an id");
            bridge.push(&reply(id, 10009, "done", 900));
            venue.poll();
        }
        let bought = deal(910, 900, position, "buy", "in", "expert", 2, 124_000);
        let mut sold = out(911, -2, "sl", MAGIC);
        sold["position_id"] = json!(position);
        let both = listed(0).deal(bought).deal(sold);
        read(&mut venue, &bridge, &both);
        let shown = read(&mut venue, &bridge, &listed(0));
        assert_eq!(shown, proven, "sent {sent}, position {position}");
    }
}

/// A part of the opening order was history already as the first list was wrong.
#[test]
fn the_rest_of_an_opening_order_does_not_prove_that_nothing_was_open() {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    let part = |ticket| deal(ticket, 900, 900, "buy", "in", "expert", 1, 124_000);
    bridge.push(&listed(0).deal(part(910)).line());
    venue.poll();
    venue.tick(0);
    read(&mut venue, &bridge, &listed(0).deal(part(911)));
    let mut sold = out(912, -1, "sl", MAGIC);
    sold["position_id"] = json!(900);
    read(&mut venue, &bridge, &listed(0).deal(sold));
    for _ in 0..3 {
        assert!(!read(&mut venue, &bridge, &listed(0)), "one is still open");
    }
}

/// After a start the first list may be the wrong one too.
#[test]
fn a_first_list_of_nothing_proves_nothing() {
    let (mut venue, bridge) = connected();
    for net in [0, 2, 0, 0] {
        assert!(!read(&mut venue, &bridge, &listed(net)), "{net} listed");
    }
}

#[test]
fn every_real_close_is_proven_by_its_deals() {
    for (name, reason, magic) in [
        ("from the app", "expert", MAGIC),
        ("by its stop", "sl", 0),
        ("by its target", "tp", 0),
        ("by hand at the terminal", "client", 0),
        ("by hand on a phone", "mobile", 0),
    ] {
        let (mut venue, bridge) = long_two();
        let closed = listed(0).deal(out(901, -2, reason, magic));
        read(&mut venue, &bridge, &closed);
        assert!(read(&mut venue, &bridge, &listed(0)), "{name}");
        assert!(venue.position().is_none(), "{name}");
    }
}

/// Turned before this session, a position has a new ticket; its deals still
/// name the first one.
#[test]
fn a_turned_positions_close_by_hand_is_proven_by_its_identifier() {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    let mut turned = listed(2);
    turned.positions[0]["ticket"] = json!(88);
    turned.positions[0]["identifier"] = json!(77);
    bridge.push(&turned.line());
    venue.poll();
    venue.tick(0);
    read(
        &mut venue,
        &bridge,
        &listed(0).deal(out(901, -2, "client", 0)),
    );
    assert!(read(&mut venue, &bridge, &listed(0)));
}

proptest! {
    /// Long 2, then adds, closes and turns at the exchange, with states between
    /// them that wrongly list nothing or lack the newest deals, and links that
    /// drop. Listed as gone and proven, it is gone; gone and all read, it is
    /// proven.
    #[test]
    fn proven_gone_is_gone(steps in prop::collection::vec((0..6_u8, 1..4_i64), 1..40)) {
        let (mut venue, bridge) = long_two();
        let (mut net, mut ticket) = (2_i64, 900);
        let (mut unsent, mut all) = (Vec::new(), Vec::new());
        for (step, size) in steps {
            match step {
                0 | 1 => {
                    // Off, or on: past zero it turns.
                    let signed = if (step == 0) == (net > 0) { -size } else { size };
                    ticket += 1;
                    let mut line = out(ticket, signed, "client", MAGIC);
                    let after = net + signed;
                    line["entry"] = json!(if net == 0 || net.signum() == signed.signum() {
                        "in"
                    } else if after.signum() == -net.signum() {
                        "inout"
                    } else {
                        "out"
                    });
                    net = after;
                    unsent.push(line.clone());
                    all.push(line);
                }
                2 | 3 => {
                    // Wrong when `2`: it lists nothing.
                    let mut state = listed(if step == 2 { 0 } else { net });
                    state.deals = std::mem::take(&mut unsent);
                    let proven = read(&mut venue, &bridge, &state);
                    let gone = venue.position().is_none();
                    prop_assert!(!(proven && gone) || net == 0, "{net} is open");
                }
                4 => {
                    read(&mut venue, &bridge, &listed(net));
                }
                _ => {
                    bridge.disconnect();
                    bridge.connect("bridge-1");
                    unsent.clone_from(&all);
                }
            }
        }
        // All read, it is closed at the terminal.
        for _ in 0..2 {
            let mut state = listed(net);
            state.deals = std::mem::take(&mut unsent);
            read(&mut venue, &bridge, &state);
        }
        let last = out(9_999, if net == 0 { -1 } else { -net }, "client", 0);
        let mut state = listed(0);
        state.deals = if net == 0 { Vec::new() } else { vec![last] };
        read(&mut venue, &bridge, &state);
        prop_assert!(read(&mut venue, &bridge, &listed(0)), "gone and all read");
    }
}
