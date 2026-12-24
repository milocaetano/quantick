//! What is left of a resting order that fills in parts between two reads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_engine::Side;
use quantick_trading::{CloseAmount, OrderIntent, TradingVenue};
use serde_json::json;
use support::{MAGIC, Snapshot, connected, deal, dec, only, order, position, reply};

/// The bridge reads the orders, one contract of two fills, it reads the
/// deals. The other fills, and the account is closed: no order is left.
#[test]
fn an_order_filled_during_a_read_is_not_listed_once_it_is_whole() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::limit(Side::Buy, dec(2), dec(124_000)));
    let id = only(&bridge.take_sent(), "submit")["id"].clone();
    bridge.push(&reply(id.as_str().unwrap(), 10008, "placed", 501));
    let resting = order(501, "buy", "limit", 2, 124_000, MAGIC);
    bridge.push(&Snapshot::new().order(resting.clone()).line());
    venue.poll();
    let first = deal(901, 501, 501, "buy", "in", "expert", 1, 124_000);
    bridge.push(&Snapshot::new().order(resting).deal(first).line());
    venue.poll();
    let second = deal(902, 501, 501, "buy", "in", "expert", 1, 124_000);
    let long = position(501, "buy", 2, 124_000, MAGIC);
    let whole = Snapshot::new().position(long.clone()).deal(second);
    bridge.push(&whole.closed(501, "filled").line());
    venue.poll();
    bridge.push(&Snapshot::new().position(long).line());
    venue.poll();
    let out = deal(903, 700, 501, "sell", "out", "expert", 2, 124_000);
    bridge.push(&Snapshot::new().deal(out).line());
    for _ in 0..5 {
        venue.poll();
        bridge.push(&Snapshot::new().line());
    }
    venue.poll();
    assert_eq!(venue.position(), None, "flat");
    assert!(
        venue.working_orders().is_empty(),
        "nothing rests: {:?}",
        venue.working_orders()
    );
    assert!(venue.is_idle());
}

/// The other way round: the list already shows what is left and the deal comes
/// one state later. What still rests is shown whole again.
#[test]
fn a_late_deal_does_not_take_a_fill_off_an_order_twice() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::limit(Side::Buy, dec(3), dec(124_000)));
    let id = only(&bridge.take_sent(), "submit")["id"].clone();
    bridge.push(&reply(id.as_str().unwrap(), 10008, "placed", 501));
    let left = order(501, "buy", "limit", 2, 124_000, MAGIC);
    let long = position(501, "buy", 1, 124_000, MAGIC);
    let listed = Snapshot::new().order(left).position(long);
    let late = deal(901, 501, 501, "buy", "in", "expert", 1, 124_000);
    for state in [listed.clone(), listed.clone().deal(late), listed] {
        bridge.push(&state.line());
        venue.poll();
    }
    assert_eq!(venue.working_orders()[0].quantity, dec(2));
}

/// Limit 2, one filled. The list shows the one left before the deal is
/// written, then beside it, then alone: in each state it is shown, and a
/// Flatten cancels it.
#[test]
fn what_is_left_of_an_order_stays_until_the_broker_drops_it() {
    for earlier_session in [false, true] {
        for pressed in 0..3 {
            let (mut venue, bridge) = connected();
            if !earlier_session {
                venue.submit(OrderIntent::limit(Side::Buy, dec(2), dec(124_000)));
                let id = only(&bridge.take_sent(), "submit")["id"].clone();
                bridge.push(&reply(id.as_str().unwrap(), 10008, "placed", 501));
            }
            let whole = order(501, "buy", "limit", 2, 124_000, MAGIC);
            bridge.push(&Snapshot::new().order(whole).line());
            venue.poll();
            let left = order(501, "buy", "limit", 1, 124_000, MAGIC);
            let long = position(501, "buy", 1, 124_000, MAGIC);
            let listed = Snapshot::new().order(left).position(long);
            let late = deal(901, 501, 501, "buy", "in", "expert", 1, 124_000);
            let states = [listed.clone(), listed.clone().deal(late), listed];
            for state in &states[..=pressed] {
                bridge.push(&state.line());
                venue.poll();
                let shown = venue.working_orders();
                assert_eq!(shown.len(), 1, "earlier {earlier_session}, {pressed}");
                assert_eq!(shown[0].quantity, dec(1));
            }
            venue.flatten();
            let cancel = only(&bridge.take_sent(), "cancel");
            assert_eq!(cancel["order"], 501);
        }
    }
}

/// An order of an earlier session fills in two parts, each deal in time: it
/// is gone with the state that no longer lists it.
#[test]
fn an_order_of_an_earlier_session_goes_once_it_is_whole() {
    let (mut venue, bridge) = connected();
    let resting = order(501, "buy", "limit", 2, 124_000, MAGIC);
    bridge.push(&Snapshot::new().order(resting.clone()).line());
    venue.poll();
    // Read before the fill whose deal it stands beside.
    let first = deal(901, 501, 501, "buy", "in", "expert", 1, 124_000);
    bridge.push(&Snapshot::new().order(resting).deal(first).line());
    venue.poll();
    assert_eq!(venue.working_orders().len(), 1);
    let second = deal(902, 501, 501, "buy", "in", "expert", 1, 124_000);
    let long = position(501, "buy", 2, 124_000, MAGIC);
    bridge.push(&Snapshot::new().position(long).deal(second).line());
    venue.poll();
    assert!(venue.working_orders().is_empty());
}

/// Long 3 with a limit to sell 3, one of it filled. Flatten is pressed while
/// that deal is not read yet, or in the state that brings it, and the rest of
/// the limit fills before its cancel: nothing opens the other side.
#[test]
fn a_flatten_beside_a_late_deal_does_not_end_on_the_other_side() {
    for late in [false, true] {
        let (mut venue, bridge) = connected();
        let long = |volume| position(77, "buy", volume, 124_000, MAGIC);
        let sell = |volume| order(501, "sell", "limit", volume, 124_100, MAGIC);
        let sold = |ticket, volume| {
            let entry = "out";
            deal(ticket, 501, 77, "sell", entry, "expert", volume, 124_100)
        };
        let bought = deal(900, 77, 77, "buy", "in", "expert", 3, 124_000);
        bridge.push(&Snapshot::new().position(long(3)).deal(bought).line());
        venue.poll();
        venue.submit(OrderIntent::limit(Side::Sell, dec(3), dec(124_100)));
        let id = only(&bridge.take_sent(), "submit")["id"].clone();
        bridge.push(&reply(id.as_str().unwrap(), 10008, "placed", 501));
        // The position is read first: here from before the fill.
        let early = Snapshot::new().position(long(3)).order(sell(2));
        bridge.push(&early.line());
        venue.poll();
        if late {
            let state = Snapshot::new().position(long(2)).order(sell(2));
            bridge.push(&state.deal(sold(901, 1)).line());
            venue.poll();
        }
        venue.flatten();
        let sent = bridge.take_sent();
        let cancel = only(&sent, "cancel")["id"].clone();
        assert!(
            sent.iter().all(|line| line["type"] != "close"),
            "the limit may still take all of it, late {late}: {sent:?}"
        );
        bridge.push(&reply(cancel.as_str().unwrap(), 10013, "gone", 501));
        let mut flat = Snapshot::new().deal(sold(902, 2)).closed(501, "filled");
        if !late {
            flat = flat.deal(sold(901, 1));
        }
        bridge.push(&flat.line());
        for _ in 0..3 {
            venue.poll();
            bridge.push(&Snapshot::new().line());
        }
        venue.poll();
        assert_eq!(venue.position(), None);
        assert!(venue.working_orders().is_empty() && !venue.core().exit_waits());
        assert!(
            bridge
                .take_sent()
                .iter()
                .all(|line| line["type"] != "close")
        );
    }
}

/// The answer to a limit is lost and the broker lists it after all: a Flatten
/// that still waits cancels it, a plain close leaves it.
#[test]
fn a_waiting_flatten_cancels_an_order_that_turns_up() {
    for flatten in [true, false] {
        let (mut venue, bridge) = connected();
        let long = position(77, "buy", 1, 124_000, MAGIC);
        let held = Snapshot::new().position(long);
        let bought = deal(900, 77, 77, "buy", "in", "expert", 1, 124_000);
        bridge.push(&held.clone().deal(bought).line());
        venue.poll();
        venue.submit(OrderIntent::limit(Side::Sell, dec(1), dec(124_100)));
        let id = only(&bridge.take_sent(), "submit")["id"].clone();
        if flatten {
            venue.flatten();
        } else {
            venue.close(CloseAmount::All);
        }
        assert!(venue.core().exit_waits());
        bridge.push(&json!({
            "type": "reply", "id": id, "retcode": null, "unknown": true,
            "error": "never received: not executed",
        }));
        venue.poll();
        bridge.take_sent();
        let resting = order(501, "sell", "limit", 1, 124_100, MAGIC);
        bridge.push(&held.order(resting).line());
        venue.poll();
        let sent = bridge.take_sent();
        let cancels = sent.iter().filter(|line| line["type"] == "cancel").count();
        assert_eq!(cancels, usize::from(flatten), "{sent:?}");
        assert_eq!(venue.core().exit_waits(), flatten);
    }
}
