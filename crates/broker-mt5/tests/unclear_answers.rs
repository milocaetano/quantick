//! What is said of a cancel, a change and a close whose answer is not clear,
//! lost or that never left: never that it was refused.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::STALE_AFTER_MS;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, RejectReason, TradingVenue, VenueEvent, VenueNotice,
    VenueRequest,
};
use serde_json::{Value, json};
use support::{MAGIC, Snapshot, connected, dec, notices, only, order, position};

/// Each action, its request on the wire, and what is said when nobody knows
/// and when it never left.
const ACTIONS: [(VenueRequest, &str, &str, &str); 4] = [
    (
        VenueRequest::Cancel,
        "cancel",
        "no answer: the cancel may have gone through, check the terminal",
        "nothing was sent: the cancel never reached the broker",
    ),
    (
        VenueRequest::Modify,
        "modify",
        "no answer: the change may have gone through, check the terminal - the prices shown are not confirmed",
        "nothing was sent: the change never reached the broker",
    ),
    (
        VenueRequest::Stops,
        "sltp",
        "no answer: the stop and target change may have gone through, check the terminal - the prices shown are not confirmed",
        "nothing was sent: the stop and target change never reached the broker",
    ),
    (
        VenueRequest::Close,
        "close",
        "no answer: the close may have gone through, check the terminal",
        "nothing was sent: the close never reached the broker",
    ),
];

/// Long 2 with one limit resting and `action` just sent: its request id.
fn sent(action: VenueRequest, wire: &str) -> (Mt5Venue, FakeBridgeHandle, Value) {
    let (mut venue, bridge) = connected();
    let held = Snapshot::new()
        .position(position(77, "buy", 2, 125_000, MAGIC))
        .order(order(620, "buy", "limit", 1, 124_000, MAGIC));
    bridge.push(&held.line());
    venue.poll();
    let resting = venue.working_orders()[0].id;
    let stop = Bracket::whole(Some(dec(124_800)), None);
    match action {
        VenueRequest::Cancel => venue.cancel(resting),
        VenueRequest::Modify => venue.amend_price(resting, dec(124_100)),
        VenueRequest::Stops => venue.amend_bracket(BracketTarget::Position, stop),
        _ => venue.close(CloseAmount::All),
    };
    let id = only(&bridge.take_sent(), wire)["id"].clone();
    (venue, bridge, id)
}

fn answered(action: VenueRequest, wire: &str, mut answer: Value) -> Vec<VenueEvent> {
    let (mut venue, bridge, id) = sent(action, wire);
    (answer["type"], answer["id"]) = (json!("reply"), id);
    bridge.push(&answer);
    venue.poll()
}

fn code(retcode: i64) -> Value {
    json!({"retcode": retcode, "comment": "said", "order": 0})
}

#[test]
fn an_unclear_answer_to_an_action_never_reads_as_refused() {
    let nothing = json!({"retcode": null, "error": "order_send returned nothing (-10005): said"});
    for (action, wire, unclear, _) in ACTIONS {
        // What follows the sentence is what follows a refusal.
        let after_refusal = answered(action, wire, code(10016)).split_off(1);
        for answer in [code(10012), code(10011), code(10031), nothing.clone()] {
            let mut events = answered(action, wire, answer.clone());
            let after = events.split_off(1);
            let [VenueEvent::Rejected(reason)] = events[..] else {
                panic!("{wire}, {answer}: {events:?}");
            };
            assert_eq!(reason.to_string(), unclear, "{answer}");
            assert!(
                matches!(reason, RejectReason::Unclear { request, .. } if request == action),
                "{answer}: {reason:?}"
            );
            assert_eq!(after, after_refusal, "{wire}, {answer}");
        }
    }
}

#[test]
fn a_sure_refusal_of_an_action_keeps_its_words() {
    let unsent = json!({"retcode": null, "error": "volume must be greater than zero"});
    for (action, wire, ..) in ACTIONS {
        for (answer, words) in [
            (code(10018), "the broker refused: said (code 10018)"),
            (
                unsent.clone(),
                "the broker bridge refused: volume must be greater than zero",
            ),
        ] {
            let events = answered(action, wire, answer);
            let Some(VenueEvent::Rejected(reason)) = events.first() else {
                panic!("{wire}: {events:?}");
            };
            assert_eq!(reason.to_string(), words, "{wire}");
        }
    }
}

#[test]
fn an_action_whose_answer_never_came_is_not_called_refused_or_live() {
    for (action, wire, unclear, _) in ACTIONS {
        let (mut venue, _bridge, _) = sent(action, wire);
        venue.tick(1);
        let events = venue.tick(1 + STALE_AFTER_MS);
        let said: Vec<String> = notices(&events).iter().map(ToString::to_string).collect();
        assert!(said.iter().any(|said| said == unclear), "{wire}: {said:?}");
    }
}

#[test]
fn an_action_that_never_reached_the_bridge_says_nothing_was_sent() {
    for (action, wire, _, not_sent) in ACTIONS {
        let (mut venue, bridge, id) = sent(action, wire);
        bridge.disconnect();
        venue.poll();
        bridge.connect("bridge-1");
        venue.poll();
        bridge.push(&json!({
            "type": "reply", "id": id, "retcode": null, "unknown": true,
            "error": "never received: not executed", "cached": false,
        }));
        let events = venue.poll();
        let said = VenueNotice::NotSent { request: action };
        assert_eq!(events, [VenueEvent::Notice(said.clone())], "{wire}");
        assert_eq!(said.to_string(), not_sent);
    }
}
