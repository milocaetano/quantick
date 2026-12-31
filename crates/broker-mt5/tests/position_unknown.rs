//! An own position line that does not read means unknown, never flat: no
//! entry, no close by size, a flatten by the ticket, and only a line that
//! reads ends it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::{Side, Trade};
use quantick_trading::broker::Fact;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, OrderIntent, POSITION_UNKNOWN, RejectReason, TradingVenue,
    VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use support::{MAGIC, SYMBOL, Snapshot, deal, dec, notices, only, order, position, reply, venue};

/// A field and what it holds, or nothing where it is left out.
type Field = (&'static str, Option<Value>);

fn unreadable() -> Vec<Field> {
    let mut fields = vec![
        ("side", Some(json!("none"))),
        ("volume", Some(json!("two"))),
        ("volume", Some(json!("0"))),
        ("volume", Some(json!("-1"))),
        ("price_open", Some(json!(""))),
    ];
    for name in ["side", "volume", "price_open"] {
        fields.extend([
            (name, Some(Value::Null)),
            (name, Some(json!(2))),
            (name, None),
        ]);
    }
    for name in ["sl", "tp"] {
        fields.extend([(name, Some(json!("none"))), (name, Some(json!(124_000)))]);
    }
    fields
}

/// The broker's long of 2 at 125000, ticket 77.
fn long() -> Snapshot {
    Snapshot::new().position(position(77, "buy", 2, 125_000, MAGIC))
}

/// The same line with that field.
fn unread((name, value): &Field, magic: u64) -> Value {
    let mut line = position(77, "buy", 2, 125_000, magic);
    match value {
        Some(value) => line[*name] = value.clone(),
        None => drop(line.as_object_mut().unwrap().remove(*name)),
    }
    line
}

fn unknown() -> Snapshot {
    Snapshot::new().position(unread(&unreadable()[1], MAGIC))
}

fn push(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> Vec<VenueEvent> {
    bridge.push(&state.line());
    venue.poll()
}

/// Connected, `first` its first state.
fn read(first: &Snapshot) -> (Mt5Venue, FakeBridgeHandle, Vec<VenueEvent>) {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    venue.poll();
    let events = push(&mut venue, &bridge, first);
    venue.tick(0);
    bridge.take_sent();
    (venue, bridge, events)
}

fn blocked() -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::Blocked(
        POSITION_UNKNOWN,
    ))]
}

fn buy() -> OrderIntent {
    OrderIntent::market(Side::Buy, dec(1))
}

fn closes(bridge: &FakeBridgeHandle) -> Vec<Value> {
    let sent = bridge.take_sent().into_iter();
    sent.filter(|line| line["type"] == "close").collect()
}

fn accept(bridge: &FakeBridgeHandle, request: &Value, ticket: u64) {
    let id = request["id"].as_str().unwrap();
    bridge.push(&reply(id, 10009, "Request executed", ticket));
}

fn at(timestamp_ms: i64) -> Trade {
    Trade {
        agg_id: 1,
        timestamp_ms,
        price: dec(125_000),
        quantity: dec(1),
        side: Side::Buy,
    }
}

#[test]
fn an_unreadable_line_in_the_first_state_is_unknown_and_the_first_that_reads_is_the_start() {
    for field in unreadable() {
        let first = Snapshot::new().position(unread(&field, MAGIC));
        let (mut venue, bridge, events) = read(&first);
        assert!(venue.position().is_none() && venue.position_unknown());
        assert!(!venue.is_idle(), "{field:?}");
        assert_eq!(venue.entry_block(), Some(POSITION_UNKNOWN), "{field:?}");
        assert_eq!(venue.submit(buy()), blocked());
        assert!(bridge.take_sent().is_empty(), "nothing went out");
        assert!(notices(&events).is_empty(), "no start is claimed");
        assert!(venue.core().is_read(), "exits are not held back");

        let events = push(&mut venue, &bridge, &long());
        let start = VenueNotice::AdoptedAtConnect {
            net: dec(2),
            orders: 0,
        };
        assert_eq!(notices(&events), [start]);
        assert!(!venue.position_unknown());
        assert_eq!(venue.position().unwrap().quantity, dec(2));
        for _ in 0..3 {
            push(&mut venue, &bridge, &long());
            assert_eq!(venue.entry_block(), None, "broker and book agree");
        }
    }
}

#[test]
fn no_stop_reads_as_no_stop() {
    for field in [("sl", Some(Value::Null)), ("sl", None), ("tp", None)] {
        let (venue, _bridge, _) = read(&Snapshot::new().position(unread(&field, MAGIC)));
        let open = venue.position().expect("the position is read");
        assert_eq!((open.stop_loss, open.take_profit), (None, None));
    }
}

#[test]
fn an_unreadable_line_in_a_later_state_sizes_nothing_until_one_reads() {
    for field in unreadable() {
        let (mut venue, bridge) = support::venue();
        bridge.connect("bridge-1");
        venue.on_trade(&at(5_000));
        push(&mut venue, &bridge, &long());
        venue.tick(0);
        bridge.take_sent();
        venue.on_trade(&at(9_000));

        let line = Snapshot::new().position(unread(&field, MAGIC));
        for _ in 0..3 {
            push(&mut venue, &bridge, &line);
            assert!(venue.position().is_none() && venue.position_unknown());
        }
        assert!(venue.core().unreconciled().is_empty(), "nothing to compare");
        assert_eq!(venue.submit(buy()), blocked());
        assert_eq!(venue.close(CloseAmount::All), blocked());
        assert_eq!(venue.close(CloseAmount::Partial(dec(1))), blocked());
        let stop = Bracket::whole(Some(dec(124_000)), None);
        assert_eq!(
            venue.amend_bracket(BracketTarget::Position, stop),
            blocked()
        );
        assert!(bridge.take_sent().is_empty(), "nothing went out");

        push(&mut venue, &bridge, &long());
        let open = venue.position().expect("it reads again");
        assert_eq!((open.quantity, open.opened_ms), (dec(2), 5_000));
        assert_eq!(venue.entry_block(), None);

        push(&mut venue, &bridge, &line);
        push(&mut venue, &bridge, &Snapshot::new());
        assert!(!venue.position_unknown(), "an empty list reads as flat");
    }
}

#[test]
fn another_programs_unreadable_line_says_nothing_of_the_own_position() {
    for field in unreadable() {
        let foreign = unread(&field, 42);
        let (venue, _bridge, _) = read(&Snapshot::new().position(foreign.clone()));
        assert!(!venue.position_unknown(), "{field:?}");
        let (venue, _bridge, _) = read(&long().position(foreign));
        assert!(!venue.position_unknown(), "{field:?}");
        assert_eq!(venue.position().unwrap().quantity, dec(2));
    }
}

/// The bridge closes what is open on the ticket whatever is asked above it.
#[test]
fn a_flatten_goes_out_once_by_the_ticket_for_all_of_it() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    assert!(venue.flatten().is_empty());
    let close = only(&bridge.take_sent(), "close");
    assert_eq!(close["position"], 77);
    let volume: Decimal = close["volume"].as_str().unwrap().parse().unwrap();
    assert!(volume > dec(1_000_000_000_000), "{volume}");
    assert!(venue.core().closes_in_flight() > 0);

    assert_eq!(
        notices(&venue.flatten()),
        [VenueNotice::ExitWaits],
        "a second press waits for the first"
    );
    accept(&bridge, &close, 900);
    let gone = Snapshot::new()
        .deal(deal(50, 900, 77, "sell", "out", "expert", 2, 125_100))
        .closed(900, "filled");
    let events = push(&mut venue, &bridge, &gone);
    let points = events.iter().find_map(|event| match event {
        VenueEvent::Closed { trade, .. } => Some(trade.pnl_points),
        _ => None,
    });
    assert_eq!(points, Some(dec(200)), "the round trip is booked");
    for _ in 0..3 {
        push(&mut venue, &bridge, &Snapshot::new());
    }
    assert!(closes(&bridge).is_empty(), "nothing is left to close");
    assert!(venue.is_idle());
    assert_eq!(venue.entry_block(), None);
}

#[test]
fn a_refused_flatten_of_an_unread_position_is_said_and_can_be_pressed_again() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    venue.flatten();
    let close = only(&bridge.take_sent(), "close");
    let id = close["id"].as_str().unwrap();
    bridge.push(&reply(id, 10018, "Market closed", 0));
    let events = venue.poll();
    let said = events
        .iter()
        .any(|event| matches!(event, VenueEvent::Rejected(_)));
    assert!(said, "{events:?}");
    push(&mut venue, &bridge, &unknown());
    assert!(venue.position_unknown());
    venue.flatten();
    assert_eq!(closes(&bridge).len(), 1, "the second press goes");
}

/// The flatten asks for more than is open: filling in part, it is still the
/// one close, and nothing is sized beside it.
#[test]
fn a_flatten_that_fills_in_part_is_still_one_close() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    venue.flatten();
    accept(&bridge, &only(&bridge.take_sent(), "close"), 900);
    let part = deal(50, 900, 77, "sell", "out", "expert", 1, 125_100);
    push(&mut venue, &bridge, &unknown().deal(part.clone()));
    assert!(closes(&bridge).is_empty());
    let gone = Snapshot::new()
        .deal(part)
        .deal(deal(51, 900, 77, "sell", "out", "expert", 1, 125_100))
        .closed(900, "filled");
    push(&mut venue, &bridge, &gone);
    for _ in 0..3 {
        push(&mut venue, &bridge, &Snapshot::new());
    }
    assert!(closes(&bridge).is_empty());
    assert!(venue.is_idle());
    assert_eq!(venue.entry_block(), None);
}

/// Changed by hand while the line did not read: what reads is what is sized.
#[test]
fn a_position_changed_while_unread_is_sized_by_the_line_that_reads() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    let changed = Snapshot::new()
        .position(position(77, "buy", 1, 125_000, MAGIC))
        .deal(deal(60, 600, 77, "sell", "out", "client", 1, 125_100));
    push(&mut venue, &bridge, &changed);
    assert_eq!(venue.position().expect("reads").quantity, dec(1));
    venue.flatten();
    assert_eq!(only(&bridge.take_sent(), "close")["volume"], "1");
}

/// The bridge names how an order ended only on the connection it was sent on.
#[test]
fn a_filled_flatten_is_done_without_the_word_on_its_order() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    venue.flatten();
    accept(&bridge, &only(&bridge.take_sent(), "close"), 900);
    let gone = Snapshot::new().deal(deal(50, 900, 77, "sell", "out", "expert", 2, 125_100));
    push(&mut venue, &bridge, &gone);
    assert!(venue.is_idle());
}

/// Never read, its entry price is not known: the close is said, its result is
/// not made up. An order that fills meanwhile still leaves the list.
#[test]
fn deals_are_read_while_the_first_position_is_unknown() {
    let resting = order(500, "buy", "limit", 1, 124_000, MAGIC);
    let (mut venue, bridge, _) = read(&unknown().order(resting));
    assert_eq!(venue.working_orders().len(), 1);
    let filled = unknown()
        .deal(deal(50, 500, 77, "buy", "in", "expert", 1, 124_000))
        .closed(500, "filled");
    push(&mut venue, &bridge, &filled);
    assert!(venue.working_orders().is_empty(), "no order is left behind");
    assert!(venue.position_unknown());

    let stopped = Snapshot::new().deal(deal(51, 501, 77, "sell", "out", "sl", 3, 123_000));
    let events = push(&mut venue, &bridge, &stopped);
    let unknown_result = notices(&events).into_iter().any(|notice| {
        matches!(notice, VenueNotice::UnattributedClose { volume, pnl_points: None, .. }
            if volume == dec(2))
    });
    assert!(unknown_result, "{events:?}");
    for _ in 0..3 {
        push(&mut venue, &bridge, &Snapshot::new());
        assert!(venue.is_idle());
    }
    assert_eq!(venue.entry_block(), None, "nothing disagrees");
}

/// The line reads again while that close is on its way: nothing more is sized
/// beside it, long or short.
#[test]
fn no_close_is_sized_beside_a_flatten_of_all_of_it() {
    for side in ["buy", "sell"] {
        let (mut venue, bridge, _) = read(&unknown());
        venue.flatten();
        assert_eq!(closes(&bridge).len(), 1);
        let line = Snapshot::new().position(position(77, side, 2, 125_000, MAGIC));
        push(&mut venue, &bridge, &line);
        for amount in [CloseAmount::Partial(dec(1)), CloseAmount::All] {
            venue.close(amount);
            assert!(closes(&bridge).is_empty(), "{side} {amount:?}");
        }
        assert_eq!(venue.closing(), dec(2), "{side}: all of it may go");
    }
}

#[test]
fn a_flatten_cancels_the_resting_orders_first() {
    let resting = order(500, "buy", "limit", 1, 124_000, MAGIC);
    let state = unknown().order(resting);
    let (mut venue, bridge, _) = read(&state);
    venue.flatten();
    let sent = bridge.take_sent();
    let cancel = only(&sent, "cancel");
    assert_eq!(cancel["order"], 500);
    assert_eq!(sent.len(), 1, "one that fills now would be left: {sent:?}");
    accept(&bridge, &cancel, 500);
    push(&mut venue, &bridge, &unknown().closed(500, "canceled"));
    push(&mut venue, &bridge, &unknown());
    let sent = closes(&bridge);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["position"], 77);
}

/// The rest of a Close waits for an order on its way; by then the position
/// does not read, so there is no size to send.
#[test]
fn a_close_that_waits_is_dropped_aloud() {
    let (mut venue, bridge, _) = read(&long());
    venue.submit(buy());
    let entry = only(&bridge.take_sent(), "submit");
    venue.close(CloseAmount::All);
    let close = only(&bridge.take_sent(), "close");
    assert_eq!(close["volume"], "2");
    accept(&bridge, &entry, 901);
    accept(&bridge, &close, 902);
    let state = unknown()
        .deal(deal(51, 901, 77, "buy", "in", "expert", 1, 125_000))
        .deal(deal(52, 902, 77, "sell", "out", "expert", 2, 125_000))
        .closed(901, "filled")
        .closed(902, "filled");
    let mut events = push(&mut venue, &bridge, &state);
    for _ in 0..3 {
        events.extend(push(&mut venue, &bridge, &unknown()));
    }
    let cut = VenueNotice::ExitCut { sent: dec(2) };
    let said = notices(&events).into_iter();
    assert_eq!(said.filter(|notice| *notice == cut).count(), 1);
    assert!(closes(&bridge).is_empty());
    assert_eq!(venue.in_flight(), 0, "nothing waits any more");
}

#[test]
fn a_halt_and_a_cancel_go_out() {
    let state = unknown().order(order(500, "buy", "limit", 1, 124_000, MAGIC));
    let (mut venue, bridge, _) = read(&state);
    let id = venue.working_orders()[0].id;
    venue.cancel(id);
    only(&bridge.take_sent(), "cancel");
    venue.halt();
    only(&bridge.take_sent(), "halt");
}

#[test]
fn an_asset_left_while_unknown_is_left_open() {
    let (mut venue, bridge, _) = read(&long());
    push(&mut venue, &bridge, &unknown());
    let read = venue.core().readout(SYMBOL);
    assert_eq!(read.exit_unread, Fact::Unknown, "no net to agree with");
    assert_eq!(read.own_open, Fact::Unknown, "the list leaves it out");
    let left = VenueNotice::ResetLeftOpen {
        working: 0,
        position: true,
    };
    assert_eq!(notices(&venue.set_symbol("WDOZ26")), [left]);
    assert!(!venue.position_unknown(), "that was the other asset's");
    assert_eq!(venue.core().readout(SYMBOL).own_open, Fact::Yes);
}

/// Deals the unread position cannot explain may be half of a fill: a flatten
/// waits for a state without new ones, 6 seconds at most.
#[test]
fn a_flatten_beside_new_deals_waits_while_unknown() {
    let bought = |ticket| deal(ticket, 700 + ticket, 77, "buy", "in", "expert", 1, 125_000);
    let (mut venue, bridge, _) = read(&unknown());
    push(&mut venue, &bridge, &unknown().deal(bought(60)));
    assert_eq!(notices(&venue.flatten()), [VenueNotice::ExitWaits]);
    assert!(closes(&bridge).is_empty());
    push(&mut venue, &bridge, &unknown());
    push(&mut venue, &bridge, &unknown());
    assert_eq!(closes(&bridge).len(), 1, "once it is whole");

    let (mut venue, bridge, _) = read(&unknown());
    push(&mut venue, &bridge, &unknown().deal(bought(60)));
    venue.flatten();
    for second in 1..6_u32 {
        venue.tick(i64::from(second) * 1_000);
        push(
            &mut venue,
            &bridge,
            &unknown().deal(bought(60 + u64::from(second))),
        );
        assert!(closes(&bridge).is_empty(), "{second} s");
    }
    venue.tick(6_000);
    push(&mut venue, &bridge, &unknown().deal(bought(70)));
    assert_eq!(closes(&bridge).len(), 1, "no wait without an end");
}
