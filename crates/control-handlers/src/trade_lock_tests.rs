//! The calls' wiring only: the reads dock read-only for an observer and
//! answer the active desk's lock as the published result, an entry the lock
//! refuses comes back coded with its rule, and the marks' display set docks
//! in the cockpit tier and persists once per change. What the lock decides
//! is `quantick_paper::trading_lock`'s tests.

use quantick_control_host::actions::ActionRegistry;
use quantick_engine::civil::CivilDate;
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
use serde_json::json;

use super::*;
use crate::test_support::{DeskWindow, FakeAccess, FakeWindow};
use crate::trade::{CAPABILITY_VERSION, PLACE_CAPABILITY_ID};

/// A desk marked at 100 whose account answers to a lock that allows no
/// position over 2 contracts; nothing can land on disk.
fn locked_desk() -> DeskWindow {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    desk_under(rules)
}

/// A desk marked at 100, its ticket set to 1, under a lock with `rules`.
fn desk_under(rules: LockRules) -> DeskWindow {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/trade_lock_tests.rs/trades");
    let mut account = PaperAccount::with_trades_dir(dir);
    account.set_symbol("LOCKX");
    account.seed(&quantick_engine::Trade {
        agg_id: 0,
        timestamp_ms: 0,
        price: rust_decimal::Decimal::from(100),
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    });
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3));
    account.set_trading_lock(lock);
    let mut window = DeskWindow::new(account);
    window.desk.paper.desk.ticket.qty_text = "1".to_owned();
    window
}

#[test]
fn the_read_docks_for_an_observer_and_a_refusal_names_its_rule() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    assert!(read.descriptor.read_only);
    let permissions: Vec<_> = (read.descriptor.required_permissions.iter())
        .map(|permission| permission.as_str())
        .collect();
    assert_eq!(permissions, ["observe"], "an observer reads it");

    let agent = FakeWindow::assistant();
    let trader = FakeWindow::trader();
    let mut access = FakeAccess::with_budget(0);
    let mut window = locked_desk();
    let answer = (read.handler)(&mut window, &mut access, &agent, &json!({})).expect("read");
    read.output.validate(&answer).expect("the published result");
    assert_eq!(answer["session_date"], "2026-12-03");
    assert_eq!(answer["rules"]["max_size"]["enabled"], true);
    assert_eq!(answer["routes"][0]["size_allowed_now"], "2");

    let place = registry
        .lookup(PLACE_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let three = json!({ "side": "buy", "kind": "market", "quantity": "3" });
    (place.handler)(&mut window, &mut access, &trader, &three).expect("trimmed to 2, not refused");
    let one = json!({ "side": "buy", "kind": "market", "quantity": "1" });
    let refused = (place.handler)(&mut window, &mut access, &trader, &one).unwrap_err();
    assert_eq!(
        refused.code.as_str(),
        quantick_control::error::codes::PERMISSION_DENIED
    );
    assert!(!refused.retryable, "the rule stands for the day");
    assert_eq!(
        refused.message,
        "this order leaves 3 contracts open - your max size is 2"
    );
    let details = refused.context.details.expect("the rule is named");
    assert_eq!(details["trading_lock"], "max_size");
}

#[test]
fn a_window_without_a_lock_says_so() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut window = DeskWindow::new(PaperAccount::with_trades_dir(std::path::PathBuf::new()));
    let mut access = FakeAccess::with_budget(0);
    let error = (read.handler)(
        &mut window,
        &mut access,
        &FakeWindow::assistant(),
        &json!({}),
    )
    .unwrap_err();
    assert_eq!(
        error.code.as_str(),
        quantick_control::error::codes::CAPABILITY_UNAVAILABLE
    );
}

#[test]
fn the_edit_is_the_traders_alone_and_says_when_it_takes_effect() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let set = registry
        .lookup(SET_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    assert!(!set.descriptor.read_only);
    let required: Vec<_> = (set.descriptor.required_permissions.iter())
        .map(|permission| permission.as_str())
        .collect();
    assert_eq!(required, ["trade"], "the trader's grant");
    let ceilings = quantick_control_host::authority::permissions()
        .into_iter()
        .find(|permission| permission.id.as_str() == "trade")
        .expect("the trade permission")
        .profile_ceilings;
    let ceilings: Vec<_> = ceilings.iter().map(|profile| profile.as_str()).collect();
    assert_eq!(ceilings, ["trader"], "never an observer's or an analyst's");

    let mut access = FakeAccess::with_budget(0);
    let mut window = locked_desk();
    let trader = FakeWindow::trader();
    let answer = (set.handler)(
        &mut window,
        &mut access,
        &trader,
        &json!({ "preset": "standard" }),
    )
    .expect("the edit");
    set.output.validate(&answer).expect("the published result");
    // Nothing happened today yet, so the edit is today's.
    assert_eq!(answer["edit_takes_effect"], "today");
    assert_eq!(answer["rules"]["daily_loss"]["limit_points"], "1000");
    assert_eq!(answer["rules"]["mode"], "refuse", "the mode stays");
    assert_eq!(answer.get("next_rules"), None, "nothing waits");
}

#[test]
fn an_edit_naming_both_or_neither_or_a_bad_number_changes_nothing() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let set = registry
        .lookup(SET_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut zero = LockRules::default();
    zero.max_size.contracts = rust_decimal::Decimal::ZERO;
    let cases = [
        ("neither", json!({}), "name exactly one of preset and rules"),
        (
            "both",
            json!({ "preset": "off", "rules": LockRules::default() }),
            "name exactly one of preset and rules",
        ),
        (
            "zero",
            json!({ "rules": zero }),
            "the max size must be above 0 contracts, not 0",
        ),
    ];
    for (name, input, message) in cases {
        let mut access = FakeAccess::with_budget(0);
        let mut window = locked_desk();
        let error =
            (set.handler)(&mut window, &mut access, &FakeWindow::trader(), &input).expect_err(name);
        assert_eq!(
            error.code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST,
            "{name}"
        );
        assert_eq!(error.message, message, "{name}");
        let read = registry
            .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
            .unwrap();
        let after = (read.handler)(
            &mut window,
            &mut access,
            &FakeWindow::assistant(),
            &json!({}),
        )
        .expect("read");
        assert_eq!(after.get("next_rules"), None, "{name}: nothing wanted");
    }
}

#[test]
fn the_marks_read_for_an_observer_and_their_display_sets_in_the_cockpit_tier_once() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(MARK_READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    let set = registry
        .lookup(MARK_SET_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    let permissions = |descriptor: &quantick_control::registry::CapabilityDescriptor| {
        (descriptor.required_permissions.iter())
            .map(|permission| permission.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(read.descriptor.read_only);
    assert_eq!(
        permissions(&read.descriptor),
        ["observe"],
        "an observer reads it"
    );
    assert!(!set.descriptor.read_only);
    assert_eq!(
        permissions(&set.descriptor),
        ["cockpit"],
        "a preference, not a trade"
    );

    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = rust_decimal::Decimal::from(40);
    let mut window = desk_under(rules);
    let agent = FakeWindow::assistant();
    let mut access = FakeAccess::with_budget(0);
    let answer = (read.handler)(&mut window, &mut access, &agent, &json!({})).expect("read");
    read.output.validate(&answer).expect("the published result");
    assert_eq!(answer["display"]["lock_dashed"], false);
    assert_eq!(
        answer["marks"]["position"], false,
        "flat: the ticket's entry"
    );
    assert!(access.events.is_empty(), "a read journals nothing");

    let ask = json!({ "lock_dashed": true, "break_even": true });
    let answer = (set.handler)(&mut window, &mut access, &agent, &ask).expect("set");
    set.output.validate(&answer).expect("the published result");
    assert_eq!(answer["display"]["lock_dashed"], true);
    assert_eq!(
        answer["display"]["break_even_dashed"], false,
        "left out, unchanged"
    );
    let again = (set.handler)(&mut window, &mut access, &agent, &ask).expect("a repeat");
    assert_eq!(again, answer);
    let journaled: Vec<_> = (access.events.iter())
        .map(|event| {
            (
                event.kind.as_str(),
                event.payload["display"]["lock_dashed"].clone(),
            )
        })
        .collect();
    assert_eq!(
        journaled,
        [(MARK_EVENT_KIND, json!(true))],
        "the move journals once, its display without the marks"
    );
    assert!(access.events[0].payload.get("marks").is_none());
    assert_eq!(
        window.persisted,
        [SharedChange::LockMark],
        "persisted for every tab once; a repeat moves nothing"
    );
}
