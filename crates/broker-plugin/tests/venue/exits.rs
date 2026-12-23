//! Ways out: close, flatten and the kill switch, and what holds them back.

use quantick_broker_plugin::machine::{
    CLOSE_PENDING, ENTRIES_BLOCKED, FLATTEN_PENDING, POSITION_UNKNOWN, UNANSWERED_MS,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    EntryGate, HostToPluginMsg, OrderRole, OrderSide, OrderStatus, PluginToHostMsg,
};
use quantick_trading::broker::KillBridge;
use quantick_trading::{
    BrokerVenue, CloseAmount, ExitReason, OrderId, OrderIntent, RejectReason, TradingVenue,
    VenueEvent,
};

use crate::rig::{
    OTHER_CHART, PRICE, Rig, blocked, config, dec, foreign, gate, position, report, unattributed,
    unknowns,
};

/// The flatten's own close, all filled at `price`.
fn flatten_close(price: i64) -> quantick_plugin_protocol::OrderReport {
    let mut row = foreign(Some(OrderRole::Close), OrderStatus::Filled, 2);
    row.avg_price = Some(dec(price));
    row
}

fn closed(events: &[VenueEvent]) -> Vec<(rust_decimal::Decimal, ExitReason)> {
    let trade = |event: &VenueEvent| match event {
        VenueEvent::Closed { trade, .. } => Some((trade.pnl_points, trade.exit_reason)),
        _ => None,
    };
    events.iter().filter_map(trade).collect()
}

#[test]
fn quick_closes_never_add_up_to_more_than_is_open() {
    let mut rig = Rig::long(3);
    assert!(rig.venue.close(CloseAmount::Partial(dec(2))).is_empty());
    assert!(rig.venue.close(CloseAmount::All).is_empty());
    assert_eq!(rig.venue.close(CloseAmount::All), blocked(CLOSE_PENDING));
    let sent = rig.placed();
    let sizes: Vec<_> = sent.iter().map(|o| (o.role, o.side, o.quantity)).collect();
    let close = |quantity| (OrderRole::Close, OrderSide::Sell, dec(quantity));
    assert_eq!(sizes, [close(2), close(1)]);

    // The position moves before the fill is reported: still counted once.
    rig.moved_to(1);
    assert_eq!(rig.venue.close(CloseAmount::All), blocked(CLOSE_PENDING));
    // Unanswered, a close may still execute: it goes on counting.
    rig.after(UNANSWERED_MS);
    assert_eq!(rig.venue.close(CloseAmount::All), blocked(CLOSE_PENDING));
    assert!(rig.placed().is_empty());

    let events = rig.order(report(&sent[0], OrderStatus::Filled, 2, PRICE + 10));
    assert_eq!(closed(&events), [(dec(20), ExitReason::Manual)]);
    rig.order(report(&sent[1], OrderStatus::Cancelled, 0, 0));
    assert!(rig.venue.close(CloseAmount::All).is_empty());
    assert_eq!(rig.placed()[0].quantity, dec(1), "what was left open");
}

#[test]
fn a_market_entry_against_the_position_counts_as_closing_it() {
    let mut rig = Rig::long(1);
    rig.submit(OrderIntent::market(Side::Sell, dec(1)));
    assert_eq!(rig.venue.close(CloseAmount::All), blocked(CLOSE_PENDING));
}

#[test]
fn a_close_without_a_sure_position_says_so_and_leaves_the_flatten() {
    let mut inferred = position(2);
    inferred.inferred = true;
    let mut lagging = position(0);
    lagging.avg_price = None;
    for (name, said) in [("inferred", inferred), ("not agreed", lagging)] {
        let mut rig = Rig::long(2);
        rig.say(PluginToHostMsg::PositionReport(said));
        let answer = rig.venue.close(CloseAmount::All);
        assert_eq!(answer, blocked(POSITION_UNKNOWN), "{name}");
        assert!(rig.placed().is_empty(), "{name}");
        assert!(rig.venue.flatten().is_empty(), "{name}");
        assert_eq!(rig.flattens(), 1, "{name}");
    }
    // A new session that has not shown the position yet.
    let mut rig = Rig::long(2);
    rig.reconnect();
    assert_eq!(rig.venue.close(CloseAmount::All), blocked(POSITION_UNKNOWN));
    rig.venue.flatten();
    assert_eq!(rig.flattens(), 1);
}

#[test]
fn nothing_that_blocks_an_entry_blocks_a_way_out() {
    type Block = (&'static str, fn(&mut Rig));
    let blocks: [Block; 5] = [
        ("status", |rig| {
            rig.say(gate(EntryGate::Blocked, Some("Not now.")));
            assert_eq!(rig.venue.entry_block(), Some(ENTRIES_BLOCKED));
            assert_eq!(rig.venue.status_line(), Some("Not now."));
        }),
        ("unknown order", |rig| {
            rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 500)));
            rig.after(UNANSWERED_MS);
        }),
        ("foreign order", |rig| {
            rig.order(foreign(None, OrderStatus::Working, 0));
        }),
        ("expired map", |rig| {
            rig.now_ms = 10_000;
            rig.poll();
            rig.after(0);
        }),
        ("price gap", |rig| {
            rig.say(crate::rig::quote(PRICE * 2));
        }),
    ];
    for (name, block) in blocks {
        let mut config = config();
        config.max_price_gap_percent = Some(dec(1));
        let mapped = config.symbols.get_mut(crate::rig::CHART).unwrap();
        mapped.until_ms = Some(10_000);
        let mut rig = Rig::open(config, &[], 2);
        rig.say(crate::rig::quote(PRICE));
        let resting = rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 100)));
        rig.order(report(&resting, OrderStatus::Working, 0, 0));
        block(&mut rig);
        rig.sent();
        assert!(rig.venue.entry_block().is_some(), "{name}");
        let entry = rig.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
        assert!(matches!(entry[..], [VenueEvent::Rejected(_)]), "{name}");

        assert!(rig.venue.cancel(OrderId(1)).is_empty(), "{name}");
        let close = rig.venue.close(CloseAmount::Partial(dec(1)));
        assert!(close.is_empty(), "{name}: {close:?}");
        assert!(rig.venue.flatten().is_empty(), "{name}");
        let kinds: Vec<_> = (rig.sent().iter())
            .map(|m| match m {
                HostToPluginMsg::OrderCancel { .. } => "cancel",
                HostToPluginMsg::OrderPlace(o) if o.role == OrderRole::Close => "close",
                HostToPluginMsg::Flatten { .. } => "flatten",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["cancel", "close", "flatten"], "{name}");
    }
}

#[test]
fn a_flatten_is_repeated_only_after_a_later_snapshot_shows_nothing_closing() {
    let mut rig = Rig::long(2);
    assert!(rig.venue.flatten().is_empty());
    let again = |rig: &mut Rig, when: &str| {
        assert_eq!(rig.venue.flatten(), blocked(FLATTEN_PENDING), "{when}");
        assert_eq!(rig.venue.close(CloseAmount::All), blocked(FLATTEN_PENDING));
        assert_eq!(rig.venue.entry_block(), Some(FLATTEN_PENDING), "{when}");
        assert_eq!(rig.flattens(), 1, "{when}");
    };
    again(&mut rig, "just sent");
    // Taken while the plugin was still carrying it out.
    rig.snapshot(&[], 2);
    again(&mut rig, "snapshot before its answer");
    rig.moved_to(2);
    again(&mut rig, "a position report");

    let request = rig.last_request();
    rig.result(request, true);
    again(&mut rig, "answered, no snapshot since");
    rig.answer(&[], position(2), false);
    again(&mut rig, "incomplete snapshot");
    let working = foreign(Some(OrderRole::Close), OrderStatus::Working, 0);
    rig.next_snapshot(&[working], 2);
    again(&mut rig, "its close is at work");

    let events = rig.next_snapshot(&[], 2);
    assert!(
        matches!(events[..], [VenueEvent::Rejected(_)]),
        "still open, and said: {events:?}"
    );
    rig.after(10);
    assert_eq!(rig.flattens(), 1, "never on its own");
    assert!(rig.venue.flatten().is_empty());
    assert_eq!(rig.flattens(), 2, "the trader's second press goes");
}

#[test]
fn a_reconnect_never_repeats_a_flatten_and_its_snapshot_settles_it() {
    let mut rig = Rig::long(2);
    rig.venue.flatten();
    rig.reconnect();
    assert_eq!(rig.venue.flatten(), blocked(FLATTEN_PENDING));
    let events = rig.snapshot(&[], 0);
    assert_eq!(rig.flattens(), 1);
    assert_eq!((rig.net(), rig.venue.entry_block()), (0, None));
    let [reason] = &unattributed(&events)[..] else {
        panic!("{events:?}");
    };
    assert!(reason.starts_with("the flatten"), "{reason}");
}

#[test]
fn a_move_to_zero_under_a_flatten_is_its_result() {
    let mut rig = Rig::long(2);
    rig.venue.flatten();
    let request = rig.last_request();
    // The position first, its order after: no order of the trader's or of
    // anyone else's explains the move until then.
    let early = rig.moved_to(0);
    assert!(early.is_empty(), "{early:?}");
    let events = rig.order(flatten_close(PRICE - 10));
    assert_eq!(closed(&events), [(dec(-20), ExitReason::Manual)]);
    assert_eq!(rig.venue.foreign_counts(), (0, 0));
    assert!(rig.order(flatten_close(PRICE - 10)).is_empty(), "repeated");
    rig.result(request, true);
    let events = rig.snapshot(&[], 0);
    assert!(events.is_empty(), "nothing left to explain: {events:?}");
    assert_eq!((rig.net(), rig.venue.entry_block()), (0, None));
}

#[test]
fn halt_latches_flattens_once_and_resume_is_the_traders() {
    let mut rig = Rig::long(2);
    rig.venue.halt();
    rig.venue.halt();
    assert_eq!(rig.flattens(), 1);
    let kill = KillBridge {
        halted: true,
        durable: Some(false),
        ..KillBridge::default()
    };
    assert_eq!(rig.venue.kill_bridge(), kill);
    let entry = rig.venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    assert_eq!(entry, [VenueEvent::Rejected(RejectReason::KillHalted)]);
    let events = rig.order(flatten_close(PRICE));
    assert_eq!(closed(&events), [(dec(0), ExitReason::KillSwitch)]);
    rig.venue.resume();
    assert!(!rig.venue.halted());
}

#[test]
fn a_halt_without_a_link_sweeps_once_when_it_is_back() {
    for resumed in [false, true] {
        let mut rig = Rig::long(2);
        rig.plugin.disconnect();
        rig.poll();
        rig.venue.halt();
        if resumed {
            rig.venue.resume();
        }
        rig.connect();
        let expected = usize::from(!resumed);
        assert_eq!(rig.flattens(), expected, "resumed {resumed}, no snapshot");
        rig.snapshot(&[], 2);
        rig.reconnect();
        rig.snapshot(&[], 2);
        assert_eq!(rig.flattens(), expected, "never again on its own");
    }
}

#[test]
fn a_halt_reaches_what_was_left_on_another_chart() {
    let mut rig = Rig::long(2);
    rig.venue.set_symbol(OTHER_CHART);
    assert_eq!(rig.net(), 0);
    rig.venue.halt();
    let symbols: Vec<_> = (rig.sent().into_iter())
        .filter_map(|m| match m {
            HostToPluginMsg::Flatten { symbol, .. } => Some(symbol),
            _ => None,
        })
        .collect();
    assert_eq!(symbols, [crate::rig::OTHER, crate::rig::SYMBOL]);
}

#[test]
fn a_silent_close_is_unknown_once_and_never_sent_again() {
    let mut rig = Rig::long(1);
    rig.venue.close(CloseAmount::All);
    assert_eq!(rig.placed().len(), 1);
    assert_eq!(unknowns(&rig.after(UNANSWERED_MS)), 1);
    rig.reconnect();
    rig.snapshot(&[], 1);
    assert!(rig.placed().is_empty());
}
