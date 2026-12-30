//! A demo and a real account may share login and server: the trade mode is
//! part of the account's name, and an unreadable one is no change of it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::MODE_UNREAD;
use quantick_broker_mt5::{Mt5Venue, TradeMode};
use quantick_engine::Side;
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    BrokerVenue, OrderIntent, TradeOrigin, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::Value;
use support::{
    LOGIN, MAGIC, Snapshot, account, connected, dec, log_in, notices, only, order, position, reply,
};

fn on(mode: &str) -> Snapshot {
    Snapshot::new().account(account(LOGIN, mode, "exchange"))
}

/// A long of 2 beside a resting sell stop of 1: a flatten cancels it first.
fn long(mode: &str) -> Snapshot {
    on(mode)
        .position(position(77, "buy", 2, 125_000, MAGIC))
        .order(order(501, "sell", "stop", 1, 124_500, MAGIC))
}

fn push(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> Vec<VenueEvent> {
    bridge.push(&state.line());
    venue.poll()
}

fn changed(events: &[VenueEvent]) -> bool {
    notices(events).contains(&VenueNotice::AccountChanged)
}

fn kinds(bridge: &FakeBridgeHandle) -> Vec<String> {
    let sent = bridge.take_sent();
    let kind = |line: &Value| line["type"].as_str().unwrap_or_default().to_owned();
    sent.iter().map(kind).collect()
}

#[test]
fn a_waiting_exit_of_a_demo_account_is_not_sent_to_the_real_one() {
    let (mut venue, bridge) = connected();
    push(&mut venue, &bridge, &long("demo"));
    venue.flatten();
    assert!(venue.core().exit_waits());
    bridge.take_sent();

    let events = log_in(&mut venue, &bridge, &long("real"));
    assert!(changed(&events), "{events:?}");
    assert!(!venue.core().exit_waits());
    for second in 1..10 {
        push(&mut venue, &bridge, &long("real"));
        venue.tick(second * 1_000);
    }
    let sent = kinds(&bridge);
    assert!(!sent.iter().any(|kind| kind == "close"), "{sent:?}");
}

#[test]
fn an_unreadable_mode_changes_no_account_and_loses_no_waiting_exit() {
    let (mut venue, bridge) = connected();
    push(&mut venue, &bridge, &long("demo"));
    venue.flatten();
    assert!(venue.core().exit_waits());

    for state in [long("unknown"), long("demo")] {
        let events = push(&mut venue, &bridge, &state);
        assert!(!changed(&events), "{events:?}");
        assert!(venue.core().exit_waits());
        let mode = venue.account().map(|facts| facts.trade_mode);
        assert_eq!(mode, Some(TradeMode::Demo));
    }
}

#[test]
fn a_mode_never_read_counts_as_real_and_not_as_demo() {
    for (then, other) in [("real", false), ("demo", true)] {
        let (mut venue, bridge) = support::venue();
        bridge.connect("bridge-1");
        venue.poll();
        push(&mut venue, &bridge, &on("unknown"));
        let mode = venue.account().map(|facts| facts.trade_mode);
        assert_eq!(mode, Some(TradeMode::Unknown), "{then}");
        bridge.take_sent();
        let events = push(&mut venue, &bridge, &on(then));
        assert_eq!(changed(&events), other, "{then}: {events:?}");
    }
}

#[test]
fn an_order_in_doubt_stays_with_its_own_account() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000)));
    let sent = only(&bridge.take_sent(), "submit");
    let id = sent["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10012, "timeout", 0));
    venue.poll();
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));

    push(&mut venue, &bridge, &on("unknown"));
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "unreadable");
    log_in(&mut venue, &bridge, &on("real"));
    assert_eq!(venue.entry_block(), None, "the real account");
    assert!(venue.core().doubt_on().is_some(), "not forgotten");
    log_in(&mut venue, &bridge, &on("demo"));
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "back on demo");
}

#[test]
fn an_unread_mode_refuses_an_entry_and_sends_a_close_that_names_the_last_one() {
    let (mut venue, bridge) = connected();
    push(&mut venue, &bridge, &on("demo"));
    push(&mut venue, &bridge, &on("unknown"));
    assert_eq!(venue.entry_block(), Some(MODE_UNREAD));
    bridge.take_sent();
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000)));
    assert_eq!(kinds(&bridge), Vec::<String>::new(), "no entry");
    push(&mut venue, &bridge, &long("unknown"));
    bridge.take_sent();
    venue.flatten();
    let sent = bridge.take_sent();
    assert_eq!(sent[0]["account"]["trade_mode"], "demo", "{sent:?}");
}

/// The exits kept as never carried out.
fn unsent(venue: &Mt5Venue) -> usize {
    let report = venue.core().reconcile_report();
    report
        .mismatches
        .iter()
        .filter(|line| line.is_unsent())
        .count()
}

#[test]
fn an_exit_not_sent_on_demo_stays_said_whatever_the_real_account_does() {
    let (mut venue, bridge) = connected();
    push(&mut venue, &bridge, &long("demo"));
    venue.flatten();
    let real = on("real").position(position(78, "buy", 2, 125_000, MAGIC));
    log_in(&mut venue, &bridge, &real);
    assert_eq!(unsent(&venue), 1, "dropped on demo");
    bridge.take_sent();
    venue.flatten();
    let sent = kinds(&bridge);
    assert_eq!(sent, ["close"], "the real account's own");
    assert_eq!(unsent(&venue), 1, "a close on real is not the demo's");
    push(&mut venue, &bridge, &on("real"));
    assert_eq!(unsent(&venue), 1, "flat on real says nothing of demo");
}

/// The mode last read of a login and server, with another login between.
#[test]
fn an_unreadable_mode_after_another_login_is_still_the_last_one_read() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000)));
    let sent = only(&bridge.take_sent(), "submit");
    let id = sent["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10012, "timeout", 0));
    venue.poll();
    let other = Snapshot::new().account(account(LOGIN + 1, "demo", "exchange"));
    log_in(&mut venue, &bridge, &other);
    log_in(&mut venue, &bridge, &on("unknown"));
    let mode = venue.account().map(|facts| facts.trade_mode);
    assert_eq!(mode, Some(TradeMode::Demo));
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
}

/// A close with no answer, sent before any mode was read, is warned of before a
/// second one on the account then read.
#[test]
fn an_unclear_close_sent_before_the_mode_was_read_holds_the_account_read() {
    let (mut venue, bridge) = support::venue();
    bridge.connect("bridge-1");
    venue.poll();
    let held = |mode| on(mode).position(position(77, "buy", 2, 125_000, MAGIC));
    push(&mut venue, &bridge, &held("unknown"));
    venue.tick(0);
    bridge.take_sent();
    venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let sent = only(&bridge.take_sent(), "close");
    let id = sent["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10012, "timeout", 0));
    venue.poll();

    log_in(&mut venue, &bridge, &held("demo"));
    bridge.take_sent();
    venue.flatten_by_hand(&TradeOrigin::Trader, &[]);
    let sent = kinds(&bridge);
    assert!(!sent.iter().any(|kind| kind == "close"), "{sent:?}");
}
