//! The family's wiring only: each call docks under the trade permission,
//! decodes the owner's input, turns the tab's refusal into the right error,
//! and journals who asked. What a call states and what the desk answers are
//! `quantick_session::paper`'s tests (`paper_wire_tests.rs`, `paper_gate_tests.rs`).

use quantick_control::envelope::ActorKind;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::TRADE_EFFECT_ID;
use quantick_sources::sync::{Desync, LinkState, SyncLimits, SyncReading};
use serde_json::json;

use super::*;
use crate::test_support::{DeskWindow, FakeAccess, FakeWindow};

/// A desk marked at 100 on a symbol, journaling under this source file,
/// where no directory can be made, so nothing can land on disk.
fn desk_window() -> DeskWindow {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/trade_tests.rs/trades");
    let mut account = PaperAccount::with_trades_dir(dir);
    account.set_symbol("TRADEX");
    account.seed(&quantick_engine::Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: rust_decimal::Decimal::from(100),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    DeskWindow::new(account)
}

#[test]
fn every_trade_call_docks_decodes_refuses_and_journals_through_one_adapter() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let ids = [
        PLACE_CAPABILITY_ID,
        BRACKET_CAPABILITY_ID,
        CANCEL_CAPABILITY_ID,
        FLATTEN_CAPABILITY_ID,
        REVERSE_CAPABILITY_ID,
        SELECT_STRATEGY_CAPABILITY_ID,
        SET_RULER_CAPABILITY_ID,
        SET_RISK_CAPABILITY_ID,
        SET_INSTRUMENT_MONEY_CAPABILITY_ID,
    ];
    for id in ids {
        let action = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        let descriptor = &action.descriptor;
        assert_eq!(descriptor.effect.as_str(), TRADE_EFFECT_ID, "{id}");
        assert!(!descriptor.read_only && !descriptor.destructive, "{id}");
        let permissions: Vec<_> = descriptor
            .required_permissions
            .iter()
            .map(|permission| permission.as_str())
            .collect();
        assert_eq!(permissions, [TRADE_PERMISSION_ID], "{id}: never annotate's");
    }
    let action = |id| registry.lookup(id, CAPABILITY_VERSION).unwrap();
    assert!(action(CANCEL_CAPABILITY_ID).descriptor.risk_reducing);
    let place = action(PLACE_CAPABILITY_ID);
    let priced = json!({ "side": "buy", "kind": "limit", "quantity": "1", "price": 95.5 });
    assert!(
        place.input.validate(&priced).is_err(),
        "a price is a decimal string"
    );
    let by_ticket = json!({ "side": "buy", "kind": "market" });
    assert!(
        place.input.validate(&by_ticket).is_ok(),
        "the ticket sizes a bare market order"
    );

    let trader = FakeWindow::trader();
    let mut access = FakeAccess::with_budget(0);
    let mut window = desk_window();
    let run = |window: &mut DeskWindow, access: &mut FakeAccess, id, input| {
        let action = action(id);
        let answer = (action.handler)(window, access, &trader, &input);
        if let Ok(value) = &answer {
            action
                .output
                .validate(value)
                .expect("the answer is the published result");
        }
        answer
    };

    // Nothing reaches the venue or the journal while the tab refuses.
    window.desk.set_trade_gate(Some(Desync {
        reading: SyncReading::Link,
        link: LinkState::Offline,
        latency_ms: None,
        latency_hop: None,
        latency_at_source: false,
        tape_age_ms: Some(12_000),
        limits: SyncLimits::default(),
        notice: None,
    }));
    let market = json!({ "side": "buy", "kind": "market", "quantity": "1" });
    let paused = run(
        &mut window,
        &mut access,
        PLACE_CAPABILITY_ID,
        market.clone(),
    )
    .unwrap_err();
    assert_eq!(
        paused.code.as_str(),
        quantick_control::error::codes::CAPABILITY_UNAVAILABLE
    );
    assert!(paused.retryable, "nothing was sent, so a retry is safe");
    assert!(paused.message.contains("the feed is offline"), "{paused:?}");
    let details = paused.context.details.expect("the reading is named");
    assert_eq!(details["trade_gate"], "link");
    assert_eq!(details["link"], "offline");
    window.desk.set_trade_gate(None);
    let flat = run(&mut window, &mut access, REVERSE_CAPABILITY_ID, json!({})).unwrap_err();
    assert_eq!(
        flat,
        ControlError::invalid_request(quantick_session::paper::NOTHING_TO_REVERSE.to_owned())
    );
    let unstated = json!({ "side": "buy", "kind": "stop", "quantity": "1" });
    let unstated = run(&mut window, &mut access, PLACE_CAPABILITY_ID, unstated).unwrap_err();
    assert_eq!(
        unstated,
        ControlError::invalid_request("a limit or stop needs the price it rests at".to_owned())
    );
    assert!(access.events.is_empty(), "a refusal journals nothing");

    // An accepted call journals the actor, what was asked and the answer.
    let placed = run(&mut window, &mut access, PLACE_CAPABILITY_ID, market).unwrap();
    assert_eq!(placed["accepted"], true, "{placed}");
    let event = access.events.last().expect("journaled");
    assert_eq!(event.kind.as_str(), PLACE_EVENT_KIND);
    assert_eq!(
        event.actor.as_ref().map(|actor| actor.kind),
        Some(ActorKind::HumanUi)
    );
    assert_eq!(event.payload["asked"]["kind"], "market");
    assert_eq!(event.payload["order_id"], placed["order_id"]);
    assert_eq!(event.payload["simulated"], true);
    // The venue's refusal is an answer, not an error, and journals too.
    let through = json!({ "side": "buy", "kind": "limit", "quantity": "1", "price": "101" });
    let refused = run(&mut window, &mut access, PLACE_CAPABILITY_ID, through).unwrap();
    assert_eq!(refused["accepted"], false, "{refused}");
    let event = access.events.last().expect("journaled");
    assert_eq!(event.kind.as_str(), PLACE_EVENT_KIND);
    assert_eq!(event.payload["accepted"], false);
    assert!(
        event.payload["rejected_because"]
            .as_str()
            .is_some_and(|reason| reason.contains("fill immediately")),
        "{}",
        event.payload
    );
    run(&mut window, &mut access, FLATTEN_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(
        access.events.last().unwrap().kind.as_str(),
        FLATTEN_EVENT_KIND
    );

    // A ticket edit persists the one shared setting it changed; the ruler
    // and an order persist nothing.
    for (id, input) in [
        (SELECT_STRATEGY_CAPABILITY_ID, json!({})),
        (SET_RISK_CAPABILITY_ID, json!({ "basis": "off" })),
        (SET_RULER_CAPABILITY_ID, json!({ "ticks": 4 })),
    ] {
        run(&mut window, &mut access, id, input).expect(id);
    }
    assert_eq!(
        window.persisted,
        [SharedChange::OrderStrategies, SharedChange::RiskSettings]
    );

    // Without a chart open there is no desk, and nothing is journaled.
    let mut registry = ActionRegistry::<FakeWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let cancel = registry
        .lookup(CANCEL_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut access = FakeAccess::with_budget(0);
    let refusal = (cancel.handler)(
        &mut FakeWindow::new(Vec::new()),
        &mut access,
        &trader,
        &json!({ "order_id": 7 }),
    );
    assert_eq!(refusal, Err(no_chart_open()));
    assert!(access.events.is_empty());
}

#[test]
fn each_ticket_call_journals_the_raw_input_and_persists_only_what_it_shares() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let trader = FakeWindow::trader();
    let calls = [
        (
            SELECT_STRATEGY_CAPABILITY_ID,
            json!({ "name": null }),
            Some(SharedChange::OrderStrategies),
        ),
        (SET_RULER_CAPABILITY_ID, json!({ "ticks": 4 }), None),
        (
            SET_RISK_CAPABILITY_ID,
            json!({ "basis": "off" }),
            Some(SharedChange::RiskSettings),
        ),
        (
            SET_INSTRUMENT_MONEY_CAPABILITY_ID,
            json!({ "point_value": "1", "size_step": "1", "currency": "USD" }),
            Some(SharedChange::RiskSettings),
        ),
    ];
    for (id, input, shared) in calls {
        let mut window = desk_window();
        let mut access = FakeAccess::with_budget(0);
        let action = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        let answer = (action.handler)(&mut window, &mut access, &trader, &input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"));
        action
            .output
            .validate(&answer)
            .expect("the published result");
        let [event] = access.events.as_slice() else {
            panic!("{id} journals once, not {}", access.events.len());
        };
        assert_eq!(event.kind.as_str(), TICKET_EVENT_KIND, "{id}");
        assert_eq!(
            event.payload["asked"], input,
            "{id}: the caller's own input"
        );
        assert_eq!(window.persisted, Vec::from_iter(shared), "{id}");
    }

    let mut window = desk_window();
    let mut access = FakeAccess::with_budget(0);
    let select = registry
        .lookup(SELECT_STRATEGY_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let unknown = json!({ "name": "no-such-ladder" });
    let refused = (select.handler)(&mut window, &mut access, &trader, &unknown).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    assert!(access.events.is_empty() && window.persisted.is_empty());
}

/// An agent's call `id` of `edit` on a desk the trader set up with the same
/// call of `start`: its refusal's message, after checking it is a
/// `permission_denied` that persisted nothing and that the trader's own
/// same call goes.
fn agents_refusal(id: &str, start: serde_json::Value, edit: &serde_json::Value) -> String {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let set = registry.lookup(id, CAPABILITY_VERSION).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let started = |window: &mut DeskWindow, access: &mut FakeAccess| {
        (set.handler)(window, access, &FakeWindow::trader(), &start).expect("the trader's start");
        window.persisted.clear();
    };
    let mut window = desk_window();
    started(&mut window, &mut access);
    let refused = (set.handler)(&mut window, &mut access, &FakeWindow::assistant(), edit)
        .expect_err("an agent's loosening");
    assert_eq!(refused.code.as_str(), codes::PERMISSION_DENIED);
    assert!(window.persisted.is_empty(), "nothing persisted");
    started(&mut window, &mut access);
    (set.handler)(&mut window, &mut access, &FakeWindow::trader(), edit).expect("the trader's");
    refused.message
}

#[test]
fn an_agent_may_not_take_the_risk_lock_down() {
    let start = json!({ "basis": "amount", "amount": "50", "lock": true });
    let edit = json!({ "basis": "amount", "lock": false });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &edit),
        "an agent may not take the risk lock down - only the trader can"
    );
}

#[test]
fn an_agent_may_not_raise_the_amount_in_force() {
    let start = json!({ "basis": "amount", "amount": "50" });
    let edit = json!({ "basis": "amount", "amount": "60" });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &edit),
        "an agent may not raise the risk per trade above 50"
    );
}

#[test]
fn an_agent_may_not_raise_the_percent_in_force() {
    let start = json!({ "basis": "percent", "percent": "1" });
    let edit = json!({ "basis": "percent", "percent": "2" });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &edit),
        "an agent may not raise the risk per trade above 1%"
    );
}

#[test]
fn an_agent_may_not_move_the_risk_off_its_basis() {
    let start = json!({ "basis": "amount", "amount": "50" });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &json!({ "basis": "off" })),
        "an agent may not change the risk per trade from amount - only the trader can"
    );
}

#[test]
fn an_agent_may_not_raise_the_capital_a_percent_risk_is_sized_on() {
    let start = json!({ "basis": "percent", "percent": "1", "capital": "1000", "currency": "BRL" });
    let edit = json!({ "basis": "percent", "capital": "2000", "currency": "BRL" });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &edit),
        "an agent may not raise or clear the BRL capital a percent risk is sized on"
    );
}

#[test]
fn an_agent_may_not_move_the_risk_amount_to_another_currency() {
    let start = json!({ "basis": "amount", "amount": "50", "capital": "1", "currency": "BRL" });
    let edit = json!({ "basis": "amount", "amount": "40", "capital": "1", "currency": "USD" });
    assert_eq!(
        agents_refusal(SET_RISK_CAPABILITY_ID, start, &edit),
        "an agent may not move the risk per trade to another currency - only the trader can"
    );
}

#[test]
fn an_agents_lower_point_value_is_denied_and_the_traders_goes() {
    let start = json!({ "point_value": "0.2", "size_step": "1", "currency": "BRL" });
    let lower = json!({ "point_value": "0.1", "size_step": "1", "currency": "BRL" });
    assert_eq!(
        agents_refusal(SET_INSTRUMENT_MONEY_CAPABILITY_ID, start, &lower),
        "an agent may not lower what a point of TRADEX is worth below 0.2 BRL"
    );
}

/// With the lock on, a named order on an instrument trading in another
/// currency than the fixed amount's is refused with the lock's sentence;
/// the lock off, it goes.
#[test]
fn the_lock_refuses_a_named_order_against_an_amount_in_another_currency() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let action = |id| registry.lookup(id, CAPABILITY_VERSION).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let mut window = desk_window();
    let trader = FakeWindow::trader();
    let mut call = |id, input: serde_json::Value| {
        (action(id).handler)(&mut window, &mut access, &trader, &input)
    };
    let usd = json!({ "point_value": "50", "size_step": "1", "currency": "USD" });
    call(SET_INSTRUMENT_MONEY_CAPABILITY_ID, usd).expect("declared");
    let brl = json!({ "basis": "amount", "amount": "100", "capital": "1", "currency": "BRL" });
    call(SET_RISK_CAPABILITY_ID, brl).expect("stamped BRL");
    let order = json!({ "side": "buy", "kind": "market", "quantity": "1", "stop_loss": "99" });
    let refused = call(PLACE_CAPABILITY_ID, order.clone()).expect_err("refused");
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST);
    assert_eq!(
        refused.message,
        "risk budget is 100 BRL; this instrument trades in USD - nothing here converts \
         between currencies. Set a risk in USD, or turn the lock off."
    );
    call(
        SET_RISK_CAPABILITY_ID,
        json!({ "basis": "amount", "lock": false }),
    )
    .expect("unlocked");
    call(PLACE_CAPABILITY_ID, order).expect("the lock off admits it");
}

/// Whose order opened a position rides into the round trip it closes, and
/// the paper snapshot reads it back: an agent's entry closed by the trader
/// is the agent's, the trader's entry closed by an agent the trader's (no
/// field), and a row nobody stamped is unrecorded.
#[test]
fn a_closed_trade_reads_back_whose_order_opened_it() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    register(&mut registry).unwrap();
    let action = |id| registry.lookup(id, CAPABILITY_VERSION).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let mut window = desk_window();
    let market = json!({ "side": "buy", "kind": "market", "quantity": "1" });
    let mut round_trip = |opener, closer, id: u64| {
        let place = action(PLACE_CAPABILITY_ID);
        (place.handler)(&mut window, &mut access, opener, &market).expect("placed");
        window.desk.account_mut().on_trade(&print(id, 100));
        let flatten = action(FLATTEN_CAPABILITY_ID);
        (flatten.handler)(&mut window, &mut access, closer, &json!({})).expect("flattened");
        window.desk.account_mut().on_trade(&print(id + 1, 101));
    };
    let (trader, agent) = (FakeWindow::trader(), FakeWindow::assistant());
    round_trip(&agent, &trader, 1);
    round_trip(&trader, &agent, 3);

    let unstamped = quantick_trading::ClosedTrade::new(
        quantick_engine::Side::Buy,
        rust_decimal::Decimal::ONE,
        rust_decimal::Decimal::ONE,
        rust_decimal::Decimal::TWO,
        0,
        1,
    );
    let trades = window.desk.account().session_trades().iter();
    let origins: Vec<_> = (trades.chain([&unstamped]))
        .map(quantick_control_wire::session::closed_trade_origin)
        .map(|origin| origin.map(|origin| serde_json::to_value(origin).expect("encodes")))
        .collect();
    assert_eq!(
        origins,
        [
            Some(json!({ "agent": "fake assistant" })),
            None,
            Some(json!("unrecorded"))
        ]
    );
}

fn print(agg_id: u64, price: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id,
        timestamp_ms: 0,
        price: rust_decimal::Decimal::from(price),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}
