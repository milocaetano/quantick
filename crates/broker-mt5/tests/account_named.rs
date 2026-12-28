//! A request names the account it was made for. Refused because another is
//! logged in, it leaves no doubt and is not sent again; one still waiting when
//! the login changes is never sent to the new one.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::reconcile::UNRECONCILED;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, OrderIntent, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use serde_json::{Value, json};
use support::{
    LOGIN, MAGIC, Snapshot, account, deal, dec, log_in, notices, only, order, position, reply,
    venue,
};

const OTHER: u64 = 7;

type Press = fn(&mut Mt5Venue) -> Vec<VenueEvent>;

fn on(login: u64) -> Snapshot {
    Snapshot::new().account(account(login, "demo", "exchange"))
}

fn long(login: u64) -> Snapshot {
    on(login).position(position(77, "buy", 2, 125_000, MAGIC))
}

/// A long of 2 beside a resting buy and a resting sell stop under it.
fn working() -> Snapshot {
    long(LOGIN)
        .order(order(500, "buy", "limit", 1, 124_000, MAGIC))
        .order(order(501, "sell", "stop", 2, 124_500, MAGIC))
}

fn read(first: &Snapshot) -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = venue();
    bridge.connect("bridge-1");
    venue.poll();
    bridge.push(&first.line());
    venue.poll();
    venue.tick(0);
    bridge.take_sent();
    (venue, bridge)
}

/// Every order request sent since the last look.
fn asked(bridge: &FakeBridgeHandle) -> Vec<Value> {
    let kinds = ["submit", "cancel", "modify", "sltp", "close"];
    let sent = bridge.take_sent().into_iter();
    sent.filter(|line| kinds.contains(&line["type"].as_str().unwrap_or_default()))
        .collect()
}

fn amend(venue: &mut Mt5Venue, side: Side, price: i64) -> Vec<VenueEvent> {
    let order = (venue.working_orders().iter()).find(|order| order.side == side);
    let id = order.expect("it rests").id;
    venue.amend_price(id, dec(price))
}

const STOP: i64 = 124_800;

/// Each press over [`working`], what it asks for, and whether it is an exit:
/// told by the position, never by the type of the order.
fn presses() -> [(Press, VenueRequest, bool); 9] {
    [
        (
            |v| v.submit(OrderIntent::market(Side::Buy, dec(1))),
            VenueRequest::Submit,
            false,
        ),
        (
            |v| v.submit(OrderIntent::stop(Side::Buy, dec(1), dec(126_000))),
            VenueRequest::Submit,
            false,
        ),
        (
            |v| v.submit(OrderIntent::stop(Side::Sell, dec(2), dec(STOP))),
            VenueRequest::Submit,
            true,
        ),
        // Reverse is one order for twice the position: it has no second half.
        (
            |v| v.submit(OrderIntent::market(Side::Sell, dec(4))),
            VenueRequest::Submit,
            true,
        ),
        (
            |v| amend(v, Side::Buy, 123_900),
            VenueRequest::Modify,
            false,
        ),
        (
            |v| amend(v, Side::Sell, 124_600),
            VenueRequest::Modify,
            true,
        ),
        (
            |v| {
                let id = v.working_orders()[0].id;
                v.cancel(id)
            },
            VenueRequest::Cancel,
            true,
        ),
        (
            |v| {
                v.amend_bracket(
                    BracketTarget::Position,
                    Bracket::whole(Some(dec(STOP)), None),
                )
            },
            VenueRequest::Stops,
            true,
        ),
        (
            |v| v.close(CloseAmount::Partial(dec(1))),
            VenueRequest::Close,
            true,
        ),
    ]
}

#[test]
fn each_order_request_names_its_account_and_an_exit_says_so() {
    for (at, (press, _, exit)) in presses().into_iter().enumerate() {
        let (mut venue, bridge) = read(&working());
        press(&mut venue);
        let sent = asked(&bridge);
        assert_eq!(sent.len(), 1, "press {at}: {sent:?}");
        let name = json!({"login": LOGIN, "server": "Broker-DEMO"});
        assert_eq!(sent[0]["account"], name, "press {at}");
        assert_eq!(sent[0]["exit"] == true, exit, "press {at}: {sent:?}");
    }
}

/// The same sell stop opens a short while nothing is open, and cannot be told
/// from a protection while a buy is on its way.
#[test]
fn a_stop_order_is_an_entry_when_flat_and_an_exit_when_that_is_not_sure() {
    let stop = || OrderIntent::stop(Side::Sell, dec(1), dec(STOP));
    let (mut venue, bridge) = read(&on(LOGIN));
    venue.submit(stop());
    assert!(only(&bridge.take_sent(), "submit").get("exit").is_none());

    let (mut venue, bridge) = read(&on(LOGIN));
    venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    bridge.take_sent();
    venue.submit(stop());
    assert_eq!(only(&bridge.take_sent(), "submit")["exit"], true);
}

fn refuse(bridge: &FakeBridgeHandle, sent: &Value, code: &str, here: Option<u64>) {
    let logged_in = here.map(|login| json!({"login": login, "server": "Broker-DEMO"}));
    bridge.push(&json!({
        "type": "reply", "id": sent["id"], "retcode": null, "code": code,
        "error": "not executed: it is for another account", "logged_in": logged_in,
    }));
}

/// A flatten of 3 beside a resting buy and a sell stop of 1: two cancels, a
/// close of the 2 the stop cannot take, and 1 that waits.
#[test]
fn a_flatten_refused_in_part_over_the_account_is_dropped_whole() {
    let state = on(LOGIN)
        .position(position(77, "buy", 3, 125_000, MAGIC))
        .order(order(500, "buy", "limit", 1, 124_000, MAGIC))
        .order(order(501, "sell", "stop", 1, 124_500, MAGIC));
    // Which of the three requests are refused; the others are done.
    for refused in [vec![0], vec![1], vec![2], vec![0, 1, 2]] {
        let (mut venue, bridge) = read(&state);
        venue.flatten();
        let sent = asked(&bridge);
        let kinds: Vec<_> = sent.iter().map(|line| line["type"].clone()).collect();
        assert_eq!(kinds, ["cancel", "cancel", "close"]);
        assert_eq!(sent[2]["volume"], "2");
        assert!(venue.core().exit_waits());
        for (at, line) in sent.iter().enumerate() {
            if refused.contains(&at) {
                refuse(&bridge, line, "account.unread", None);
            } else {
                bridge.push(&reply(line["id"].as_str().unwrap(), 10009, "done", 700));
            }
        }
        let said = notices(&venue.poll());
        assert!(!venue.core().exit_waits(), "{refused:?}");
        let cancels = (said.iter())
            .filter(|notice| matches!(notice, VenueNotice::CancelNotSent { .. }))
            .count();
        assert_eq!(cancels, refused.iter().filter(|at| **at < 2).count());
        let cut = |notice: &VenueNotice| matches!(notice, VenueNotice::ExitCut { .. });
        assert!(!said.iter().any(cut), "nothing refused is called sent");
        for second in 1..10 {
            bridge.push(&state.line());
            venue.poll();
            venue.tick(second * 1_000);
        }
        assert_eq!(asked(&bridge), [] as [Value; 0], "{refused:?}");
    }
}

/// The stop of an order that filled in part protects what it filled.
#[test]
fn a_new_stop_of_a_partly_filled_order_is_an_exit() {
    for filled in [false, true] {
        let whole = on(LOGIN).order(order(500, "buy", "limit", 2, 124_000, MAGIC));
        let (mut venue, bridge) = read(&whole);
        if filled {
            let part = on(LOGIN)
                .position(position(77, "buy", 1, 124_000, MAGIC))
                .order(order(500, "buy", "limit", 1, 124_000, MAGIC))
                .deal(deal(900, 500, 77, "buy", "in", "expert", 1, 124_000));
            bridge.push(&part.line());
            venue.poll();
        }
        let id = venue.working_orders()[0].id;
        let stop = Bracket::whole(Some(dec(123_500)), None);
        venue.amend_bracket(BracketTarget::Order(id), stop);
        assert_eq!(only(&bridge.take_sent(), "modify")["exit"] == true, filled);
    }
}

#[test]
fn a_request_refused_over_the_account_leaves_no_doubt_and_is_not_sent_again() {
    for (code, here) in [("account.other", Some(OTHER)), ("account.unread", None)] {
        for (at, (press, request, exit)) in presses().into_iter().enumerate() {
            let (mut venue, bridge) = read(&working());
            let before = venue.working_orders().to_vec();
            press(&mut venue);
            let sent = asked(&bridge);
            refuse(&bridge, &sent[0], code, here);
            let events = venue.poll();
            let made_for = format!("{LOGIN} at Broker-DEMO");
            let said = if request == VenueRequest::Cancel {
                VenueNotice::CancelNotSent {
                    order: format!("order {} (buy 1 WINZ26 @ 124000)", before[0].id),
                    made_for,
                }
            } else {
                VenueNotice::OtherAccount {
                    request,
                    made_for: Some(made_for),
                    logged_in: here.map(|login| format!("{login} at Broker-DEMO")),
                    exit,
                }
            };
            assert_eq!(notices(&events), [said], "press {at}, {code}");
            let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
            assert_eq!(events.iter().filter(|event| refused(event)).count(), 1);
            assert!(matches!(events[0], VenueEvent::Notice(_)), "before it");

            assert_eq!(venue.in_flight(), 0, "press {at}: nothing is left open");
            // A refused close stands in the Trading panel, to be acknowledged.
            let blocked = (request == VenueRequest::Close).then_some(UNRECONCILED);
            assert_eq!(venue.entry_block(), blocked, "press {at}");
            assert_eq!(venue.working_orders(), before, "press {at}: as it was");
            assert_eq!(venue.position().unwrap().stop_loss, None, "press {at}");
            for second in 1..10 {
                bridge.push(&working().line());
                venue.poll();
                venue.tick(second * 1_000);
            }
            assert!(asked(&bridge).is_empty(), "press {at}: never again");
        }
    }
}

/// What still waits for something when the login changes: it was asked for on
/// the first account and goes to neither, not even back on the first.
#[test]
fn an_exit_that_waits_is_never_sent_to_the_next_account() {
    let flatten_behind_a_cancel: Press = |v| v.flatten();
    let close_behind_an_order: Press = |v| {
        v.submit(OrderIntent::market(Side::Buy, dec(1)));
        v.close(CloseAmount::All)
    };
    let cancel_behind_its_ticket: Press = |v| {
        v.submit(OrderIntent::limit(Side::Buy, dec(1), dec(123_000)));
        let id = v.working_orders().last().expect("it rests").id;
        v.cancel(id)
    };
    for (what, press) in [
        ("a flatten behind a cancel", flatten_behind_a_cancel),
        ("a close behind an order", close_behind_an_order),
        ("a cancel behind its ticket", cancel_behind_its_ticket),
    ] {
        let (mut venue, bridge) = read(&working());
        press(&mut venue);
        let sent = asked(&bridge);
        assert!(!sent.is_empty(), "{what}");

        let events = log_in(&mut venue, &bridge, &long(OTHER));
        assert!(notices(&events).contains(&VenueNotice::AccountChanged));
        assert!(!venue.core().exit_waits(), "{what} waits no more");
        let forgotten = notices(&events)
            .into_iter()
            .filter_map(|notice| match notice {
                VenueNotice::CancelNotSent { order, made_for } => Some((order, made_for)),
                _ => None,
            });
        let forgotten: Vec<_> = forgotten.collect();
        if what == "a cancel behind its ticket" {
            let [(order, made_for)] = forgotten.as_slice() else {
                panic!("said once: {forgotten:?}");
            };
            assert!(order.contains("(buy 1 WINZ26 @ 123000)"), "{order}");
            assert_eq!(made_for, &format!("{LOGIN} at Broker-DEMO"));
        } else {
            assert!(forgotten.is_empty(), "{what}: {forgotten:?}");
        }
        for (ticket, line) in (900..).zip(&sent) {
            // The first account's answers still arrive.
            bridge.push(&reply(line["id"].as_str().unwrap(), 10009, "done", ticket));
        }
        for second in 1..10 {
            bridge.push(&long(OTHER).line());
            venue.poll();
            venue.tick(second * 1_000);
        }
        assert_eq!(asked(&bridge), [] as [Value; 0], "{what}: not on the other");

        log_in(&mut venue, &bridge, &long(LOGIN));
        for second in 10..20 {
            bridge.push(&long(LOGIN).line());
            venue.poll();
            venue.tick(second * 1_000);
        }
        assert_eq!(
            asked(&bridge),
            [] as [Value; 0],
            "{what}: nor back on its own"
        );
    }
}

/// The answer was lost with the link: the question names the first account,
/// whoever is logged in by now.
#[test]
fn a_request_asked_about_again_keeps_its_account() {
    let (mut venue, bridge) = read(&long(LOGIN));
    venue.close(CloseAmount::Partial(dec(1)));
    let close = only(&bridge.take_sent(), "close");
    log_in(&mut venue, &bridge, &long(OTHER));
    bridge.disconnect();
    venue.poll();
    bridge.connect("bridge-1");
    venue.poll();
    let again = only(&bridge.take_sent(), "close");
    assert_eq!(again["account"], close["account"]);
    assert_eq!(
        (&again["id"], &again["replay_only"]),
        (&close["id"], &json!(true))
    );
}
