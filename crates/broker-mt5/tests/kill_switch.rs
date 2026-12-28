//! The kill switch as the broker venue holds it: a mirror of the bridge's
//! latch that refuses entries and loosening changes before the wire, lets
//! exits through, and clears only once the bridge says it is clear.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::LinkState;
use quantick_broker_mt5::machine::STALE_AFTER_MS;
use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, BrokerVenue, CloseAmount, ExitReason, FillRole, OrderIntent,
    RejectReason, TradingVenue, VenueEvent, VenueNotice,
};
use serde_json::{Value, json};
use support::{MAGIC, Snapshot, connected, deal, dec, only, order, position, with_stops};

fn halted(snapshot: &Snapshot, latched: bool) -> Value {
    let mut line = snapshot.line();
    line["halted"] = json!(latched);
    line
}

fn kill_halted() -> Vec<VenueEvent> {
    vec![VenueEvent::Rejected(RejectReason::KillHalted)]
}

/// A long of 2 at 125000 stopped at 124800, and a working buy limit.
fn holding() -> Snapshot {
    Snapshot::new()
        .position(with_stops(
            position(77, "buy", 2, 125_000, MAGIC),
            Some(124_800),
            None,
        ))
        .order(with_stops(
            order(501, "buy", "limit", 1, 124_500, MAGIC),
            Some(124_300),
            None,
        ))
}

#[test]
fn a_halted_state_for_any_symbol_latches_and_entries_never_reach_the_wire() {
    let (mut venue, bridge) = connected();
    let mut elsewhere = Snapshot::new();
    elsewhere.symbol = "WDOZ26".into();
    bridge.push(&halted(&elsewhere, true));
    venue.poll();
    assert!(venue.halted(), "the latch is account-wide");
    assert_eq!(
        venue.submit(OrderIntent::market(Side::Buy, dec(1))),
        kill_halted()
    );
    assert_eq!(
        venue.submit(OrderIntent::limit(Side::Buy, dec(1), dec(124_000))),
        kill_halted()
    );
    assert!(bridge.take_sent().is_empty(), "nothing left for the bridge");
}

#[test]
fn while_latched_exits_and_tightened_stops_go_and_everything_else_is_refused() {
    let (mut venue, bridge) = connected();
    bridge.push(&halted(&holding(), true));
    venue.poll();
    let id = venue.working_orders()[0].id;

    let loosened = Bracket::whole(Some(dec(124_700)), None);
    let removed = Bracket::whole(None, Some(dec(126_000)));
    assert_eq!(
        venue.amend_bracket(BracketTarget::Position, loosened),
        kill_halted()
    );
    assert_eq!(
        venue.amend_bracket(BracketTarget::Position, removed),
        kill_halted()
    );
    assert_eq!(
        venue.amend_bracket(
            BracketTarget::Order(id),
            Bracket::whole(Some(dec(124_200)), None)
        ),
        kill_halted()
    );
    assert_eq!(venue.amend_price(id, dec(124_400)), kill_halted());
    assert!(bridge.take_sent().is_empty(), "refused before the wire");

    let tightened = Bracket::whole(Some(dec(124_900)), None);
    assert_eq!(
        venue.amend_bracket(BracketTarget::Position, tightened),
        vec![VenueEvent::BracketSet {
            stop_loss: Some(dec(124_900)),
            take_profit: None,
        }]
    );
    assert!(venue.cancel(id).is_empty());
    assert_eq!(
        venue.close(CloseAmount::All),
        [VenueEvent::Notice(VenueNotice::ExitWaits)],
        "sent now; what the order may still fill is closed after its cancel"
    );
    let sent = bridge.take_sent();
    only(&sent, "sltp");
    only(&sent, "cancel");
    only(&sent, "close");
}

#[test]
fn the_bridges_kill_refusal_is_the_kill_switch_reason_and_latches() {
    let (mut venue, bridge) = connected();
    venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    let id = only(&bridge.take_sent(), "submit")["id"].clone();
    bridge.push(&json!({
        "type": "reply", "id": id, "retcode": null, "code": "kill.halted",
        "error": "kill.halted: the kill switch is latched; no new entries until it is resumed",
    }));
    let events = venue.poll();
    assert!(events.contains(&VenueEvent::Rejected(RejectReason::KillHalted)));
    assert!(venue.halted());
}

#[test]
fn a_halt_goes_out_at_once_and_a_resume_clears_only_once_a_state_confirms() {
    let (mut venue, bridge) = connected();
    assert!(venue.halt().is_empty());
    assert!(venue.halted(), "latched before the bridge answers");
    let halt = only(&bridge.take_sent(), "halt");
    assert!(
        halt.get("expires_ms").is_none(),
        "a late halt is still wanted"
    );
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(
        venue.halted(),
        "a state from before the halt clears nothing"
    );

    // A resume the bridge could not carry out leaves the latch on.
    assert!(venue.resume().is_empty());
    let id = only(&bridge.take_sent(), "resume")["id"].clone();
    bridge.push(&json!({
        "type": "reply", "id": id, "retcode": null, "halted": true,
        "error": "the halt file could not be removed: still halted",
    }));
    venue.poll();
    let why = "the halt file could not be removed: still halted";
    assert_eq!(venue.kill_bridge().kept.as_deref(), Some(why));
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(venue.halted());

    venue.resume();
    assert_eq!(venue.kill_bridge().kept, None, "asked again");
    let id = only(&bridge.take_sent(), "resume")["id"].clone();
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(venue.halted(), "not before the bridge answers");
    bridge.push(&json!({"type": "reply", "id": id, "retcode": null, "halted": false}));
    venue.poll();
    assert!(venue.halted(), "not before a state says so");
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(!venue.halted());
    venue.submit(OrderIntent::market(Side::Buy, dec(1)));
    only(&bridge.take_sent(), "submit");
}

#[test]
fn the_bridges_sweep_close_is_booked_as_a_kill_switch_close() {
    let (mut venue, bridge) = connected();
    bridge.push(&halted(&holding(), true));
    venue.poll();
    let swept = Snapshot::new().deal(deal(9_001, 7_001, 77, "sell", "out", "expert", 2, 124_900));
    bridge.push(&halted(&swept, true));
    let events = venue.poll();
    let fill = events.iter().find_map(|event| match event {
        VenueEvent::Filled(fill) => Some(fill),
        _ => None,
    });
    assert_eq!(fill.map(|fill| fill.role), Some(FillRole::Close));
    let closed = events.iter().find_map(|event| match event {
        VenueEvent::Closed { trade, .. } => Some(trade),
        _ => None,
    });
    let trade = closed.expect("the sweep's deal closes the round trip");
    assert_eq!(trade.exit_reason, ExitReason::KillSwitch);
    assert_eq!(trade.exit_price, dec(124_900), "the deal's own price");
}

#[test]
fn a_halt_pressed_while_the_link_is_down_is_sent_when_it_comes_back() {
    // A stalled link that recovers on the same socket, with no hello.
    let (mut venue, bridge) = connected();
    venue.tick(STALE_AFTER_MS);
    assert_eq!(venue.link_state(), LinkState::Lost);
    venue.halt();
    assert!(
        bridge.take_sent().is_empty(),
        "nothing reaches a stalled link"
    );
    bridge.push(&Snapshot::new().line());
    venue.poll();
    assert_eq!(venue.link_state(), LinkState::Up);
    only(&bridge.take_sent(), "halt");

    // A dropped socket whose bridge says hello again.
    let (mut venue, bridge) = connected();
    bridge.disconnect();
    venue.poll();
    venue.halt();
    assert!(bridge.take_sent().is_empty());
    bridge.connect("bridge-1");
    venue.poll();
    bridge.push(&Snapshot::new().line());
    venue.poll();
    only(&bridge.take_sent(), "halt");
}

#[test]
fn a_resume_answered_after_a_newer_halt_clears_nothing() {
    let (mut venue, bridge) = connected();
    venue.halt();
    bridge.take_sent();
    venue.resume();
    let resume = only(&bridge.take_sent(), "resume")["id"].clone();
    venue.halt();
    bridge.push(&json!({"type": "reply", "id": resume, "retcode": null, "halted": false}));
    venue.poll();
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(venue.halted(), "the second halt still holds");
}

/// The link drops with the answer of a clear on its way; back, the halt that
/// is asked for again latches the bridge anew. A state from before that one
/// must not pass for the clear.
#[test]
fn a_halt_asked_again_after_a_lost_link_outlives_the_clear_before_it() {
    let (mut venue, bridge) = connected();
    venue.halt();
    let first = only(&bridge.take_sent(), "halt")["id"].clone();
    bridge.push(&json!({"type": "reply", "id": first, "retcode": null, "halted": true}));
    bridge.push(&halted(&Snapshot::new(), true));
    venue.poll();
    venue.resume();
    let resume = only(&bridge.take_sent(), "resume")["id"].clone();
    bridge.disconnect();
    venue.poll();
    bridge.connect("bridge-1");
    venue.poll();
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    let again = only(&bridge.take_sent(), "halt")["id"].clone();
    for (id, latched) in [(resume, false), (again, true)] {
        bridge.push(&json!({"type": "reply", "id": id, "retcode": null, "halted": latched}));
        venue.poll();
    }
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(venue.halted(), "the bridge said it is halted");
}

#[test]
fn a_shorts_stop_may_only_move_down_and_an_order_may_keep_its_price() {
    let (mut venue, bridge) = connected();
    let short = Snapshot::new()
        .position(with_stops(
            position(78, "sell", 1, 125_000, MAGIC),
            Some(125_200),
            None,
        ))
        .order(order(502, "sell", "limit", 1, 125_500, MAGIC));
    bridge.push(&halted(&short, true));
    venue.poll();
    let loosened = Bracket::whole(Some(dec(125_300)), None);
    assert_eq!(
        venue.amend_bracket(BracketTarget::Position, loosened),
        kill_halted()
    );
    let tightened = Bracket::whole(Some(dec(125_100)), None);
    assert!(
        !venue
            .amend_bracket(BracketTarget::Position, tightened)
            .contains(&VenueEvent::Rejected(RejectReason::KillHalted))
    );
    let id = venue.working_orders()[0].id;
    assert!(
        !venue
            .amend_price(id, dec(125_500))
            .contains(&VenueEvent::Rejected(RejectReason::KillHalted))
    );
    let sent = bridge.take_sent();
    only(&sent, "sltp");
    only(&sent, "modify");
}

#[test]
fn the_halt_reply_says_whether_the_bridge_wrote_its_halt_file() {
    use quantick_trading::BrokerVenue;
    let (mut venue, bridge) = connected();
    assert_eq!(venue.kill_bridge().durable, None, "nothing answered yet");
    venue.halt();
    let id = only(&bridge.take_sent(), "halt")["id"].clone();
    bridge.push(&json!({
        "type": "reply", "id": id, "retcode": null, "halted": true, "durable": false,
    }));
    venue.poll();
    let said = venue.kill_bridge();
    assert_eq!(
        said.durable,
        Some(false),
        "a bridge restart would forget it"
    );
    assert!(said.confirmed);
}
