//! The calls' wiring only: each docks under the trade permission, decodes
//! the owner's input, journals who asked, and answers the position it
//! leaves; on a day the lock stands and a chart out of sync, the calls that
//! take exposure off go and a stop that loosens past the rules is coded with
//! its rule; a break-even the desk refuses is an invalid request. What each
//! input states is `quantick_session::paper`'s tests
//! (`paper_wire_tests.rs`); what the lock decides is `quantick_paper`'s.

use quantick_control::envelope::ActorKind;
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{CAPABILITY_VERSION, TRADE_EFFECT_ID, TRADE_PERMISSION_ID};
use quantick_engine::Side;
use quantick_engine::civil::CivilDate;
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{LockDay, LockHandle, LockRules, RouteDay, TradingLock};
use quantick_sources::sync::{Desync, LinkState, SyncLimits, SyncReading};
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::*;
use crate::test_support::{DeskWindow, FakeAccess, FakeWindow};

fn print(agg_id: u64, price: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id,
        timestamp_ms: 0,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A desk long 2 at 100 (stop 95, target 110) with a buy limit of 1 resting
/// at 90 and a market buy of 1 in flight, all from before `lock` is handed
/// over; it journals under this source file, so nothing lands on disk.
fn long_desk(lock: Option<LockHandle>) -> DeskWindow {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/trade_position_tests.rs/trades");
    let mut account = PaperAccount::with_trades_dir(dir);
    account.set_symbol("POSX");
    account.seed(&print(0, 100));
    let protected = Bracket::whole(Some(Decimal::from(95)), Some(Decimal::from(110)));
    let orders = [
        OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(protected),
        OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(90)),
        OrderIntent::market(Side::Buy, Decimal::ONE),
    ];
    for (index, order) in orders.into_iter().enumerate() {
        account.try_place_intent(order).expect("no lock yet");
        if index == 0 {
            account.on_trade(&print(1, 100));
        }
    }
    if let Some(lock) = lock {
        account.set_trading_lock(lock);
    }
    DeskWindow::new(account)
}

/// A lock whose stop rule allows 10 pts, on a day already past its 5 pts
/// loss limit, so it refuses every entry.
fn locked_day() -> LockHandle {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    rules.auto_flatten.enabled = false;
    let mut past = RouteDay::default();
    past.net_points = Decimal::from(-10);
    past.gross_loss_points = Decimal::TEN;
    past.locked = Some("day loss -10 passed your limit of -5 pts".to_owned());
    let today = LockDay {
        session_date: "2026-12-03".to_owned(),
        rules: rules.clone(),
        routes: [("sim".to_owned(), past)].into(),
        killed: false,
    };
    let lock = LockHandle::new(TradingLock::new(rules, Some(today)));
    lock.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    lock
}

fn docked<H: Lend<Paper>>() -> ActionRegistry<H, FakeAccess> {
    let mut registry = ActionRegistry::new();
    register(&mut registry).unwrap();
    registry
}

/// Run `id` with `input` as the trader, checking an answer against the
/// published result.
fn run(
    registry: &ActionRegistry<DeskWindow, FakeAccess>,
    window: &mut DeskWindow,
    access: &mut FakeAccess,
    (id, input): (&str, Value),
) -> Result<Value, ControlError> {
    let action = registry.lookup(id, CAPABILITY_VERSION).expect(id);
    let answer = (action.handler)(window, access, &FakeWindow::trader(), &input);
    if let Ok(value) = &answer {
        action.output.validate(value).expect("the published result");
    }
    answer
}

#[test]
fn each_position_call_docks_journals_who_asked_and_answers_the_position() {
    let registry = docked::<DeskWindow>();
    for (id, reducing) in [
        (CLOSE_CAPABILITY_ID, true),
        (PROTECT_CAPABILITY_ID, false),
        (CANCEL_ALL_CAPABILITY_ID, false),
    ] {
        let descriptor = &registry
            .lookup(id, CAPABILITY_VERSION)
            .expect(id)
            .descriptor;
        assert_eq!(descriptor.effect.as_str(), TRADE_EFFECT_ID, "{id}");
        assert!(!descriptor.read_only && !descriptor.destructive, "{id}");
        assert_eq!(descriptor.risk_reducing, reducing, "{id}");
        let permissions: Vec<_> = (descriptor.required_permissions.iter())
            .map(|permission| permission.as_str())
            .collect();
        assert_eq!(permissions, [TRADE_PERMISSION_ID], "{id}");
    }

    let mut window = long_desk(None);
    let mut access = FakeAccess::with_budget(0);
    let calls = [
        (
            PROTECT_CAPABILITY_ID,
            json!({ "stop_loss": "97" }),
            PROTECT_EVENT_KIND,
        ),
        (CANCEL_ALL_CAPABILITY_ID, json!({}), CANCEL_ALL_EVENT_KIND),
        (
            CLOSE_CAPABILITY_ID,
            json!({ "quantity": "1" }),
            CLOSE_EVENT_KIND,
        ),
    ];
    let mut answers = Vec::new();
    for (id, input, kind) in calls {
        let answer = run(&registry, &mut window, &mut access, (id, input.clone())).expect(id);
        assert_eq!(answer["accepted"], true, "{id}: {answer}");
        let event = access.events.last().expect("journaled");
        assert_eq!(event.kind.as_str(), kind, "{id}");
        assert_eq!(event.payload["asked"], input, "{id}");
        assert_eq!(event.payload["position"], answer["position"], "{id}");
        assert_eq!(
            event.actor.as_ref().map(|actor| actor.kind),
            Some(ActorKind::HumanUi),
            "{id}"
        );
        answers.push(answer);
    }
    let position = &answers[0]["position"];
    assert_eq!(
        (&position["stop_loss"], &position["take_profit"]),
        (&json!("97"), &json!("110")),
        "the stop moved and the target stayed: {position}"
    );
    assert_eq!(answers[1]["working_orders"], json!([]), "the limit is gone");
    assert_eq!(
        answers[1]["position"]["stop_loss"], "97",
        "a whole stop is the position's, not a working order"
    );
    window.desk.on_trade(&print(2, 100));
    let left = window.desk.position_summary().expect("still long");
    assert_eq!(
        left.quantity,
        Decimal::ONE,
        "half closed, and the in-flight buy never filled"
    );

    // Without a chart open there is no desk, and nothing is journaled.
    let registry = docked::<FakeWindow>();
    let mut access = FakeAccess::with_budget(0);
    for (id, input) in [
        (CLOSE_CAPABILITY_ID, json!({})),
        (PROTECT_CAPABILITY_ID, json!({ "stop_loss": "97" })),
        (CANCEL_ALL_CAPABILITY_ID, json!({})),
    ] {
        let action = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        let refusal = (action.handler)(
            &mut FakeWindow::new(Vec::new()),
            &mut access,
            &FakeWindow::trader(),
            &input,
        );
        assert_eq!(refusal, Err(no_chart_open()), "{id}");
    }
    assert!(access.events.is_empty());
}

/// On a day the lock refuses every entry, with the chart out of sync with
/// its feed, the calls that take exposure off and a tighter stop go; a stop
/// stripped past the stop rule is refused with its rule, a break-even below
/// profit with the card's sentence, and neither journals.
#[test]
fn a_locked_desynced_desk_takes_exposure_off_and_judges_a_loosened_stop() {
    let registry = docked::<DeskWindow>();
    let mut window = long_desk(Some(locked_day()));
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
    let mut access = FakeAccess::with_budget(0);

    let stripped = (PROTECT_CAPABILITY_ID, json!({ "stop_loss": null }));
    let refused = run(&registry, &mut window, &mut access, stripped).unwrap_err();
    assert_eq!(
        refused.code.as_str(),
        codes::PERMISSION_DENIED,
        "{refused:?}"
    );
    let details = refused.context.details.expect("the rule is named");
    assert_eq!(details["trading_lock"], "stop");
    let breakeven = (PROTECT_CAPABILITY_ID, json!({ "breakeven": true }));
    let refused = run(&registry, &mut window, &mut access, breakeven).unwrap_err();
    assert_eq!(refused.code.as_str(), codes::INVALID_REQUEST, "{refused:?}");
    assert!(access.events.is_empty(), "a refusal journals nothing");

    for call in [
        (PROTECT_CAPABILITY_ID, json!({ "stop_loss": "97" })),
        (CLOSE_CAPABILITY_ID, json!({ "quantity": "1" })),
        (CANCEL_ALL_CAPABILITY_ID, json!({})),
        (CLOSE_CAPABILITY_ID, json!({})),
    ] {
        let name = call.clone();
        let answer = run(&registry, &mut window, &mut access, call);
        assert!(
            answer
                .as_ref()
                .is_ok_and(|answer| answer["accepted"] == true),
            "{name:?}: {answer:?}"
        );
    }
    window.desk.on_trade(&print(2, 100));
    assert!(window.desk.is_flat(), "the closes filled at the next print");
    assert!(window.desk.working_orders().is_empty());
}

/// The trader's trades on a replay are practice a rerun must not place again;
/// an agent's are recorded.
#[test]
fn a_position_call_by_hand_stays_off_a_replays_trace() {
    let registry = docked::<DeskWindow>();
    for id in [
        CLOSE_CAPABILITY_ID,
        PROTECT_CAPABILITY_ID,
        PROTECT_AGAIN_CAPABILITY_ID,
        CANCEL_ALL_CAPABILITY_ID,
    ] {
        let action = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        assert!(!action.traced(false, true).unwrap(), "{id} by hand");
        assert!(action.traced(false, false).unwrap(), "{id} by an agent");
    }
}
