//! What is left of a resting order that fills in parts between two reads.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_engine::Side;
use quantick_trading::{OrderIntent, TradingVenue};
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
