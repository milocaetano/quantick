//! An asset the venue stopped reading and came back to: every deal made
//! meanwhile is booked once, and none from before.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::{
    EXIT_WAITS_MS, NO_ACCOUNT, NO_STATE, READING_AGAIN, STALE_AFTER_MS,
};
use quantick_engine::Side;
use quantick_trading::broker::{Fact, SymbolReadout};
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};
use support::{
    LOGIN, MAGIC, SYMBOL, Snapshot, account, connected, deal, dec, ids, log_in, only, order,
    position, reply, venue,
};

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

/// The points of every round trip in `events`.
fn trips(events: Vec<VenueEvent>) -> Vec<String> {
    let mut points = Vec::new();
    for event in events {
        if let VenueEvent::Closed { trade, .. } = event {
            points.push(trade.pnl_points.to_string());
        }
    }
    points
}

/// The points counted in `events`, of a position still shown or not.
fn points(events: &[VenueEvent]) -> Decimal {
    let points = events.iter().filter_map(|event| match event {
        VenueEvent::Closed { trade, .. } => Some(trade.pnl_points),
        VenueEvent::Notice(VenueNotice::UnattributedClose { pnl_points, .. }) => *pnl_points,
        _ => None,
    });
    points.sum()
}

/// The points of every round trip `state` closes.
fn closed(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> Vec<String> {
    bridge.push(&state.line());
    trips(venue.poll())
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
    let back = on(SYMBOL).deal(entry()).deal(stop());
    assert_eq!(trips(log_in(&mut venue, &bridge, &back)), ["-600"]);
    assert!(closed(&mut venue, &bridge, &on(SYMBOL)).is_empty());
}

#[test]
fn another_login_never_books_the_deals_of_the_first() {
    let (mut venue, bridge) = long();
    let other = || on(SYMBOL).account(account(LOGIN + 1, "demo", "exchange"));
    let history = other().deal(stop());
    assert!(trips(log_in(&mut venue, &bridge, &history)).is_empty());
    assert!(closed(&mut venue, &bridge, &history).is_empty());
    let back = on(SYMBOL).deal(entry()).deal(stop());
    assert_eq!(trips(log_in(&mut venue, &bridge, &back)), ["-600"]);
}

/// One poll brings the other login's last state and the first one's return:
/// the state counted is not of the account named.
#[test]
fn an_account_named_and_not_read_yet_says_so() {
    let other = || on(SYMBOL).account(account(LOGIN + 1, "demo", "exchange"));
    for last in [other(), on(SYMBOL).account(Value::Null)] {
        let (mut venue, bridge) = long();
        assert!(venue.is_read());
        log_in(&mut venue, &bridge, &other());
        assert!(venue.is_read());
        bridge.push(&last.line());
        bridge.push(&on(SYMBOL).line());
        venue.poll();
        assert_eq!(venue.account().expect("back").login, LOGIN);
        assert!(!venue.is_read());
    }
}

#[test]
fn deals_from_before_the_first_log_in_are_history() {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    let first = on(SYMBOL).deal(entry()).deal(stop());
    assert!(trips(log_in(&mut venue, &bridge, &first)).is_empty());
}

/// The points of every close no round trip was booked for.
fn unattributed(events: Vec<VenueEvent>) -> Vec<String> {
    let points = |event: VenueEvent| match event {
        VenueEvent::Notice(VenueNotice::UnattributedClose { pnl_points, .. }) => pnl_points,
        _ => None,
    };
    let found = events.into_iter().filter_map(points);
    found.map(|points| points.to_string()).collect()
}

/// The terminal may list the position gone before it lists the deal.
#[test]
fn a_stop_whose_deal_comes_a_state_late_still_counts_its_points_once() {
    let (mut venue, bridge) = long();
    let _ = venue.set_symbol(OTHER);
    closed(&mut venue, &bridge, &on(OTHER));
    let _ = venue.set_symbol(SYMBOL);
    assert!(closed(&mut venue, &bridge, &on(SYMBOL).deal(entry())).is_empty());
    for expected in [vec!["-600"], vec![]] {
        bridge.push(&on(SYMBOL).deal(stop()).line());
        assert_eq!(unattributed(venue.poll()), expected);
    }
    assert!(venue.position().is_none());
    assert!(venue.core().unreconciled().is_empty());
}

/// Filled and stopped out while another asset was read, the stop carrying no
/// magic: no snapshot ever listed the position.
#[test]
fn a_position_opened_and_closed_meanwhile_is_booked() {
    let (mut venue, bridge) = connected();
    let _ = venue.set_symbol(OTHER);
    closed(&mut venue, &bridge, &on(OTHER));
    let _ = venue.set_symbol(SYMBOL);
    let mut plain = stop();
    plain["magic"] = json!(0);
    let back = on(SYMBOL).deal(entry()).deal(plain);
    assert_eq!(closed(&mut venue, &bridge, &back), ["-600"]);
    for _ in 0..3 {
        assert!(closed(&mut venue, &bridge, &on(SYMBOL)).is_empty());
    }
    assert!(venue.core().unreconciled().is_empty());
    assert_eq!(venue.entry_block(), None);
}

#[test]
fn a_deal_beside_no_account_is_not_taken_as_read() {
    let (mut venue, bridge) = long();
    let out = on(SYMBOL).account(Value::Null).deal(stop());
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    let back = on(SYMBOL).deal(entry()).deal(stop());
    assert_eq!(trips(log_in(&mut venue, &bridge, &back)), ["-600"]);
}

/// The bridge pushes states and never answers: a close waits a second at
/// most, an entry waits on, and an answer after all counts each deal once.
#[test]
fn an_exit_does_not_wait_for_an_answer_that_never_comes() {
    let (mut venue, bridge) = long();
    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    venue.tick(100);
    bridge.take_sent();
    let held = position(501, "buy", 2, 125_000, MAGIC);
    bridge.push(&on(SYMBOL).position(held).line());
    venue.poll();
    let watches = bridge.take_sent();
    venue.tick(100 + EXIT_WAITS_MS - 1);
    assert_eq!(venue.entry_block(), Some(NO_STATE), "still waiting");
    venue.tick(100 + EXIT_WAITS_MS);
    assert_eq!(venue.entry_block(), Some(READING_AGAIN));
    let entry_sent = venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    let blocked = VenueEvent::Rejected(RejectReason::Blocked(READING_AGAIN));
    assert_eq!(entry_sent, [blocked]);
    assert!(bridge.take_sent().is_empty(), "no entry went out");
    assert!(venue.flatten().is_empty());
    let close = only(&bridge.take_sent(), "close");
    assert_eq!(close["volume"], json!("2"), "all that is listed");

    let id = close["id"].as_str().expect("an id");
    bridge.push(&reply(id, 10009, "Request executed", 700));
    let filled = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
    assert!(closed(&mut venue, &bridge, &on(SYMBOL).deal(filled.clone())).is_empty());
    assert!(venue.position().is_none());
    assert_eq!(venue.entry_block(), Some(READING_AGAIN), "not counted yet");
    assert!(!venue.is_read(), "so not flat for good");

    for id in ids(&watches) {
        bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
    }
    let window = on(SYMBOL).deal(entry()).deal(filled);
    assert_eq!(closed(&mut venue, &bridge, &window), ["-200"]);
    assert!(closed(&mut venue, &bridge, &window).is_empty(), "once");
    assert_eq!(venue.core().closes_in_flight(), 0);
    assert_eq!(venue.entry_block(), None);
}

/// Long 2 on a login never read before, flattened before the bridge answered
/// the re-read: `LOGIN` is the first one seen, any other comes after it.
/// Answers the ids of those watches and of the close.
fn flattened_before_the_first_read(
    login: u64,
) -> (Mt5Venue, FakeBridgeHandle, Vec<String>, String) {
    flattened_unread(login, position(501, "buy", 2, 125_000, MAGIC))
}

/// The same with the position listed as `held`.
fn flattened_unread(login: u64, held: Value) -> (Mt5Venue, FakeBridgeHandle, Vec<String>, String) {
    let (mut venue, bridge) = if login == LOGIN {
        let (mut venue, bridge) = venue();
        bridge.connect("bridge-1");
        let out = on(SYMBOL).account(Value::Null);
        assert!(closed(&mut venue, &bridge, &out).is_empty());
        (venue, bridge)
    } else {
        long()
    };
    venue.tick(100);
    bridge.take_sent();
    let listed = by(login).position(held);
    bridge.push(&listed.line());
    venue.poll();
    let watches = ids(&bridge.take_sent());
    venue.tick(100 + EXIT_WAITS_MS);
    let unread = venue.readout(SYMBOL).exit_unread;
    let none_sent = if venue.core().position_unknown() {
        Fact::Unknown
    } else {
        Fact::No
    };
    assert_eq!(unread, none_sent, "no close sent yet");
    assert!(venue.flatten().is_empty());
    let close = ids(&bridge.take_sent()).remove(0);
    assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::Yes, "on its way");
    (venue, bridge, watches, close)
}

fn by(login: u64) -> Snapshot {
    on(SYMBOL).account(account(login, "demo", "exchange"))
}

/// The same on a login never read before: its deals are history, but not the
/// close this app sent.
#[test]
fn an_exit_before_the_first_read_of_a_login_is_counted() {
    let (mut venue, bridge, mut answers, close) = flattened_before_the_first_read(LOGIN);
    answers.push(close);
    for id in answers {
        bridge.push(&reply(&id, 10009, "Request executed", 700));
    }
    let filled = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
    let old = deal(850, 450, 401, "sell", "out", "expert", 1, 124_000);
    let window = on(SYMBOL).deal(old).deal(entry()).deal(filled);
    assert_eq!(closed(&mut venue, &bridge, &window), ["-200"]);
    assert!(closed(&mut venue, &bridge, &window).is_empty(), "once");
    assert_eq!(venue.core().closes_in_flight(), 0);
}

/// `line`, as placed by the request `id`.
fn named(mut line: Value, id: &str) -> Value {
    line["comment"] = json!(id);
    line
}

/// An exit accepted there has a result nobody read, however it ended, until
/// the login's deals are read. From then on it holds nothing.
#[test]
fn an_exit_accepted_before_the_first_read_is_unread_until_then() {
    let held = |volume| position(501, "buy", volume, 125_000, MAGIC);
    let fill = |volume| deal(903, 700, 501, "sell", "out", "expert", volume, 124_900);
    let working = order(700, "sell", "market", 2, 124_000, MAGIC);
    for login in [LOGIN, LOGIN + 1] {
        let on = || by(login);
        let flat = on().deal(entry()).deal(fill(2));
        let half = on().deal(entry()).deal(fill(1)).position(held(1));
        for (case, ticket, listed, read, booked) in [
            (
                "working",
                700,
                on().position(held(2)).order(working.clone()),
                &flat,
                -200,
            ),
            ("deal pushed", 700, on().deal(fill(2)), &flat, -200),
            ("filled", 700, on().closed(700, "filled"), &flat, -200),
            (
                "half filled",
                700,
                on().position(held(1)).closed(700, "canceled"),
                &half,
                -100,
            ),
            ("no ticket", 0, on(), &flat, -200),
        ] {
            let (mut venue, bridge, watches, close) = flattened_before_the_first_read(login);
            bridge.push(&reply(&close, 10009, "Request executed", ticket));
            venue.poll();
            let unread = venue.readout(SYMBOL).exit_unread;
            assert_eq!(unread, Fact::Yes, "{login} {case}: accepted");
            closed(&mut venue, &bridge, &listed);
            let unread = venue.readout(SYMBOL).exit_unread;
            assert_eq!(unread, Fact::Yes, "{login} {case}: listed");
            venue.tick(100 + EXIT_WAITS_MS + STALE_AFTER_MS);
            let unread = venue.readout(SYMBOL).exit_unread;
            assert_eq!(unread, Fact::Yes, "{login} {case}: long after");
            assert!(!venue.is_read(), "{login} {case}");

            for id in watches {
                bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
            }
            let mut read = read.clone();
            read.deals[1] = named(fill(-booked / 100), &close);
            bridge.push(&read.line());
            assert_eq!(points(&venue.poll()), dec(booked), "{login} {case}");
            bridge.push(&read.line());
            assert_eq!(points(&venue.poll()), dec(0), "{login} {case}: once");
            let unread = venue.readout(SYMBOL).exit_unread;
            assert_eq!(unread, Fact::No, "{login} {case}: read");
            assert!(venue.is_read(), "{login} {case}");
        }
    }
}

/// Without a ticket the exit is known by the request its deals name, and by
/// nothing else: a deal that may be its or an older one is not booked, and the
/// trader is told.
#[test]
fn an_exit_without_a_ticket_is_booked_only_by_its_name() {
    let fill = |ticket, volume| {
        deal(
            ticket,
            ticket - 200,
            501,
            "sell",
            "out",
            "expert",
            volume,
            124_900,
        )
    };
    let other = |mut line: Value, key: &str, value: Value| {
        line[key] = value;
        line
    };
    for wait in [0, STALE_AFTER_MS] {
        for login in [LOGIN, LOGIN + 1] {
            let (_, _, _, close) = flattened_before_the_first_read(login);
            let old = || named(fill(850, 1), "s0-7");
            let left = |volume| position(501, "buy", volume, 125_000, MAGIC);
            for (case, deals, listed, booked, told) in [
                (
                    "beside older deals",
                    vec![old(), fill(851, 1), named(fill(903, 2), &close)],
                    None,
                    -200,
                    false,
                ),
                (
                    "in parts",
                    vec![named(fill(903, 1), &close), named(fill(904, 1), &close)],
                    None,
                    -200,
                    false,
                ),
                ("no name", vec![fill(903, 2)], None, 0, true),
                (
                    "another run's name",
                    vec![named(fill(903, 2), "s0-9")],
                    None,
                    0,
                    true,
                ),
                (
                    "another request's",
                    vec![named(fill(903, 2), "s1-999")],
                    None,
                    0,
                    false,
                ),
                (
                    "another program's",
                    vec![other(fill(903, 2), "magic", json!(5))],
                    None,
                    0,
                    false,
                ),
                (
                    "another position's",
                    vec![other(fill(850, 1), "position_id", json!(401))],
                    None,
                    0,
                    false,
                ),
                (
                    "a stop",
                    vec![other(fill(903, 2), "reason", json!("sl"))],
                    None,
                    0,
                    false,
                ),
                ("not filled", vec![], Some(left(2)), 0, false),
                (
                    "listed from before the fill",
                    vec![fill(903, 2)],
                    Some(left(2)),
                    0,
                    true,
                ),
                ("no name, half", vec![fill(903, 1)], Some(left(1)), 0, true),
            ] {
                let case = format!("{case}, login {login}, {wait} ms");
                let (mut venue, bridge, watches, id) = flattened_before_the_first_read(login);
                assert_eq!(id, close);
                bridge.push(&reply(&id, 10009, "Request executed", 0));
                venue.poll();
                venue.tick(100 + EXIT_WAITS_MS + wait);
                for id in watches {
                    bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
                }
                let mut read = by(login).deal(entry());
                read.deals.extend(deals);
                read.positions.extend(listed);
                bridge.push(&read.line());
                let events = venue.poll();
                assert_eq!(points(&events), dec(booked), "{case}");
                let not_counted = VenueEvent::Notice(VenueNotice::CloseNotCounted);
                let said = events.iter().filter(|said| **said == not_counted);
                assert_eq!(said.count(), usize::from(told), "{case}: {events:?}");
                let last = events.last() == Some(&not_counted);
                assert_eq!(last, told, "{case}: shown last: {events:?}");
                bridge.push(&read.line());
                let again = venue.poll();
                assert_eq!(points(&again), dec(0), "{case}: once");
                assert!(!again.contains(&not_counted), "{case}: said once");
            }
        }
    }
}

/// A position whose entry price was never read has no result to count, named
/// or not.
#[test]
fn an_exit_of_a_position_never_read_is_said_to_be_uncounted() {
    let mut held = position(501, "buy", 2, 125_000, MAGIC);
    held["price_open"] = json!("?");
    for has_name in [true, false] {
        let (mut venue, bridge, watches, close) = flattened_unread(LOGIN, held.clone());
        bridge.push(&reply(&close, 10009, "Request executed", 0));
        for id in watches {
            bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
        }
        let fill = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
        let fill = if has_name { named(fill, &close) } else { fill };
        bridge.push(&on(SYMBOL).deal(entry()).deal(fill).line());
        let events = venue.poll();
        assert_eq!(points(&events), dec(0), "named: {has_name}");
        let told = VenueEvent::Notice(VenueNotice::CloseNotCounted);
        assert!(events.contains(&told), "named: {has_name}: {events:?}");
    }
}

/// Left before its deals are read, they are history on return: that is said
/// once, and only of a close accepted.
#[test]
fn an_exit_left_before_the_first_read_is_said_to_be_uncounted() {
    let told = VenueEvent::Notice(VenueNotice::CloseNotCounted);
    for ticket in [Some(0), Some(700), None] {
        for symbol in [true, false] {
            let case = format!("ticket {ticket:?}, symbol {symbol}");
            let (mut venue, bridge, _, close) = flattened_before_the_first_read(LOGIN);
            let retcode = if ticket.is_some() { 10009 } else { 10018 };
            bridge.push(&reply(&close, retcode, "answer", ticket.unwrap_or(0)));
            venue.poll();
            let mut events = Vec::new();
            for back in [false, true] {
                if symbol {
                    let shown = if back { SYMBOL } else { OTHER };
                    events.extend(venue.set_symbol(shown));
                    bridge.push(&on(shown).line());
                } else {
                    bridge.push(&by(LOGIN + u64::from(!back)).line());
                }
                events.extend(venue.poll());
            }
            let said = events.iter().filter(|said| **said == told).count();
            assert_eq!(said, usize::from(ticket.is_some()), "{case}: {events:?}");
        }
    }
}

/// How the bridge answers a close sent before the first read.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answered {
    Code(i64, u64),
    /// Another bridge process comes instead: nobody will.
    Never,
}

impl Answered {
    fn give(self, bridge: &FakeBridgeHandle, close: &str) {
        match self {
            Self::Code(code, ticket) => bridge.push(&reply(close, code, "answer", ticket)),
            Self::Never => {
                bridge.disconnect();
                bridge.connect("bridge-2");
            }
        }
    }
}

const TOLD: VenueEvent = VenueEvent::Notice(VenueNotice::CloseNotCounted);

fn told(events: &[VenueEvent]) -> usize {
    events.iter().filter(|said| **said == TOLD).count()
}

/// The exit's own deal, by the order `700`.
fn fill(name: Option<&str>) -> Value {
    let line = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
    name.map_or(line.clone(), |id| named(line, id))
}

/// The first full read, with a deal from before the session.
fn first_read(bridge: &FakeBridgeHandle, watches: Vec<String>, deals: Vec<Value>) -> Value {
    for id in watches {
        bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
    }
    let old = deal(850, 450, 401, "sell", "out", "expert", 1, 124_000);
    let mut read = on(SYMBOL).deal(old).deal(entry());
    read.deals.extend(deals);
    read.line()
}

/// An answer that says nothing sure, or none at all, loses no result: the
/// close's deals are booked once at the first read, or the trader is told.
#[test]
fn an_exit_with_no_clear_answer_before_the_first_read_is_counted_or_said() {
    let (sure, unsure) = (Answered::Code(10009, 700), Answered::Code(10012, 0));
    let by_ticket = Answered::Code(10012, 700);
    let mut wrong = Vec::new();
    for (case, answered, pushed_early, wait, has_name, booked, said) in [
        ("unclear", unsure, false, 0, true, -200, 0),
        ("given up on", unsure, false, STALE_AFTER_MS, true, -200, 0),
        ("pushed early", unsure, true, 0, true, -200, 0),
        ("never answered", Answered::Never, false, 0, true, -200, 0),
        ("no name", unsure, false, 0, false, 0, 1),
        ("never, no name", Answered::Never, false, 0, false, 0, 1),
        ("a ticket", by_ticket, false, 0, false, -200, 0),
        ("a ticket, early", by_ticket, true, 0, false, -200, 0),
        ("accepted", sure, false, STALE_AFTER_MS, false, -200, 0),
    ] {
        let (mut venue, bridge, watches, close) = flattened_before_the_first_read(LOGIN);
        answered.give(&bridge, &close);
        venue.poll();
        let filled = fill(has_name.then_some(close.as_str()));
        if pushed_early {
            bridge.push(&on(SYMBOL).deal(filled.clone()).line());
            venue.poll();
        }
        if answered != Answered::Never {
            // Unlisted for as long as anything is waited for.
            for ms in [0, wait] {
                venue.tick(100 + EXIT_WAITS_MS + ms);
                bridge.push(&on(SYMBOL).line());
                venue.poll();
            }
        }
        let unread = venue.readout(SYMBOL).exit_unread;
        let read = first_read(&bridge, watches, vec![filled]);
        bridge.push(&read);
        let first = venue.poll();
        bridge.push(&read);
        let again = venue.poll();
        let got = (points(&first), told(&first), unread);
        if got != (dec(booked), said, Fact::Yes)
            || (points(&again), told(&again)) != (dec(0), 0)
            || venue.readout(SYMBOL).exit_unread != Fact::No
        {
            wrong.push(format!("{case}: {got:?}, then {again:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// One that did not fill is not said to be missing, and counts if it does.
#[test]
fn an_unclear_exit_filled_after_the_first_read_is_counted_then() {
    let (mut venue, bridge, watches, close) = flattened_before_the_first_read(LOGIN);
    bridge.push(&reply(&close, 10012, "timeout", 0));
    let mut read = first_read(&bridge, watches, Vec::new());
    read["positions"] = json!([position(501, "buy", 2, 125_000, MAGIC)]);
    bridge.push(&read);
    let events = venue.poll();
    assert_eq!((points(&events), told(&events)), (dec(0), 0));
    bridge.push(&on(SYMBOL).deal(fill(Some(&close))).line());
    let events = venue.poll();
    assert_eq!((points(&events), told(&events)), (dec(-200), 0));
}

/// The first read may come before the answer, with a deal that has no name:
/// only the answer tells an older exit from this one.
#[test]
fn an_exit_answered_after_the_first_read_is_said_only_if_that_read_took_its_deal() {
    let sure = Answered::Code(10009, 700);
    let held = || json!([position(501, "buy", 2, 125_000, MAGIC)]);
    let mut wrong = Vec::new();
    // `order` is that of the deal without a name; 450 is an older exit.
    for (answered, order, fills_later, said, booked) in [
        (Answered::Code(10018, 0), 450, false, 0, 0),
        (sure, 450, true, 0, -200),
        (sure, 700, false, 1, 0),
        (Answered::Code(10009, 0), 450, false, 1, 0),
        (Answered::Code(10012, 0), 450, false, 1, 0),
        (Answered::Never, 450, false, 1, 0),
    ] {
        let (mut venue, bridge, watches, close) = flattened_before_the_first_read(LOGIN);
        let nameless = deal(840, order, 501, "sell", "out", "expert", 1, 124_900);
        let mut read = first_read(&bridge, watches, vec![nameless]);
        read["positions"] = held();
        bridge.push(&read);
        let events = venue.poll();
        let early = (points(&events), told(&events));
        answered.give(&bridge, &close);
        let mut events = venue.poll();
        for _ in 0..2 {
            let deals = fills_later.then(|| fill(None));
            let mut state = on(SYMBOL);
            state.deals.extend(deals);
            bridge.push(&state.line());
            events.extend(venue.poll());
        }
        let got = (early, points(&events), told(&events));
        if got != ((dec(0), 0), dec(booked), said) {
            wrong.push(format!("{answered:?} order {order}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Left before its answer came: said once when it comes, unless it was
/// refused, and counted once if the trader comes back.
#[test]
fn an_exit_answered_after_leaving_is_said_and_counted_on_return() {
    let sure = Answered::Code(10009, 700);
    let mut wrong = Vec::new();
    for symbol in [true, false] {
        for (answered, has_name, said, booked) in [
            (sure, false, 1, -200),
            (Answered::Code(10009, 0), true, 1, -200),
            (Answered::Code(10009, 0), false, 1, 0),
            (Answered::Code(10012, 0), true, 1, -200),
            (Answered::Never, true, 1, -200),
            (Answered::Code(10018, 0), true, 0, 0),
        ] {
            let (mut venue, bridge, _, close) = flattened_before_the_first_read(LOGIN);
            let away = if symbol { OTHER } else { SYMBOL };
            let login = LOGIN + u64::from(!symbol);
            let there = Snapshot {
                symbol: away.into(),
                ..by(login)
            };
            let mut events = venue.set_symbol(away);
            bridge.push(&there.line());
            events.extend(venue.poll());
            let early = told(&events);
            answered.give(&bridge, &close);
            events = venue.poll();
            bridge.push(&there.line());
            events.extend(venue.poll());
            let late = told(&events);

            bridge.take_sent();
            events = venue.set_symbol(SYMBOL);
            if !symbol {
                bridge.push(&on(SYMBOL).line());
                events.extend(venue.poll());
            }
            let deals = if said == 0 {
                Vec::new()
            } else {
                vec![fill(has_name.then_some(close.as_str()))]
            };
            let read = first_read(&bridge, ids(&bridge.take_sent()), deals);
            bridge.push(&read);
            events.extend(venue.poll());
            bridge.push(&read);
            events.extend(venue.poll());
            let got = (early, late, points(&events), told(&events));
            if got != (0, said, dec(booked), 0) {
                wrong.push(format!("{answered:?} {has_name} {symbol}: {got:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A position whose price was never read has no result to count: said once,
/// however the close is known and whenever its deal comes.
#[test]
fn an_exit_of_a_position_with_no_price_is_said_once() {
    let mut held = position(501, "buy", 2, 125_000, MAGIC);
    held["price_open"] = json!("?");
    for answered in [Answered::Code(10009, 700), Answered::Code(10012, 700)] {
        for late in [false, true] {
            let (mut venue, bridge, watches, close) = flattened_unread(LOGIN, held.clone());
            answered.give(&bridge, &close);
            let deals = if late { Vec::new() } else { vec![fill(None)] };
            let read = first_read(&bridge, watches, deals);
            bridge.push(&read);
            let mut events = venue.poll();
            assert_eq!(told(&events), usize::from(!late), "{answered:?} {late}");
            for ticket in [903, 904] {
                let mut part = fill(None);
                part["ticket"] = json!(ticket);
                bridge.push(&on(SYMBOL).deal(part).closed(700, "filled").line());
                events.extend(venue.poll());
            }
            assert_eq!(told(&events), 1, "{answered:?} {late}: {events:?}");
            assert_eq!(points(&events), dec(0), "{answered:?} {late}");
        }
    }
}

/// The same with neither a name nor a ticket, its deal a state late.
#[test]
fn a_late_exit_known_by_nothing_and_with_no_price_is_said_once() {
    let mut held = position(501, "buy", 2, 125_000, MAGIC);
    held["price_open"] = json!("?");
    for code in [10009, 10012] {
        let (mut venue, bridge, watches, close) = flattened_unread(LOGIN, held.clone());
        bridge.push(&reply(&close, code, "answer", 0));
        let mut read = first_read(&bridge, watches, Vec::new());
        // With no older deal that could be its.
        read["deals"] = json!([entry()]);
        bridge.push(&read);
        let mut events = venue.poll();
        assert_eq!(told(&events), 0, "{code}: nothing filled yet");
        for ticket in [903, 904] {
            let mut part = fill(None);
            part["ticket"] = json!(ticket);
            bridge.push(&on(SYMBOL).deal(part).line());
            events.extend(venue.poll());
        }
        assert_eq!((points(&events), told(&events)), (dec(0), 1), "{code}");
    }
}

/// Two closes, the first known by its ticket: its deal is not taken for the
/// second one's, whose own deal nothing names.
#[test]
fn a_deal_known_by_its_ticket_settles_no_other_close() {
    let (mut venue, bridge, watches, first) = flattened_before_the_first_read(LOGIN);
    bridge.push(&reply(&first, 10012, "timeout", 700));
    venue.poll();
    let mut now = 100 + EXIT_WAITS_MS;
    for _ in 0..8 {
        now += 1_000;
        venue.tick(now);
        bridge.push(
            &on(SYMBOL)
                .position(position(501, "buy", 2, 125_000, MAGIC))
                .line(),
        );
        venue.poll();
    }
    bridge.take_sent();
    let _ = venue.close(CloseAmount::Partial(dec(1)));
    let second = ids(&bridge.take_sent()).remove(0);
    bridge.push(&reply(&second, 10009, "Request executed", 0));
    venue.poll();
    let part = |ticket, order| deal(ticket, order, 501, "sell", "out", "expert", 1, 124_900);
    let read = first_read(&bridge, watches, vec![part(903, 700), part(904, 701)]);
    bridge.push(&read);
    let events = venue.poll();
    assert_eq!(
        (points(&events), told(&events)),
        (dec(-100), 1),
        "{events:?}"
    );
}

/// Away and back while the bridge is silent: it was not told, an empty state
/// passes for the first read and the whole window looks new. The exit is known
/// by its ticket; an older deal of its position is not priced from it.
#[test]
fn an_older_deal_read_late_is_not_priced_by_the_exit() {
    let (mut venue, bridge, _, close) = flattened_before_the_first_read(LOGIN);
    bridge.push(&reply(&close, 10009, "Request executed", 700));
    venue.poll();
    venue.tick(200 + EXIT_WAITS_MS);
    venue.tick(200 + EXIT_WAITS_MS + STALE_AFTER_MS);
    let _ = venue.set_symbol(OTHER);
    let _ = venue.set_symbol(SYMBOL);
    bridge.push(&on(SYMBOL).line());
    venue.poll();
    let old = deal(840, 440, 501, "sell", "out", "expert", 1, 124_000);
    bridge.push(&on(SYMBOL).deal(old).deal(fill(None)).line());
    assert_eq!(points(&venue.poll()), dec(-200));
}

/// Another account's old deal may have the ticket of a close sent on this one.
#[test]
fn a_ticket_of_another_account_is_not_the_exits() {
    let (mut venue, bridge, _, close) = flattened_before_the_first_read(LOGIN);
    bridge.push(&reply(&close, 10009, "Request executed", 700));
    venue.poll();
    let history = by(LOGIN + 1).deal(entry()).deal(fill(None));
    let events = log_in(&mut venue, &bridge, &history);
    assert_eq!((points(&events), told(&events)), (dec(0), 1));
}

/// An account read before, logged out and in again: a close accepted before
/// its deals are read is unread until then, and nothing else is.
#[test]
fn an_exit_accepted_after_a_second_log_in_is_unread_until_the_read() {
    let held = position(501, "buy", 2, 125_000, MAGIC);
    for (case, ticket) in [
        ("ticket", Some(700)),
        ("no ticket", Some(0)),
        ("no close", None),
    ] {
        let (mut venue, bridge) = long();
        closed(&mut venue, &bridge, &on(SYMBOL).account(Value::Null));
        let unread = venue.readout(SYMBOL).exit_unread;
        assert_eq!(unread, Fact::No, "{case}: logged out");
        venue.tick(100);
        bridge.take_sent();
        bridge.push(&on(SYMBOL).position(held.clone()).line());
        venue.poll();
        let watches = ids(&bridge.take_sent());
        venue.tick(100 + EXIT_WAITS_MS);
        let mut read = on(SYMBOL).deal(entry()).position(held.clone());
        let (mut unread, mut booked) = (Fact::No, 0);
        if let Some(ticket) = ticket {
            assert!(venue.flatten().is_empty(), "{case}");
            let close = only(&bridge.take_sent(), "close");
            let id = close["id"].as_str().expect("an id");
            bridge.push(&reply(id, 10009, "Request executed", ticket));
            let fill = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
            read = on(SYMBOL).deal(entry()).deal(named(fill, id));
            (unread, booked) = (Fact::Yes, -200);
        }
        venue.poll();
        assert_eq!(venue.readout(SYMBOL).exit_unread, unread, "{case}: sent");
        let listed = on(SYMBOL).closed(700, "filled");
        closed(&mut venue, &bridge, &listed);
        assert_eq!(venue.readout(SYMBOL).exit_unread, unread, "{case}: filled");
        venue.tick(100 + EXIT_WAITS_MS + STALE_AFTER_MS);
        assert_eq!(
            venue.readout(SYMBOL).exit_unread,
            unread,
            "{case}: long after"
        );

        for id in watches {
            bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
        }
        bridge.push(&read.line());
        assert_eq!(points(&venue.poll()), dec(booked), "{case}");
        assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::No, "{case}: read");
        // A later log-out starts from nothing accepted.
        closed(&mut venue, &bridge, &on(SYMBOL).account(Value::Null));
        assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::No, "{case}: out");
    }
}

#[test]
fn an_exit_refused_before_the_first_read_leaves_nothing_unread() {
    let (mut venue, bridge, _, close) = flattened_before_the_first_read(LOGIN);
    bridge.push(&reply(&close, 10018, "Market closed", 0));
    venue.poll();
    assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::No);
}

/// The bridge follows no order from before the re-read, so an order or a
/// close gone meanwhile is taken off, and the exit still waiting closes the
/// whole position, once.
#[test]
fn what_ended_while_logged_out_holds_nothing_back() {
    let (mut venue, bridge) = long();
    let held = position(501, "buy", 2, 125_000, MAGIC);
    let resting = order(600, "buy", "limit", 1, 124_000, MAGIC);
    bridge.push(&on(SYMBOL).position(held.clone()).order(resting).line());
    venue.poll();
    bridge.take_sent();
    venue.flatten();
    let sent = bridge.take_sent();
    let close = sent.iter().find(|line| line["type"] == "close");
    let id = close.and_then(|line| line["id"].as_str()).expect("a close");
    bridge.push(&reply(id, 10009, "Request executed", 700));
    venue.poll();
    // The close, and the exit: it waits for the cancel of the resting order.
    assert_eq!(venue.core().closes_in_flight(), 2);

    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    let back = on(SYMBOL).position(held);
    let _ = log_in(&mut venue, &bridge, &back);
    assert!(venue.working_orders().is_empty());
    let sent = bridge.take_sent();
    let is_close = |line: &&Value| line["type"] == "close";
    assert_eq!(sent.iter().filter(is_close).count(), 0, "one more look");
    assert!(closed(&mut venue, &bridge, &back).is_empty());
    let sent = bridge.take_sent();
    assert_eq!(only(&sent, "close")["volume"], "2", "by the exit itself");
    assert_eq!(venue.core().closes_in_flight(), 1, "that one");
    venue.flatten();
    let sent = bridge.take_sent();
    assert_eq!(sent.iter().filter(is_close).count(), 0, "never a second");
}

/// Known at once, not after the states a mismatch needs to be believed; and
/// a state that could not list the account forgets nothing.
#[test]
fn an_asset_left_open_is_known_until_the_account_is_listed_without_it() {
    let (mut venue, bridge) = long();
    assert_eq!(venue.readout(OTHER).own_open, Fact::No);
    let elsewhere = |unknown: bool, own: Value| {
        let mut line = on(SYMBOL).line();
        line["own_elsewhere"] = own;
        line["own_elsewhere_unknown"] = json!(unknown);
        line
    };
    let own = json!([{"symbol": OTHER, "net_volume": "1", "positions": 1, "orders": 0}]);
    for (line, open) in [
        (elsewhere(false, own), Fact::Yes),
        (elsewhere(true, json!([])), Fact::Yes),
        (elsewhere(false, json!([])), Fact::No),
        (elsewhere(true, json!([])), Fact::Unknown),
        (elsewhere(false, json!([])), Fact::No),
        (on(SYMBOL).account(Value::Null).line(), Fact::Unknown),
    ] {
        bridge.push(&line);
        venue.poll();
        assert_eq!(venue.readout(OTHER).own_open, open);
    }
    let (mut venue, bridge) = long();
    let _ = venue.set_symbol(OTHER);
    let left = venue.readout(SYMBOL).own_open;
    assert_eq!(left, Fact::Yes, "left with a position");
    closed(&mut venue, &bridge, &on(OTHER));
    let listed = venue.readout(SYMBOL).own_open;
    assert_eq!(listed, Fact::No, "listed without it");
}

/// A close answered after the asset was left belongs to that asset: it holds
/// back no exit on the next one, and is not sent again on return.
#[test]
fn a_close_answered_after_leaving_sizes_only_its_own_asset() {
    let (mut venue, bridge) = long();
    bridge.take_sent();
    assert!(venue.flatten().is_empty());
    let id = ids(&bridge.take_sent()).remove(0);
    assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::Yes);
    let _ = venue.set_symbol(OTHER);
    let here = position(601, "buy", 1, 5_000, MAGIC);
    let mut away = on(OTHER).position(here).line();
    let still = json!([{"symbol": SYMBOL, "net_volume": "2", "positions": 1, "orders": 1}]);
    away["own_elsewhere"] = still;
    bridge.push(&away);
    bridge.push(&reply(&id, 10009, "Request executed", 700));
    venue.poll();
    assert_eq!(venue.core().closes_in_flight(), 0);
    let read = venue.readout(SYMBOL);
    assert_eq!(read.exit_unread, Fact::Yes);
    assert_eq!(read.fill_to_fetch, Fact::No, "nothing filled there yet");
    bridge.take_sent();
    assert!(venue.flatten().is_empty());
    let close = only(&bridge.take_sent(), "close");
    assert_eq!(close["volume"], json!("1"), "whole");

    let _ = venue.set_symbol(SYMBOL);
    let working = order(700, "sell", "market", 2, 124_000, MAGIC);
    let held = position(501, "buy", 2, 125_000, MAGIC);
    let back = on(SYMBOL).deal(entry()).position(held).order(working);
    assert!(closed(&mut venue, &bridge, &back).is_empty());
    assert_eq!(venue.core().closes_in_flight(), 1, "still working there");
    bridge.take_sent();
    venue.flatten();
    assert!(bridge.take_sent().is_empty(), "not sent twice");
}

/// Seen in the account's list while another asset is read, and asked for once.
#[test]
fn a_fill_on_an_asset_left_is_noticed_once() {
    let (mut venue, bridge) = long();
    let _ = venue.set_symbol(OTHER);
    let read = venue.readout(SYMBOL).fill_to_fetch;
    assert_eq!(read, Fact::Unknown, "not listed yet");
    let still = json!([{"symbol": SYMBOL, "net_volume": "2", "positions": 1, "orders": 0}]);
    let torn = json!([{"symbol": SYMBOL, "net_volume": "?", "positions": 1, "orders": 0}]);
    for (own, unknown, fill) in [
        (still, false, Fact::No),
        (torn, false, Fact::Unknown),
        (json!([]), true, Fact::Unknown),
    ] {
        let mut line = on(OTHER).line();
        line["own_elsewhere"] = own;
        line["own_elsewhere_unknown"] = json!(unknown);
        bridge.push(&line);
        venue.poll();
        let read = venue.readout(SYMBOL);
        assert_eq!(read.fill_to_fetch, fill, "{line}");
        assert_eq!(read.exit_unread, Fact::No, "holds no entry elsewhere");
    }
    closed(&mut venue, &bridge, &on(OTHER));
    let read = venue.readout(SYMBOL);
    assert_eq!(
        (read.exit_unread, read.fill_to_fetch),
        (Fact::Yes, Fact::Yes)
    );
    let _ = venue.set_symbol(SYMBOL);
    let _ = venue.set_symbol(OTHER);
    closed(&mut venue, &bridge, &on(OTHER));
    let read = venue.readout(SYMBOL);
    assert_eq!(read.exit_unread, Fact::Yes, "still not read");
    assert_eq!(read.fill_to_fetch, Fact::No, "but asked for");
}

/// A venue built anew is attached before it logs in: with no close sent, it
/// must hold no tab and no entry.
#[test]
fn before_any_account_is_known_no_exit_is_unread() {
    let (venue, _bridge) = venue();
    for symbol in [SYMBOL, OTHER] {
        let read = SymbolReadout {
            own_open: Fact::Unknown,
            exit_unread: Fact::No,
            fill_to_fetch: Fact::Unknown,
        };
        assert_eq!(venue.readout(symbol), read, "{symbol}");
    }
}

/// The link breaks before a close is answered, and the new one brings its deal
/// before the answer: nothing is on its way any more, so the next exit is not
/// held back.
#[test]
fn a_close_answered_after_its_deal_is_not_on_its_way() {
    let (mut venue, bridge) = long();
    bridge.take_sent();
    assert!(venue.flatten().is_empty());
    let id = ids(&bridge.take_sent()).remove(0);
    bridge.disconnect();
    venue.poll();
    bridge.connect("bridge-1");
    let filled = deal(903, 700, 501, "sell", "out", "expert", 2, 124_900);
    let back = on(SYMBOL).deal(entry()).deal(filled);
    assert_eq!(closed(&mut venue, &bridge, &back), ["-200"]);
    bridge.push(&reply(&id, 10009, "Request executed", 700));
    venue.poll();
    assert_eq!(venue.core().closes_in_flight(), 0);
    assert_eq!(venue.readout(SYMBOL).exit_unread, Fact::No);
}

/// The terminal cannot be read for a while: what was read last stays, is not
/// taken as read, and nothing is sent. Another account's screen starts empty.
#[test]
fn an_account_that_cannot_be_read_does_not_look_flat() {
    let (mut venue, bridge) = long();
    let out = on(SYMBOL).account(Value::Null);
    for _ in 0..4 {
        assert!(closed(&mut venue, &bridge, &out).is_empty());
        assert_eq!(venue.position().expect("still shown").quantity, dec(2));
        assert!(!venue.is_read() && !venue.is_idle());
    }
    assert!(venue.core().unreconciled().is_empty(), "nothing to compare");
    bridge.take_sent();
    venue.tick(100);
    let blocked = VenueEvent::Rejected(RejectReason::Blocked(NO_ACCOUNT));
    assert_eq!(venue.flatten(), [blocked]);
    assert!(bridge.take_sent().is_empty());
    let other = on(SYMBOL).account(account(LOGIN + 1, "demo", "exchange"));
    log_in(&mut venue, &bridge, &other);
    assert!(venue.position().is_none(), "not this account's");
}

/// Stopped and reversed by hand while the account was not read: a press on the
/// first state back closes what is there now, or says why not.
#[test]
fn a_flatten_after_an_absence_is_sized_on_what_is_there_now() {
    let (mut venue, bridge) = long();
    let out = on(SYMBOL).account(Value::Null);
    assert!(closed(&mut venue, &bridge, &out).is_empty());
    let back = on(SYMBOL)
        .position(position(502, "sell", 1, 125_000, MAGIC))
        .deal(entry())
        .deal(deal(903, 700, 501, "sell", "out", "client", 2, 124_900))
        .deal(deal(904, 701, 502, "sell", "in", "client", 1, 124_900));
    closed(&mut venue, &bridge, &back);
    bridge.take_sent();
    venue.tick(100);
    let events = venue.flatten();
    let sent = bridge.take_sent();
    let closes: Vec<_> = sent.iter().filter(|line| line["type"] == "close").collect();
    match closes.as_slice() {
        [] => assert!(!events.is_empty(), "neither sent nor said"),
        [close] => {
            assert_eq!(close["position"], 502);
            assert_eq!(close["volume"], "1");
        }
        many => panic!("{many:?}"),
    }
}
