//! The broker's own lines against the deal-booked book: a disagreement seen
//! in two states in a row blocks new entries until the trader acknowledges
//! it, while closes still go and nothing is patched into the book.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::machine::{ACCOUNT_UNREAD, BrokerCore, UNRECONCILED};
use quantick_broker_mt5::wire::EXEC_SCHEMA_VERSION;
use quantick_engine::Side;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent};
use serde_json::{Value, json};
use support::{AutoBroker, MAGIC, Snapshot, config, connected, dec, position, reply};

/// A core whose bridge said hello and pushed a flat first state, handed the
/// time just after.
fn ready() -> BrokerCore {
    let mut core = BrokerCore::new(config());
    let hello = json!({"type": "exec_hello", "schema": EXEC_SCHEMA_VERSION, "instance": "b"});
    core.on_line(&hello.to_string());
    push(&mut core, &Snapshot::new().line());
    core.on_clock(0);
    core.take_outbox();
    assert_eq!(core.entry_block(), None);
    core
}

fn push(core: &mut BrokerCore, line: &Value) -> Vec<VenueEvent> {
    core.on_line(&line.to_string())
}

fn push_twice(core: &mut BrokerCore, line: &Value) -> Vec<VenueEvent> {
    let mut events = push(core, line);
    events.extend(push(core, line));
    events
}

fn buy() -> OrderIntent {
    OrderIntent::market(Side::Buy, dec(1))
}

fn blocked() -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::Blocked(UNRECONCILED))]
}

/// The kinds of the mismatches the core holds now.
fn kinds(core: &BrokerCore) -> Vec<MismatchKind> {
    (core.unreconciled().iter())
        .map(|m| m.kind.clone())
        .collect()
}

/// Send a resting buy limit and have the bridge acknowledge it as `ticket`.
fn rest_limit(core: &mut BrokerCore, ticket: u64) {
    core.submit(OrderIntent::limit(Side::Buy, dec(1), dec(90)));
    let sent: Value = serde_json::from_str(&core.take_outbox()[0]).unwrap();
    push(
        core,
        &reply(sent["id"].as_str().unwrap(), 10008, "placed", ticket),
    );
}

#[test]
fn a_position_the_book_never_booked_blocks_entries_but_not_its_close() {
    let mut core = ready();
    let unbooked = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push(&mut core, &unbooked.line());
    assert_eq!(
        core.entry_block(),
        None,
        "one state is not a disagreement yet"
    );
    let events = push(&mut core, &unbooked.line());
    assert!(
        !(events.iter()).any(|e| matches!(e, VenueEvent::Closed { .. })),
        "no round trip invented"
    );
    let broker = dec(2);
    assert_eq!(
        kinds(&core),
        vec![MismatchKind::PositionUnbooked { broker }]
    );
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
    assert_eq!(core.submit(buy()), blocked());
    assert_eq!(core.close(CloseAmount::All), Vec::new());
    assert!(
        core.take_outbox()[0].contains("\"close\""),
        "the close goes"
    );
}

#[test]
fn a_request_in_flight_skips_the_comparison() {
    let mut core = ready();
    core.submit(OrderIntent::limit(Side::Buy, dec(1), dec(90)));
    let sent: Value = serde_json::from_str(&core.take_outbox()[0]).unwrap();
    let unbooked = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push_twice(&mut core, &unbooked.line());
    assert!(
        core.unreconciled().is_empty(),
        "not observed while in flight"
    );

    push(
        &mut core,
        &reply(sent["id"].as_str().unwrap(), 10008, "placed", 501),
    );
    let resting = unbooked.order(support::order(501, "buy", "limit", 1, 90, MAGIC));
    push(&mut core, &resting.line());
    assert!(
        core.unreconciled().is_empty(),
        "the skipped states never counted"
    );
    push(&mut core, &resting.line());
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
}

#[test]
fn an_account_the_bridge_could_not_read_blocks_entries() {
    let mut core = ready();
    let mut unread = Snapshot::new().line();
    unread["own_elsewhere_unknown"] = json!(true);
    push(&mut core, &unread);
    assert_eq!(core.entry_block(), Some(ACCOUNT_UNREAD));
    assert!(core.unreconciled().is_empty(), "never read as flat");
    push(&mut core, &Snapshot::new().line());
    assert_eq!(core.entry_block(), None);
}

#[test]
fn an_ack_holds_while_its_key_persists_and_a_new_key_blocks_again() {
    let mut core = ready();
    let mut elsewhere = Snapshot::new().line();
    elsewhere["own_elsewhere"] =
        json!([{"symbol": "WDOZ26", "net_volume": "1", "positions": 1, "orders": 0}]);
    push_twice(&mut core, &elsewhere);
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
    let keys: Vec<_> = core.unreconciled().iter().map(|m| m.key()).collect();
    core.ack_unreconciled(&keys);
    assert_eq!(core.entry_block(), None);
    push(&mut core, &elsewhere);
    assert_eq!(core.entry_block(), None, "sticky while it persists");

    let mut both = elsewhere.clone();
    both["positions"] = json!([position(9, "sell", 1, 100, MAGIC)]);
    push_twice(&mut core, &both);
    assert_eq!(core.unreconciled().len(), 2);
    assert_eq!(core.entry_block(), Some(UNRECONCILED), "a new key blocks");

    push(&mut core, &Snapshot::new().line());
    push_twice(&mut core, &elsewhere);
    assert_eq!(
        core.entry_block(),
        Some(UNRECONCILED),
        "a key that went dropped its ack"
    );
}

#[test]
fn an_order_the_broker_no_longer_holds_is_reported_as_a_ghost() {
    let mut core = ready();
    rest_limit(&mut core, 501);
    push_twice(&mut core, &Snapshot::new().line());
    match kinds(&core).as_slice() {
        [MismatchKind::OrderMissing(line)] => assert_eq!(line.ticket, 501),
        other => panic!("{other:?}"),
    }
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
}

#[test]
fn an_own_order_this_session_never_placed_stays_unknown_after_adoption() {
    let mut core = ready();
    let stray = Snapshot::new().order(support::order(777, "sell", "limit", 1, 110, MAGIC));
    push_twice(&mut core, &stray.line());
    assert_eq!(core.working_orders().len(), 1, "adopted and shown");
    match kinds(&core).as_slice() {
        [MismatchKind::OrderUnknown(line)] => assert_eq!(line.ticket, 777),
        other => panic!("{other:?}"),
    }
}

#[test]
fn agreeing_views_never_block() {
    let (mut venue, bridge) = connected();
    let mut broker = AutoBroker::new(100);
    venue.submit(buy());
    venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(90)));
    for _ in 0..3 {
        broker.settle(&bridge);
        venue.poll();
        assert!(venue.core().unreconciled().is_empty());
    }
    assert!(venue.core().book().position().is_some());
    assert_eq!(venue.core().working_orders().len(), 1);
    assert_eq!(venue.entry_block(), None);
}
