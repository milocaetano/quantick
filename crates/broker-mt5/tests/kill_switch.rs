//! The kill switch as the broker venue holds it: a mirror of the bridge's
//! latch that refuses entries and loosening changes before the wire, lets
//! exits through, and clears only once the bridge says it is clear.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, CloseAmount, ExitReason, FillRole, OrderIntent, RejectReason,
    TradingVenue, VenueEvent,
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
    assert!(venue.close(CloseAmount::All).is_empty());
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
    bridge.push(&halted(&Snapshot::new(), false));
    venue.poll();
    assert!(venue.halted());

    venue.resume();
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
