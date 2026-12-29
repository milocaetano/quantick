//! An exit that waits for an order while nobody sees the account: six seconds
//! after the press it is dropped, so that it never closes what the trader did
//! by hand meanwhile. Sooner it goes out, sized on what is open by then.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_engine::Side;
use quantick_trading::{BrokerVenue, OrderIntent, TradingVenue, VenueEvent, VenueNotice};
use serde_json::{Value, json};
use support::{
    MAGIC, Snapshot, connected, dec, ids, log_in, notices, only, order, position, reply,
};

const DROPPED: VenueNotice = VenueNotice::ExitDropped;

/// Long `size` with the app's own number.
fn long(size: i64) -> Snapshot {
    Snapshot::new().position(position(501, "buy", size, 125_000, MAGIC))
}

/// Long 3 and a sell of `sells` at the exchange, then a Flatten at the time 0:
/// what that sell cannot take is closed at once, the rest waits for it.
fn pressed(sells: i64) -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = connected();
    bridge.push(&long(3).line());
    venue.poll();
    venue.submit(OrderIntent::market(Side::Sell, dec(sells)));
    let id = only(&bridge.take_sent(), "submit")["id"].clone();
    bridge.push(&reply(id.as_str().unwrap(), 10009, "done", 700));
    venue.poll();
    assert_eq!(notices(&venue.flatten()), [VenueNotice::ExitWaits]);
    (venue, bridge)
}

/// The volume of every close sent since the last look.
fn closes(bridge: &FakeBridgeHandle) -> Vec<Value> {
    let sent = bridge.take_sent();
    let closes = sent.iter().filter(|line| line["type"] == "close");
    closes.map(|line| line["volume"].clone()).collect()
}

/// The clock goes on to `seconds`, with `state` said once a second.
fn wait(
    venue: &mut Mt5Venue,
    bridge: &FakeBridgeHandle,
    state: Option<&Snapshot>,
    seconds: i64,
) -> Vec<VenueEvent> {
    let mut events = Vec::new();
    for second in 1..=seconds {
        if let Some(state) = state {
            bridge.push(&state.line());
        }
        events.extend(venue.poll());
        events.extend(venue.tick(second * 1_000));
    }
    events
}

/// Logged out until `seconds`, then in again with `state`; what was said
/// while out, and since.
fn log_out(
    venue: &mut Mt5Venue,
    bridge: &FakeBridgeHandle,
    seconds: i64,
    state: &Snapshot,
) -> [Vec<VenueEvent>; 2] {
    let out = Snapshot::new().account(Value::Null);
    let gone = wait(venue, bridge, Some(&out), seconds);
    let back = log_in(venue, bridge, state);
    [gone, back]
}

/// Three more states: every close sent since the last look.
fn later(venue: &mut Mt5Venue, bridge: &FakeBridgeHandle, state: &Snapshot) -> Vec<Value> {
    let mut sent = closes(bridge);
    for _ in 0..3 {
        bridge.push(&state.line());
        venue.poll();
        sent.extend(closes(bridge));
    }
    sent
}

#[test]
fn a_log_out_of_three_seconds_sends_one_close_of_what_is_open_then() {
    let (mut venue, bridge) = pressed(3);
    assert!(closes(&bridge).is_empty(), "the sell may take it all");
    let [gone, back] = log_out(&mut venue, &bridge, 3, &long(2));
    assert!(notices(&gone).is_empty(), "{gone:?}");
    assert!(!notices(&back).contains(&DROPPED), "{back:?}");
    assert_eq!(later(&mut venue, &bridge, &long(2)), ["2"]);
}

/// Said while logged out, and once more when he can press again.
#[test]
fn a_log_out_of_ten_seconds_sends_nothing_and_says_so() {
    let (mut venue, bridge) = pressed(3);
    let [gone, back] = log_out(&mut venue, &bridge, 10, &long(3));
    assert_eq!(notices(&gone), [DROPPED]);
    assert_eq!(back.last(), Some(&VenueEvent::Notice(DROPPED)));
    assert!(later(&mut venue, &bridge, &long(3)).is_empty());
    assert!(!venue.exit_waits());
    venue.flatten();
    assert_eq!(later(&mut venue, &bridge, &long(3)), ["3"], "pressed again");
}

#[test]
fn a_log_out_of_ten_seconds_leaves_another_position_alone() {
    for magic in [MAGIC, 0] {
        let (mut venue, bridge) = pressed(3);
        let other = Snapshot::new().position(position(990, "sell", 1, 125_500, magic));
        let [gone, _] = log_out(&mut venue, &bridge, 10, &other);
        assert_eq!(notices(&gone), [DROPPED]);
        assert!(later(&mut venue, &bridge, &other).is_empty(), "{magic}");
    }
}

/// Opened in the terminal, it is not the app's: no exit takes it, however short
/// the log-out.
#[test]
fn a_position_opened_by_hand_is_never_closed_by_a_waiting_exit() {
    let (mut venue, bridge) = pressed(3);
    let by_hand = Snapshot::new().position(position(990, "sell", 1, 125_500, 0));
    log_out(&mut venue, &bridge, 3, &by_hand);
    assert!(later(&mut venue, &bridge, &by_hand).is_empty());
    assert!(!venue.exit_waits());
}

#[test]
fn an_exit_sent_in_part_says_how_much_and_that_the_rest_was_not() {
    let (mut venue, bridge) = pressed(1);
    let close = only(&bridge.take_sent(), "close");
    assert_eq!(close["volume"], "2");
    let id = close["id"].as_str().unwrap();
    bridge.push(&reply(id, 10009, "done", 701));
    let [gone, back] = log_out(&mut venue, &bridge, 10, &long(1));
    let cut = VenueNotice::ExitCut { sent: dec(2) };
    assert_eq!(notices(&gone), std::slice::from_ref(&cut));
    assert!(later(&mut venue, &bridge, &long(1)).is_empty());
    let said = cut.to_string();
    assert_eq!(back.last(), Some(&VenueEvent::Notice(cut)));
    assert!(said.contains("only 2 of the exit was sent"), "{said}");
    assert!(said.contains("the rest was NOT"), "{said}");
    assert!(DROPPED.to_string().contains("was NOT sent"));
    assert!(DROPPED.to_string().contains("press again"));
}

/// The link broken, with the same bridge behind it after or another one.
#[test]
fn a_broken_link_has_the_same_limit() {
    let ended = long(2).closed(700, "canceled");
    for name in ["bridge-1", "bridge-2"] {
        for (seconds, sent) in [(3, vec!["2"]), (10, vec![])] {
            let case = format!("{name}, {seconds} s");
            let (mut venue, bridge) = pressed(3);
            bridge.take_sent();
            bridge.disconnect();
            let gone = wait(&mut venue, &bridge, None, seconds);
            let dropped = sent.is_empty();
            assert_eq!(notices(&gone).contains(&DROPPED), dropped, "{case}");
            bridge.connect(name);
            venue.poll();
            for id in ids(&bridge.take_sent()) {
                bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
            }
            assert_eq!(later(&mut venue, &bridge, &ended), sent, "{case}");
        }
    }
}

/// The bridge says nothing until the app calls the link lost, then speaks on.
#[test]
fn a_silent_bridge_has_the_same_limit() {
    let (mut venue, bridge) = pressed(3);
    let gone = wait(&mut venue, &bridge, None, 10);
    assert_eq!(notices(&gone).last(), Some(&DROPPED), "{gone:?}");
    let ended = long(2).closed(700, "canceled");
    assert!(later(&mut venue, &bridge, &ended).is_empty());
}

/// The app itself stood still, the computer asleep: the link never went down.
#[test]
fn an_app_that_stood_still_has_the_same_limit() {
    for (now_ms, dropped) in [(5_999, false), (6_000, true)] {
        let (mut venue, bridge) = pressed(3);
        BrokerVenue::clock(&mut venue, now_ms);
        bridge.push(&long(2).closed(700, "canceled").line());
        let events = venue.poll();
        assert_eq!(notices(&events).contains(&DROPPED), dropped, "{now_ms}");
        let sent = later(&mut venue, &bridge, &long(2));
        assert_eq!(sent.is_empty(), dropped, "{now_ms}: {sent:?}");
    }
}

/// Back in time, the exit still needs one more state: that one may come after
/// the six seconds.
#[test]
fn an_exit_back_in_time_is_not_dropped_before_its_last_state() {
    let (mut venue, bridge) = pressed(3);
    let out = Snapshot::new().account(Value::Null);
    wait(&mut venue, &bridge, Some(&out), 5);
    BrokerVenue::clock(&mut venue, 5_900);
    log_in(&mut venue, &bridge, &long(2));
    let events = venue.tick(6_100);
    assert!(!notices(&events).contains(&DROPPED), "{events:?}");
    assert_eq!(later(&mut venue, &bridge, &long(2)), ["2"]);
}

/// Logged in at `now_ms` with `state`, the bridge's answer still to come: the
/// requests it has to answer.
fn log_in_unanswered(
    venue: &mut Mt5Venue,
    bridge: &FakeBridgeHandle,
    state: &Snapshot,
    now_ms: i64,
) -> Vec<String> {
    BrokerVenue::clock(venue, now_ms);
    bridge.take_sent();
    bridge.push(&state.line());
    venue.poll();
    ids(&bridge.take_sent())
}

/// The bridge answers two seconds after the log-in, and the positions are read
/// after one. The exit has six seconds from its press to that read.
#[test]
fn a_slow_answer_drops_no_exit_whose_account_was_read_in_time() {
    for (back, ticks, dropped) in [
        (3_000, [4_000, 4_900], false),
        (4_900, [5_900, 6_000], false),
        (4_900, [5_999, 6_800], false),
        (5_000, [5_999, 6_000], true),
        (5_900, [6_000, 6_900], true),
    ] {
        let case = format!("in at {back}, ticks at {ticks:?}");
        let (mut venue, bridge) = pressed(3);
        let out = Snapshot::new().account(Value::Null);
        wait(&mut venue, &bridge, Some(&out), back / 1_000);
        let asked = log_in_unanswered(&mut venue, &bridge, &long(2), back);
        let events: Vec<_> = ticks.into_iter().flat_map(|now| venue.tick(now)).collect();
        assert_eq!(notices(&events).contains(&DROPPED), dropped, "{case}");
        assert!(closes(&bridge).is_empty(), "{case}");
        BrokerVenue::clock(&mut venue, back + 2_000);
        for id in asked {
            bridge.push(&json!({"type": "reply", "id": id, "retcode": null}));
        }
        let sent = later(&mut venue, &bridge, &long(2));
        assert_eq!(sent.is_empty(), dropped, "{case}: {sent:?}");
        assert!(dropped || sent == ["2"], "{case}: {sent:?}");
    }
}

/// Said again with the first state after the log-in, unless a press since then
/// closes or waits. One that was refused or found nothing does neither.
#[test]
fn a_dropped_exit_is_not_said_again_after_a_new_press() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Press {
        No,
        Refused,
        FoundNothing,
        Sent,
        Waits,
    }
    use Press::{FoundNothing, No, Refused, Sent, Waits};
    for press in [No, Refused, FoundNothing, Sent, Waits] {
        let (mut venue, bridge) = pressed(3);
        let out = Snapshot::new().account(Value::Null);
        let gone = wait(&mut venue, &bridge, Some(&out), 10);
        assert_eq!(notices(&gone), [DROPPED]);
        let ended = long(3).closed(700, "canceled");
        let listed = match press {
            FoundNothing => Snapshot::new().closed(700, "canceled"),
            Waits => long(3).order(order(700, "sell", "market", 3, 125_000, MAGIC)),
            _ => ended.clone(),
        };
        log_in_unanswered(&mut venue, &bridge, &listed, 10_000);
        if press == Refused {
            let said = venue.flatten();
            assert!(matches!(said[..], [VenueEvent::Rejected(_)]), "{said:?}");
        }
        venue.tick(11_000);
        if !matches!(press, No | Refused) {
            venue.flatten();
        }
        assert_eq!(venue.exit_waits(), press == Waits, "{press:?}");
        assert_eq!(closes(&bridge).len(), usize::from(press == Sent));
        bridge.push(&ended.line());
        let said = notices(&venue.poll()).contains(&DROPPED);
        assert_eq!(said, !matches!(press, Sent | Waits), "{press:?}");
    }
}

/// Pressed again as the app wakes, the exit is a new one.
#[test]
fn a_press_after_the_app_stood_still_is_not_dropped() {
    let (mut venue, _bridge) = pressed(3);
    BrokerVenue::clock(&mut venue, 10_000);
    venue.flatten();
    let events = venue.tick(10_000);
    assert!(!notices(&events).contains(&DROPPED), "{events:?}");
    assert!(venue.exit_waits());
}

/// With the account in reach an exit has no age: it goes out when the order it
/// waits for ends, however long that takes.
#[test]
fn an_exit_that_waits_logged_in_is_not_dropped() {
    let (mut venue, bridge) = pressed(3);
    let resting = long(3).order(order(700, "sell", "market", 3, 125_000, MAGIC));
    let said = wait(&mut venue, &bridge, Some(&resting), 20);
    assert!(notices(&said).is_empty(), "{said:?}");
    assert!(venue.exit_waits() && closes(&bridge).is_empty());
    let ended = long(3).closed(700, "canceled");
    assert_eq!(later(&mut venue, &bridge, &ended), ["3"]);
}
