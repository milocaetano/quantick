//! The broker's own lines against the deal-booked book: a disagreement seen
//! in two states in a row is reported, never patched into the book, and
//! blocks entries until the trader acknowledges it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::machine::BrokerCore;
use quantick_broker_mt5::wire::EXEC_SCHEMA_VERSION;
use quantick_engine::Side;
use quantick_trading::reconcile::{ACCOUNT_UNREAD, MismatchKind, UNRECONCILED};
use quantick_trading::{OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice};
use serde_json::{Value, json};
use support::{AutoBroker, MAGIC, SYMBOL, Snapshot, config, connected, deal, dec, position, reply};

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
fn a_position_the_book_never_booked_is_reported_once_it_persists() {
    let mut core = ready();
    let unbooked = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push(&mut core, &unbooked.line());
    assert!(
        core.unreconciled().is_empty(),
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
    assert!(core.unreconciled_unacked());
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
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
    assert_eq!(core.unreconciled().len(), 1);
}

#[test]
fn a_skip_resets_the_debounce() {
    let mut core = ready();
    let unbooked = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push(&mut core, &unbooked.line());
    core.submit(OrderIntent::limit(Side::Buy, dec(1), dec(90)));
    let sent: Value = serde_json::from_str(&core.take_outbox()[0]).unwrap();
    push(&mut core, &unbooked.line());
    push(
        &mut core,
        &reply(sent["id"].as_str().unwrap(), 10008, "placed", 501),
    );
    let resting = unbooked.order(support::order(501, "buy", "limit", 1, 90, MAGIC));
    push(&mut core, &resting.line());
    assert!(
        core.unreconciled().is_empty(),
        "seen either side of a skip is not seen twice in a row"
    );
}

#[test]
fn an_account_the_bridge_could_not_read_is_reported_unread() {
    let mut core = ready();
    let mut unread = Snapshot::new().line();
    unread["own_elsewhere_unknown"] = json!(true);
    push_twice(&mut core, &unread);
    assert!(core.account_unread());
    assert!(core.unreconciled().is_empty(), "never compared as flat");
    assert_eq!(core.entry_block(), Some(ACCOUNT_UNREAD));
    assert!(core.reconcile_report().account_unread && core.reconcile_report().paused);
    push(&mut core, &Snapshot::new().line());
    assert!(!core.account_unread());
}

/// Logged in and unable to list the symbol: the position stands, no fill is
/// lost, and entries wait.
#[test]
fn a_state_the_terminal_could_not_read_closes_nothing() {
    let mut core = ready();
    let long = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push(&mut core, &long.line());
    let mut unread = Snapshot::new().line();
    unread["unread"] = json!(true);
    unread["unknown_closes"] =
        json!([{"order": 501, "symbol": SYMBOL}, {"order": 0, "symbol": SYMBOL}]);
    let told =
        [Some(501), None].map(|order| VenueEvent::Notice(VenueNotice::CloseUnknown { order }));
    assert_eq!(push(&mut core, &unread), told);
    let open = core.book().position().expect("still long");
    assert_eq!(open.quantity, dec(2));
    assert_eq!(core.entry_block(), Some(ACCOUNT_UNREAD));
    let appeared = |net| {
        let order = Some(501);
        VenueEvent::Notice(VenueNotice::CloseAppeared { order, net })
    };
    let foreign = Snapshot::new().position(position(8, "sell", 1, 100, MAGIC + 1));
    for (state, symbol, net) in [
        (&foreign, SYMBOL, None),
        (&long, "WDOZ26", None),
        (&long, SYMBOL, Some(dec(2))),
    ] {
        let mut late = state.line();
        late["late_closes"] = json!([{"order": 501, "symbol": symbol}]);
        assert!(push(&mut core, &late).contains(&appeared(net)), "{symbol}");
    }
    assert_ne!(core.entry_block(), Some(ACCOUNT_UNREAD));
    push(&mut core, &Snapshot::new().line());
    assert!(
        core.book().position().is_none(),
        "a real empty state is a close"
    );
}

/// Acknowledge what the core reports now.
fn ack(core: &mut BrokerCore) -> Result<(), &'static str> {
    let revision = core.reconcile_report().revision;
    core.ack_reconcile(revision)
}

#[test]
fn own_exposure_elsewhere_is_reported_but_never_blocks_or_needs_an_ack() {
    let mut core = ready();
    let mut elsewhere = Snapshot::new().line();
    elsewhere["own_elsewhere"] =
        json!([{"symbol": "WDOZ26", "net_volume": "1", "positions": 1, "orders": 0}]);
    push_twice(&mut core, &elsewhere);
    assert_eq!(core.unreconciled().len(), 1, "reported");
    assert_eq!(core.entry_block(), None, "the trader's own, never a block");
    assert_eq!(
        core.reconcile_report().unacked().count(),
        0,
        "nothing to journal"
    );
}

#[test]
fn an_ack_on_an_unknown_order_survives_a_pause_and_a_new_key_blocks_again() {
    let mut core = ready();
    let stray = Snapshot::new().order(support::order(777, "sell", "limit", 1, 110, MAGIC));
    push_twice(&mut core, &stray.line());
    assert_eq!(core.entry_block(), Some(UNRECONCILED));
    ack(&mut core).unwrap();
    assert_eq!(core.entry_block(), None);

    core.submit(OrderIntent::limit(Side::Buy, dec(1), dec(90)));
    let sent: Value = serde_json::from_str(&core.take_outbox()[0]).unwrap();
    push_twice(&mut core, &stray.line());
    assert!(core.reconcile_report().paused, "in flight");
    push(
        &mut core,
        &reply(sent["id"].as_str().unwrap(), 10008, "placed", 501),
    );
    let both = stray.order(support::order(501, "buy", "limit", 1, 90, MAGIC));
    for _ in 0..3 {
        push(&mut core, &both.line());
        assert!(!core.unreconciled_unacked(), "no re-block");
    }
    assert_eq!(
        core.reconcile_report().unacked().count(),
        0,
        "no second row"
    );

    let more = both.order(support::order(778, "sell", "limit", 1, 111, MAGIC));
    push_twice(&mut core, &more.line());
    assert!(core.unreconciled_unacked(), "a new key is unacked");
}

#[test]
fn an_ack_of_a_stale_revision_is_refused_and_a_fresh_one_acks_what_was_shown() {
    let mut core = ready();
    let stray = Snapshot::new().order(support::order(777, "sell", "limit", 1, 110, MAGIC));
    push_twice(&mut core, &stray.line());
    let seen = core.reconcile_report().revision;
    let more = stray.order(support::order(778, "sell", "limit", 1, 111, MAGIC));
    push_twice(&mut core, &more.line());
    let refused = core.ack_reconcile(seen);
    assert_eq!(refused, Err("the mismatches changed since they were shown"));
    assert!(core.unreconciled_unacked(), "nothing acked");
    let report = core.reconcile_report();
    core.ack_reconcile(report.revision).unwrap();
    assert_eq!(
        core.reconcile_report().acked,
        report.mismatches,
        "what was shown"
    );
}

#[test]
fn an_ack_while_a_close_deal_lands_in_a_paused_state_is_refused() {
    let mut core = long_one();
    push_twice(
        &mut core,
        &Snapshot::new()
            .position(position(9, "buy", 2, 100, MAGIC))
            .line(),
    );
    let seen = core.reconcile_report().revision;
    let _ = core.flatten();
    assert_eq!(core.take_outbox().len(), 1, "a close in flight");
    let mut closed = deal(602, 502, 9, "sell", "out", "sl", 1, 95);
    closed["magic"] = json!(0);
    push(
        &mut core,
        &Snapshot::new()
            .deal(closed)
            .position(position(9, "buy", 1, 100, MAGIC))
            .line(),
    );
    let refused = core.ack_reconcile(seen);
    assert_eq!(
        refused,
        Err("the broker view is settling - acknowledge again in a moment")
    );
    assert!(core.unreconciled_unacked(), "nothing acked");
}

/// A core holding one own long of 1 on ticket 9, booked from its deal.
fn long_one() -> BrokerCore {
    let mut core = ready();
    let opened = Snapshot::new()
        .deal(deal(601, 501, 9, "buy", "in", "expert", 1, 100))
        .position(position(9, "buy", 1, 100, MAGIC));
    push_twice(&mut core, &opened.line());
    assert!(core.unreconciled().is_empty());
    core
}

#[test]
fn an_ack_covers_the_numbers_not_only_the_key() {
    let mut core = long_one();
    let grown = |volume| Snapshot::new().position(position(9, "buy", volume, 100, MAGIC));
    push_twice(&mut core, &grown(2).line());
    ack(&mut core).unwrap();
    assert!(!core.unreconciled_unacked());
    push(&mut core, &grown(3).line());
    let (broker, local) = (dec(3), dec(2));
    assert_eq!(
        kinds(&core),
        vec![MismatchKind::QtyDiffers { broker, local }],
        "the ack re-based the book by the broker's delta of 1"
    );
    assert!(core.unreconciled_unacked(), "a bigger gap is unacked again");
}

#[test]
fn a_stop_deal_after_its_position_left_still_moves_the_booked_net() {
    let mut core = long_one();
    push(&mut core, &Snapshot::new().line());
    let mut stopped = deal(602, 502, 9, "sell", "out", "sl", 1, 95);
    stopped["magic"] = json!(0);
    let events = push(&mut core, &Snapshot::new().deal(stopped).line());
    let close = VenueNotice::UnattributedClose {
        side: Side::Sell,
        volume: dec(1),
        price: dec(95),
        reason: "sl".to_owned(),
        pnl_points: Some(dec(-5)),
    };
    assert!(events.contains(&VenueEvent::Notice(close)), "{events:?}");
    assert!(
        !(events.iter()).any(|e| matches!(e, VenueEvent::Closed { .. })),
        "no round trip invented"
    );
    push(&mut core, &Snapshot::new().line());
    assert!(
        core.unreconciled().is_empty(),
        "no position missing persists"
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
    assert!(core.unreconciled_unacked());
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

#[test]
fn entries_wait_on_an_unacked_mismatch_while_a_close_still_goes() {
    let mut core = long_one();
    push_twice(
        &mut core,
        &Snapshot::new()
            .position(position(9, "buy", 2, 100, MAGIC))
            .line(),
    );
    let blocked = VenueEvent::Rejected(RejectReason::Blocked(UNRECONCILED));
    assert_eq!(core.submit(buy()), vec![blocked]);
    assert!(core.take_outbox().is_empty(), "nothing sent");
    let _ = core.flatten();
    assert_eq!(core.take_outbox().len(), 1, "the close goes");
}

#[test]
fn the_traders_ack_journals_an_adjustment_and_rebases_the_book() {
    let mut core = ready();
    let unbooked = Snapshot::new().position(position(9, "buy", 2, 100, MAGIC));
    push_twice(&mut core, &unbooked.line());
    let report = core.reconcile_report();
    let broker = dec(2);
    assert_eq!(
        report.mismatches[0].kind,
        MismatchKind::PositionUnbooked { broker }
    );
    assert!(report.acked.is_empty());
    let read = serde_json::to_value(&report).unwrap();
    assert_eq!(
        read["mismatches"][0]["kind"],
        json!({"position_unbooked": {"broker": "2"}})
    );
    assert_eq!(
        (
            read["mismatches"][0]["ticket"].clone(),
            read["paused"].clone()
        ),
        (json!(9), json!(false))
    );
    ack(&mut core).unwrap();
    ack(&mut core).unwrap();
    assert_eq!(core.entry_block(), None, "entries go again");
    let report = core.reconcile_report();
    assert_eq!(report.acked, report.mismatches);
    let grown = Snapshot::new()
        .deal(deal(601, 501, 9, "buy", "in", "expert", 1, 101))
        .position(position(9, "buy", 3, 100, MAGIC));
    push_twice(&mut core, &grown.line());
    assert!(
        core.unreconciled().is_empty(),
        "the next own trade churns no key"
    );
}

#[test]
fn own_exposure_in_the_first_state_is_named_once() {
    let mut core = BrokerCore::new(config());
    let hello = json!({"type": "exec_hello", "schema": EXEC_SCHEMA_VERSION, "instance": "b"});
    core.on_line(&hello.to_string());
    let held = Snapshot::new().position(position(9, "sell", 2, 100, MAGIC));
    let adopted = VenueEvent::Notice(VenueNotice::AdoptedAtConnect {
        net: dec(-2),
        orders: 0,
    });
    assert!(push(&mut core, &held.line()).contains(&adopted));
    assert!(!push(&mut core, &held.line()).contains(&adopted), "once");
    assert!(
        core.unreconciled().is_empty(),
        "the baseline is no mismatch"
    );
}
