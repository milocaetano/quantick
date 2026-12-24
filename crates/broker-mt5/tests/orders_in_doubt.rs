//! A new order with no clear answer may be live: entries on its symbol and
//! account wait until it is shown or acknowledged, and nothing else does.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::reconcile::{MismatchKind, ORDER_IN_DOUBT, UNRECONCILED};
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, RejectReason, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use serde_json::{Value, json};
use support::{
    LOGIN, MAGIC, SYMBOL, Snapshot, account, connected, deal, dec, log_in, notices, only, order,
    position, reply,
};

fn limit() -> OrderIntent {
    OrderIntent::limit(Side::Buy, dec(1), dec(124_000))
}

/// Send `intent`, answer it with `answer` and return its request id.
fn answered(
    venue: &mut Mt5Venue,
    bridge: &FakeBridgeHandle,
    intent: OrderIntent,
    mut answer: Value,
) -> (String, Vec<VenueEvent>) {
    let placed = venue.submit(intent);
    assert!(matches!(placed[..], [VenueEvent::Placed(_)]), "{placed:?}");
    let id = only(&bridge.take_sent(), "submit")["id"].clone();
    answer["type"] = json!("reply");
    answer["id"] = id.clone();
    bridge.push(&answer);
    (id.as_str().unwrap().to_owned(), venue.poll())
}

fn code(retcode: i64) -> Value {
    json!({"retcode": retcode, "comment": "said", "order": 0})
}

fn error(text: &str) -> Value {
    json!({"retcode": null, "error": text})
}

/// A venue with one buy limit in doubt, and that order's request id.
fn in_doubt() -> (Mt5Venue, FakeBridgeHandle, String) {
    let (mut venue, bridge) = connected();
    let (id, _) = answered(&mut venue, &bridge, limit(), code(10012));
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
    (venue, bridge, id)
}

fn push(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, line: &Value) -> Vec<VenueEvent> {
    bridge.push(line);
    venue.poll()
}

fn doubts(venue: &Mt5Venue) -> usize {
    let report = venue.core().reconcile_report();
    let doubted = |kind: &MismatchKind| matches!(kind, MismatchKind::OrderInDoubt { .. });
    report.unacked().filter(|m| doubted(&m.kind)).count()
}

/// What each answer to a new order means: refused, and it is gone; or in
/// doubt, and it is said, listed, and entries wait.
#[test]
fn an_answer_is_a_listed_refusal_or_a_doubt() {
    let refused = [
        10004, 10006, 10007, 10013, 10014, 10015, 10016, 10017, 10018, 10019, 10020, 10021, 10022,
        10024, 10026, 10027, 10029, 10030, 10032, 10033, 10034, 10035, 10036, 10038, 10039, 10040,
        10041, 10042, 10043, 10044, 10045, 10046,
    ];
    let open = [0, 1, 10005, 10011, 10012, 10023, 10028, 10031, 10037, 10047];
    let nothing = |cause: &str| error(&format!("order_send returned nothing ({cause}): said"));
    let mut cases: Vec<(Value, bool)> = Vec::new();
    cases.extend(refused.map(|retcode| (code(retcode), false)));
    cases.extend(open.map(|retcode| (code(retcode), true)));
    cases.extend(["-2", "-8"].map(|cause| (nothing(cause), false)));
    cases.extend(
        [
            "1", "-1", "-3", "-6", "-10000", "-10001", "-10002", "-10005", "-20",
        ]
        .map(|cause| (nothing(cause), true)),
    );
    cases.push((error("a text no bridge says today"), true));
    // The terminal's own words never make a sent order look unsent.
    cases.push((
        error("order_send returned nothing (-1): x is missing"),
        true,
    ));
    cases.push((json!({"retcode": null}), true));
    for (answer, doubt) in cases {
        let (mut venue, bridge) = connected();
        let (_, events) = answered(&mut venue, &bridge, limit(), answer.clone());
        let unknown = matches!(
            events[..],
            [VenueEvent::Notice(VenueNotice::OutcomeUnknown {
                request: VenueRequest::Submit,
                id: Some(_)
            })]
        );
        let rejected = matches!(events[..], [VenueEvent::Rejected(_)]);
        assert_eq!((unknown, rejected), (doubt, !doubt), "{answer}: {events:?}");
        let block = doubt.then_some(ORDER_IN_DOUBT);
        assert_eq!(venue.entry_block(), block, "{answer}");
        assert_eq!(doubts(&venue), usize::from(doubt), "{answer}");
    }
}

/// Every text the bridge refuses with before `order_send`, as its own suite
/// (`test_exec.py`) proves it says them.
#[test]
fn a_refusal_before_the_terminal_was_asked_is_never_a_doubt() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../bridge/mt5/tests/unsent_refusals.json"
    ))
    .unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let text = case["error"].as_str().unwrap();
        let (mut venue, bridge) = connected();
        let (_, events) = answered(&mut venue, &bridge, limit(), error(text));
        assert!(matches!(events[..], [VenueEvent::Rejected(_)]), "{text}");
        assert_eq!(venue.entry_block(), None, "{text}");
        assert!(venue.is_idle(), "{text}: no exit waits for it either");
    }
    let (mut venue, bridge) = connected();
    let halted = json!({"retcode": null, "error": "latched", "code": "kill.halted"});
    let (_, events) = answered(&mut venue, &bridge, limit(), halted);
    assert_eq!(events, [VenueEvent::Rejected(RejectReason::KillHalted)]);
    assert_eq!(doubts(&venue), 0);
}

#[test]
fn an_order_in_doubt_is_named_and_refuses_an_entry_and_a_reverse() {
    let (mut venue, bridge) = connected();
    let held = Snapshot::new().position(position(77, "buy", 1, 125_000, MAGIC));
    push(&mut venue, &bridge, &held.line());
    let buy = OrderIntent::market(Side::Buy, dec(3));
    let (id, events) = answered(&mut venue, &bridge, buy, code(10031));
    let [VenueEvent::Notice(notice)] = &events[..] else {
        panic!("{events:?}");
    };
    let said = notice.to_string();
    assert!(said.contains("may be live") && said.contains("check the terminal"));
    let report = venue.core().reconcile_report();
    let shown: Vec<String> = report.unacked().map(ToString::to_string).collect();
    let line =
        format!("order may be live: buy 3 {SYMBOL} at market - check the terminal (comment {id})");
    assert_eq!(shown, [line]);
    let blocked = [VenueEvent::Rejected(RejectReason::Blocked(ORDER_IN_DOUBT))];
    // Reverse is one market order for twice the position.
    let reverse = OrderIntent::market(Side::Sell, dec(2));
    for entry in [limit(), reverse] {
        assert_eq!(venue.submit(entry), blocked);
    }
    assert!(
        bridge.take_sent().is_empty(),
        "nothing sent, nothing resent"
    );
}

/// Only the order itself settles it: absence, time, another order, or an
/// ending the bridge does not know do not.
#[test]
fn a_state_settles_a_doubt_only_by_showing_the_order() {
    let tagged = |mut line: Value, id: &str| {
        line["comment"] = json!(id);
        line
    };
    let resting = || order(501, "buy", "limit", 1, 124_000, MAGIC);
    let filled = || deal(901, 501, 501, "buy", "in", "expert", 1, 124_000);
    for ticket in [0, 501] {
        for (what, by_ticket, by_tag) in [
            ("nothing", false, false),
            ("another order", false, false),
            ("working", true, true),
            ("a deal", true, true),
            ("canceled", true, false),
            ("rejected", true, false),
            ("unknown", false, false),
        ] {
            let (mut venue, bridge) = connected();
            let answer = json!({"retcode": 10012, "order": ticket});
            let (id, _) = answered(&mut venue, &bridge, limit(), answer);
            let state = match what {
                "another order" => {
                    let other = order(640, "buy", "limit", 1, 124_000, MAGIC);
                    Snapshot::new().order(tagged(other, "s1-999"))
                }
                "working" => Snapshot::new().order(tagged(resting(), &id)),
                "a deal" => Snapshot::new()
                    .deal(tagged(filled(), &id))
                    .position(position(501, "buy", 1, 124_000, MAGIC)),
                "nothing" => Snapshot::new(),
                ending => Snapshot::new().closed(501, ending),
            };
            push(&mut venue, &bridge, &state.line());
            let settled = by_tag || (ticket == 501 && by_ticket);
            assert_eq!(doubts(&venue), usize::from(!settled), "{what}, {ticket}");
        }
    }
}

/// An older bridge says no comment: a ticketless order it lists settles
/// nothing, and the acknowledgement does.
#[test]
fn without_a_comment_or_a_ticket_only_the_trader_settles_it() {
    let (mut venue, bridge, _) = in_doubt();
    let listed = Snapshot::new().order(order(501, "buy", "limit", 1, 124_000, MAGIC));
    for now in 1..20 {
        push(&mut venue, &bridge, &listed.line());
        venue.tick(now * 1_000);
    }
    assert_eq!(venue.working_orders().len(), 1, "shown all the same");
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "19 s later");
    let revision = venue.core().reconcile_report().revision;
    assert!(BrokerVenue::ack_doubts(&mut venue, revision - 1).is_err());
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
    BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
    BrokerVenue::ack_reconcile(&mut venue, revision).unwrap();
    push(&mut venue, &bridge, &listed.line());
    assert_eq!(
        venue.entry_block(),
        None,
        "one press for the order found too"
    );
}

/// Found resting, it is a known order: no acknowledgement is asked for, and
/// it is cancelled like any other.
#[test]
fn a_limit_found_resting_needs_no_acknowledgement() {
    let (mut venue, bridge, id) = in_doubt();
    let mut line = order(501, "buy", "limit", 1, 124_000, MAGIC);
    line["comment"] = json!(id);
    for _ in 0..3 {
        push(
            &mut venue,
            &bridge,
            &Snapshot::new().order(line.clone()).line(),
        );
        assert_eq!(venue.entry_block(), None);
    }
    let found = venue.working_orders()[0].id;
    venue.cancel(found);
    assert_eq!(only(&bridge.take_sent(), "cancel")["order"], 501);
}

/// A restart, a silence and an answer that never comes leave the same doubt.
#[test]
fn a_restart_a_silence_and_no_answer_put_the_order_in_doubt() {
    for lost in ["restart", "silence", "no answer"] {
        let (mut venue, bridge) = connected();
        venue.submit(limit());
        bridge.take_sent();
        match lost {
            "restart" => {
                bridge.disconnect();
                bridge.connect("bridge-2");
            }
            "silence" => {
                venue.tick(7_000);
            }
            _ => {
                for now in 1..8 {
                    push(&mut venue, &bridge, &Snapshot::new().line());
                    venue.tick(now * 1_000);
                }
            }
        }
        venue.poll();
        for _ in 0..2 {
            push(&mut venue, &bridge, &Snapshot::new().line());
        }
        assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "{lost}");
        assert!(
            bridge
                .take_sent()
                .iter()
                .all(|sent| sent["type"] != "submit"),
            "{lost}: nothing resent"
        );
        let revision = venue.core().reconcile_report().revision;
        BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
        assert_eq!(venue.entry_block(), None, "{lost}");
    }
}

/// Neither a close queued at the exchange, an unread account, a lost link nor
/// a market with no price keeps the trader from clearing a doubt.
#[test]
fn a_doubt_is_acknowledged_whatever_else_waits() {
    for waits in ["a queued close", "the account unread", "the link down"] {
        let (mut venue, bridge, held) = held_with_doubt(Side::Buy);
        wait(&mut venue, &bridge, &held, [1, 9]);
        match waits {
            "a queued close" => {
                venue.close(CloseAmount::All);
                let close = only(&bridge.take_sent(), "close");
                bridge.push(&reply(close["id"].as_str().unwrap(), 10009, "done", 900));
                let queued = order(900, "sell", "market", 1, 0, MAGIC);
                wait(&mut venue, &bridge, &held.clone().order(queued), [9, 60]);
            }
            "the account unread" => {
                let mut line = held.line();
                line["own_elsewhere_unknown"] = json!(true);
                push(&mut venue, &bridge, &line);
            }
            _ => {
                bridge.disconnect();
                venue.poll();
            }
        }
        assert_eq!(venue.mark_timestamp_ms(), None, "no price yet");
        let report = venue.core().reconcile_report();
        assert_eq!(report.paused, waits != "the link down", "{waits}");
        assert!(BrokerVenue::ack_doubts(&mut venue, report.revision + 1).is_err());
        assert_eq!(doubts(&venue), 1, "{waits}: not the list that was shown");
        BrokerVenue::ack_doubts(&mut venue, report.revision).unwrap();
        assert_eq!(doubts(&venue), 0, "{waits}");
        if report.paused {
            // A mismatch keeps its own rule.
            assert!(BrokerVenue::ack_reconcile(&mut venue, report.revision).is_err());
        }
    }
}

/// Each acknowledgement clears its own kind alone.
#[test]
fn a_doubt_and_a_mismatch_are_acknowledged_apart() {
    for doubt_first in [true, false] {
        let (mut venue, bridge, _) = in_doubt();
        let stray = Snapshot::new().order(order(777, "sell", "limit", 1, 126_000, MAGIC));
        for _ in 0..2 {
            push(&mut venue, &bridge, &stray.line());
        }
        let revision = venue.core().reconcile_report().revision;
        if doubt_first {
            BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
            assert_eq!(venue.entry_block(), Some(UNRECONCILED));
            BrokerVenue::ack_reconcile(&mut venue, revision).unwrap();
        } else {
            BrokerVenue::ack_reconcile(&mut venue, revision).unwrap();
            assert!(!venue.core().unreconciled().is_empty());
            assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT));
            BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
        }
        assert_eq!(venue.entry_block(), None);
    }
}

/// The same bridge says it never received the order: it cannot be live.
#[test]
fn an_order_the_bridge_never_received_blocks_nothing() {
    let (mut venue, bridge) = connected();
    venue.submit(limit());
    bridge.take_sent();
    bridge.disconnect();
    bridge.connect("bridge-1");
    venue.poll();
    let asked = only(&bridge.take_sent(), "submit");
    let answer = json!({"type": "reply", "id": asked["id"], "retcode": null, "unknown": true});
    push(&mut venue, &bridge, &answer);
    push(&mut venue, &bridge, &Snapshot::new().line());
    assert_eq!(venue.entry_block(), None);
}

/// The bridge wakes after a silence and answers what was given up on.
#[test]
fn a_late_answer_ends_a_doubt_or_names_its_ticket() {
    let expired = "expired 900 ms ago: quantick stopped waiting for it - not executed";
    for (answer, refused, shown) in [
        (error(expired), true, true),
        (code(10019), true, true),
        (reply("", 10009, "done", 501), false, true),
        (code(10012), false, false),
    ] {
        let (mut venue, bridge) = connected();
        venue.submit(limit());
        let id = only(&bridge.take_sent(), "submit")["id"].clone();
        venue.tick(7_000);
        let mut late = answer.clone();
        (late["type"], late["id"]) = (json!("reply"), id);
        let events = push(&mut venue, &bridge, &late);
        let rejected = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
        assert_eq!(events.iter().any(rejected), refused, "{answer}");
        assert_eq!(doubts(&venue), usize::from(!refused), "{answer}");
        // No comment on it: only the ticket can name it.
        let listed = order(501, "buy", "limit", 1, 124_000, MAGIC);
        push(&mut venue, &bridge, &Snapshot::new().order(listed).line());
        assert_eq!(doubts(&venue), usize::from(!shown), "{answer}");
    }
}

/// A doubt holds its own symbol and login, and is still there on return.
#[test]
fn a_doubt_holds_only_its_symbol_and_login() {
    let (mut venue, bridge, _) = in_doubt();
    let on = |symbol: &str, login: u64| {
        let mut state = Snapshot::new().account(account(login, "demo", "exchange"));
        state.symbol = symbol.to_owned();
        state
    };
    let _ = Mt5Venue::set_symbol(&mut venue, "WDOF27");
    push(&mut venue, &bridge, &on("WDOF27", LOGIN).line());
    assert_eq!(venue.entry_block(), None, "another symbol");
    let _ = Mt5Venue::set_symbol(&mut venue, SYMBOL);
    push(&mut venue, &bridge, &on(SYMBOL, LOGIN).line());
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "back on it");
    log_in(&mut venue, &bridge, &on(SYMBOL, LOGIN + 1));
    assert_eq!(venue.entry_block(), None, "another login");
    let named = format!("{SYMBOL} on login {LOGIN}");
    assert_eq!(venue.core().doubt_on(), Some(named));
    log_in(&mut venue, &bridge, &on(SYMBOL, LOGIN));
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "logged in again");
}

/// Long 1 with an order of `side` in doubt and one limit resting.
fn held_with_doubt(side: Side) -> (Mt5Venue, FakeBridgeHandle, Snapshot) {
    let (mut venue, bridge) = connected();
    let held = Snapshot::new()
        .position(position(77, "buy", 1, 125_000, MAGIC))
        .order(order(620, "buy", "limit", 1, 124_000, MAGIC));
    push(&mut venue, &bridge, &held.line());
    let intent = OrderIntent::market(side, dec(1));
    answered(&mut venue, &bridge, intent, code(10012));
    assert_eq!(doubts(&venue), 1);
    (venue, bridge, held)
}

/// `seconds` go by with the bridge saying `state` once each.
fn wait(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot, seconds: [i64; 2]) {
    for second in seconds[0]..seconds[1] {
        push(venue, bridge, &state.line());
        venue.tick(second * 1_000);
    }
}

fn never_refused(events: &[VenueEvent], case: &str) {
    let refused = |event: &VenueEvent| matches!(event, VenueEvent::Rejected(_));
    assert!(!events.iter().any(refused), "{case}: {events:?}");
}

#[test]
fn a_cancel_is_never_held_by_an_order_in_doubt() {
    for (late, side) in [(false, Side::Buy), (true, Side::Sell)] {
        let (mut venue, bridge, held) = held_with_doubt(side);
        if late {
            wait(&mut venue, &bridge, &held, [1, 9]);
        }
        let resting = venue.working_orders()[0].id;
        never_refused(&venue.cancel(resting), "cancel");
        assert_eq!(only(&bridge.take_sent(), "cancel")["order"], 620);
        assert_eq!(doubts(&venue), 1);
    }
}

/// A close and a flatten send what the order in doubt cannot take at once,
/// and the rest once six seconds are over and the position was read again,
/// though it never arrives.
#[test]
fn a_close_and_a_flatten_are_never_refused_by_an_order_in_doubt() {
    for flatten in [false, true] {
        for (side, at_once) in [(Side::Buy, true), (Side::Sell, false)] {
            let case = format!("flatten {flatten}, {side:?} in doubt");
            let (mut venue, bridge, held) = held_with_doubt(side);
            let events = if flatten {
                venue.flatten()
            } else {
                venue.close(CloseAmount::All)
            };
            never_refused(&events, &case);
            assert_eq!(notices(&events), [VenueNotice::ExitWaits], "{case}");
            let sent = bridge.take_sent();
            let is_close = |line: &&Value| line["type"] == "close";
            assert_eq!(sent.iter().any(|l| is_close(&l)), at_once, "{case}");
            if at_once {
                continue;
            }
            // The cancel of the resting limit is answered; the order in doubt never is.
            for cancel in sent.iter().filter(|line| line["type"] == "cancel") {
                let id = cancel["id"].as_str().unwrap();
                bridge.push(&reply(id, 10009, "done", 620));
            }
            let mut flat = held.clone();
            if flatten {
                flat.orders.clear();
            }
            wait(&mut venue, &bridge, &flat, [1, 9]);
            let sent = bridge.take_sent();
            assert_eq!(only(&sent, "close")["volume"], "1", "{case}");
            assert_eq!(doubts(&venue), 1, "{case}: entries still wait");
        }
    }
}

/// It fills while the exit waits: the exit sends nothing that would open the
/// other side. It fills long after: it is shown, and an exit takes it off.
#[test]
fn an_order_in_doubt_that_fills_late_is_left_to_the_exit() {
    let (mut venue, bridge, held) = held_with_doubt(Side::Sell);
    venue.close(CloseAmount::All);
    let out = deal(901, 501, 77, "sell", "out", "expert", 1, 125_000);
    let mut flat = held;
    flat.positions.clear();
    push(&mut venue, &bridge, &flat.clone().deal(out).line());
    wait(&mut venue, &bridge, &flat, [1, 10]);
    assert!(venue.position().is_none());
    assert!(
        bridge
            .take_sent()
            .iter()
            .all(|line| line["type"] != "close")
    );

    let (mut venue, bridge) = connected();
    let buy = OrderIntent::market(Side::Buy, dec(1));
    let (id, _) = answered(&mut venue, &bridge, buy, code(10012));
    wait(&mut venue, &bridge, &Snapshot::new(), [1, 60]);
    assert_eq!(venue.entry_block(), Some(ORDER_IN_DOUBT), "a minute later");
    let mut fill = deal(901, 501, 501, "buy", "in", "expert", 1, 125_000);
    fill["comment"] = json!(id);
    let long = Snapshot::new().position(position(501, "buy", 1, 125_000, MAGIC));
    push(&mut venue, &bridge, &long.clone().deal(fill).line());
    assert_eq!(venue.entry_block(), None, "shown, so settled");
    never_refused(&venue.flatten(), "late fill");
    assert_eq!(only(&bridge.take_sent(), "close")["volume"], "1");
}

/// Two buys on their way, the first in doubt, the second accepted without a
/// ticket: the first one's deal settles the first and leaves the second, also
/// when the trader acknowledged the first before it came.
#[test]
fn the_deal_of_an_order_in_doubt_is_not_taken_for_another_order() {
    for acknowledged in [false, true] {
        a_doubted_deal_leaves_the_second_order(acknowledged);
    }
}

fn a_doubted_deal_leaves_the_second_order(acknowledged: bool) {
    let (mut venue, bridge) = connected();
    let buy = || OrderIntent::market(Side::Buy, dec(1));
    venue.submit(buy());
    venue.submit(buy());
    let sent = bridge.take_sent();
    for (line, mut answer) in sent.iter().zip([code(10012), code(10009)]) {
        (answer["type"], answer["id"]) = (json!("reply"), line["id"].clone());
        push(&mut venue, &bridge, &answer);
    }
    assert_eq!(doubts(&venue), 1);
    if acknowledged {
        let revision = venue.core().reconcile_report().revision;
        BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
    }
    let mut fill = deal(901, 501, 501, "buy", "in", "expert", 1, 125_000);
    fill["comment"] = sent[0]["id"].clone();
    let long = Snapshot::new().position(position(501, "buy", 1, 125_000, MAGIC));
    push(&mut venue, &bridge, &long.deal(fill).line());
    assert_eq!(doubts(&venue), 0, "the first is shown");
    let mut entries = Vec::new();
    venue.in_flight_entries(&mut entries);
    assert_eq!(entries.len(), 1, "the second is still on its way");
}

#[test]
fn the_kill_switch_is_never_held_by_an_order_in_doubt() {
    let (mut venue, bridge, _) = held_with_doubt(Side::Sell);
    never_refused(&venue.halt(), "halt");
    only(&bridge.take_sent(), "halt");
    assert!(venue.halted());
    never_refused(&venue.resume(), "resume");
    only(&bridge.take_sent(), "resume");
}

/// Its deal is read before the unclear answer: the order is shown already.
/// Nothing else is taken for it: not a deal that does not name it.
#[test]
fn an_unclear_answer_after_the_deal_of_its_order_raises_no_doubt() {
    for named in [true, false] {
        for quantity in [1, 3] {
            let (mut venue, bridge) = connected();
            venue.submit(OrderIntent::market(Side::Buy, dec(quantity)));
            let id = only(&bridge.take_sent(), "submit")["id"].clone();
            let mut fill = deal(901, 501, 501, "buy", "in", "expert", 1, 125_000);
            if named {
                fill["comment"] = id.clone();
            }
            let long = Snapshot::new().position(position(501, "buy", 1, 125_000, MAGIC));
            push(&mut venue, &bridge, &long.clone().deal(fill).line());
            let mut answer = code(10012);
            (answer["type"], answer["id"]) = (json!("reply"), id);
            push(&mut venue, &bridge, &answer);
            push(&mut venue, &bridge, &long.line());
            let case = format!("named {named}, {quantity}");
            assert_eq!(doubts(&venue), usize::from(!named), "{case}");
            assert_eq!(venue.core().doubt_on().is_some(), !named, "{case}");
            assert!(venue.position().is_some(), "{case}");
        }
    }
}

/// An order that may be live is reported from the moment it is sent until it
/// is answered, shown or acknowledged, also from another symbol.
#[test]
fn an_order_not_answered_or_in_doubt_is_known_from_any_symbol() {
    let (mut venue, bridge) = connected();
    assert_eq!(venue.core().doubt_on(), None);
    venue.submit(limit());
    bridge.take_sent();
    assert_eq!(
        venue.core().doubt_on().as_deref(),
        Some(SYMBOL),
        "not answered yet"
    );
    let _ = Mt5Venue::set_symbol(&mut venue, "WDOF27");
    assert_eq!(
        venue.core().doubt_on().as_deref(),
        Some(SYMBOL),
        "from another symbol"
    );

    let (mut venue, bridge) = connected();
    answered(&mut venue, &bridge, limit(), reply("", 10009, "done", 501));
    assert_eq!(venue.core().doubt_on(), None, "taken");
}

/// A limit has no ticket to cancel it by until it is answered. If the answer
/// never says one, Flatten did not cancel it, and that is said.
#[test]
fn a_flatten_that_could_not_cancel_a_limit_in_doubt_says_so() {
    let not_cancelled = VenueEvent::Notice(VenueNotice::NotSent {
        request: VenueRequest::Cancel,
    });
    for flatten in [true, false] {
        for answer in [true, false] {
            let (mut venue, bridge) = connected();
            venue.submit(limit());
            let id = only(&bridge.take_sent(), "submit")["id"].clone();
            if flatten {
                venue.flatten();
            }
            let mut said = Vec::new();
            if answer {
                let mut line = code(10012);
                (line["type"], line["id"]) = (json!("reply"), id);
                said.extend(push(&mut venue, &bridge, &line));
            }
            for now in 1..9 {
                said.extend(push(&mut venue, &bridge, &Snapshot::new().line()));
                said.extend(venue.tick(now * 1_000));
            }
            assert_eq!(doubts(&venue), 1);
            let times = said.iter().filter(|event| **event == not_cancelled).count();
            assert_eq!(times, usize::from(flatten), "answered {answer}: {said:?}");
        }
    }
}

/// The bridge died before it answered and may never be back: the trader can
/// still acknowledge the order, and a later answer raises it no more.
#[test]
fn an_order_the_link_lost_before_its_answer_can_be_acknowledged() {
    for (back, acknowledged) in [("bridge-1", true), ("bridge-2", true), ("bridge-1", false)] {
        let (mut venue, bridge) = connected();
        let shown = venue.core().reconcile_report().revision;
        venue.submit(limit());
        let id = only(&bridge.take_sent(), "submit")["id"].clone();
        assert_eq!(doubts(&venue), 0, "its answer may still come");
        bridge.disconnect();
        venue.poll();
        venue.tick(60_000);
        assert_eq!(doubts(&venue), 1);
        assert_eq!(venue.core().doubt_on().as_deref(), Some(SYMBOL));
        assert!(BrokerVenue::ack_doubts(&mut venue, shown).is_err());
        if acknowledged {
            let revision = venue.core().reconcile_report().revision;
            BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
            assert_eq!(venue.core().doubt_on(), None, "the tab is free");
        }
        bridge.connect(back);
        venue.poll();
        let asked = bridge.take_sent();
        let asked = asked.iter().any(|line| line["type"] == "submit");
        assert_eq!(asked, !acknowledged, "asked for its answer only");
        let mut answer = code(10012);
        (answer["type"], answer["id"]) = (json!("reply"), id);
        push(&mut venue, &bridge, &answer);
        for _ in 0..2 {
            push(&mut venue, &bridge, &Snapshot::new().line());
        }
        assert_eq!(doubts(&venue), usize::from(!acknowledged), "{back}");
        let blocked = (!acknowledged).then_some(ORDER_IN_DOUBT);
        assert_eq!(venue.entry_block(), blocked, "{back}");
    }
}

/// Long 3, a sell in doubt and a close taken without a ticket. A sell's deal
/// that names its request is counted for that one alone. Without a name, as
/// from an old bridge, it is the close's once the sell had its time.
#[test]
fn a_deal_that_names_its_request_is_no_other_requests() {
    for (names, late, dropped) in [
        ("the sell", false, true),
        ("the sell", true, true),
        ("the close", false, false),
        ("the close", true, false),
        ("nothing", false, true),
        ("nothing", true, false),
    ] {
        let (mut venue, bridge) = connected();
        let held = |volume| Snapshot::new().position(position(77, "buy", volume, 125_000, MAGIC));
        push(&mut venue, &bridge, &held(3).line());
        let sell = OrderIntent::market(Side::Sell, dec(1));
        let (sell, _) = answered(&mut venue, &bridge, sell, code(10012));
        let start = if late { 9 } else { 1 };
        wait(&mut venue, &bridge, &held(3), [1, start]);
        venue.close(CloseAmount::Partial(dec(1)));
        let close = only(&bridge.take_sent(), "close")["id"].clone();
        push(
            &mut venue,
            &bridge,
            &reply(close.as_str().unwrap(), 10009, "done", 0),
        );
        let mut fill = deal(950, 950, 77, "sell", "out", "expert", 1, 125_000);
        match names {
            "the sell" => fill["comment"] = json!(sell),
            "the close" => fill["comment"] = close,
            _ => {}
        }
        push(&mut venue, &bridge, &held(2).deal(fill).line());
        let mut said = Vec::new();
        for second in start..start + 9 {
            said.extend(push(&mut venue, &bridge, &held(2).line()));
            said.extend(venue.tick(second * 1_000));
        }
        let unknown = VenueEvent::Notice(VenueNotice::OutcomeUnknown {
            request: VenueRequest::Close,
            id: None,
        });
        let case = format!("names {names}, late {late}: {said:?}");
        assert_eq!(said.contains(&unknown), dropped, "{case}");
        assert_eq!(doubts(&venue), usize::from(names != "the sell"), "{case}");
        assert_eq!(venue.position().unwrap().quantity, dec(2), "{case}");
    }
}

/// Two buys taken without a ticket: the deal of the second leaves the first
/// on its way.
#[test]
fn a_deal_that_names_an_entry_is_not_the_other_ones() {
    let (mut venue, bridge) = connected();
    let mut placed = Vec::new();
    for quantity in [1, 2] {
        let buy = OrderIntent::market(Side::Buy, dec(quantity));
        placed.push(answered(&mut venue, &bridge, buy, code(10009)).0);
    }
    let mut fill = deal(901, 501, 501, "buy", "in", "expert", 2, 125_000);
    fill["comment"] = json!(placed[1]);
    let long = Snapshot::new().position(position(501, "buy", 2, 125_000, MAGIC));
    push(&mut venue, &bridge, &long.deal(fill).line());
    let mut entries = Vec::new();
    venue.in_flight_entries(&mut entries);
    assert_eq!(entries.len(), 1);
    let left = venue.in_flight_entry(entries[0]).unwrap();
    assert_eq!(left.quantity, dec(1));
}

/// Flatten waits for a buy the bridge died before answering. Acknowledged, the
/// buy may still fill for a while: the exit does not end before it does.
#[test]
fn a_waiting_exit_outlives_the_acknowledgement() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    venue.flatten();
    assert!(venue.exit_waits());
    bridge.take_sent();
    bridge.disconnect();
    venue.poll();
    venue.tick(1_000);
    let revision = venue.core().reconcile_report().revision;
    BrokerVenue::ack_doubts(&mut venue, revision).unwrap();
    bridge.connect("bridge-2");
    venue.poll();
    let watch = only(&bridge.take_sent(), "watch")["id"].clone();
    let answer = json!({"type": "reply", "id": watch, "retcode": null});
    push(&mut venue, &bridge, &answer);
    wait(&mut venue, &bridge, &Snapshot::new(), [2, 5]);
    assert!(venue.exit_waits(), "the buy may still fill");
    let long = Snapshot::new().position(position(501, "buy", 1, 125_000, MAGIC));
    wait(&mut venue, &bridge, &long, [5, 12]);
    let sent = bridge.take_sent();
    let closes = sent.iter().filter(|line| line["type"] == "close").count();
    assert_eq!(closes, 1, "{sent:?}");
}
