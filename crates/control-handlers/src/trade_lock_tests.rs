//! The calls' wiring only: the reads dock read-only for an observer and
//! answer the active desk's lock as the published result, an entry the lock
//! refuses comes back coded with its rule — each rule through a placement,
//! a reversal and a working entry's bracket edit — and the marks' display
//! set docks in the cockpit tier and persists once per change. What the lock
//! decides is `quantick_paper::trading_lock`'s tests.

use quantick_control_host::actions::ActionRegistry;
use quantick_engine::civil::CivilDate;
use quantick_indicators::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{LockDay, LockHandle, LockRules, RouteDay, TradingLock};
use quantick_session::lock_watch::LockWatch;
use quantick_session::lock_watch::saved::WatchedLocks;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::*;
use crate::test_support::{DeskWindow, FakeAccess, FakeWindow};
use crate::trade::{
    BRACKET_CAPABILITY_ID, CAPABILITY_VERSION, PLACE_CAPABILITY_ID, REVERSE_CAPABILITY_ID,
};

/// A desk marked at 100 whose account answers to a lock that allows no
/// position over 2 contracts; nothing can land on disk.
fn locked_desk() -> DeskWindow {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    desk_under(rules)
}

/// A desk marked at 100, its ticket set to 1, under a lock with `rules`.
fn desk_under(rules: LockRules) -> DeskWindow {
    desk_with(rules, None, |_| {})
}

fn print(agg_id: u64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id,
        timestamp_ms: 0,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

/// [`desk_under`], the lock resuming `day`, once `before` ran on the
/// account with no lock yet.
fn desk_with(
    rules: LockRules,
    day: Option<LockDay>,
    before: impl FnOnce(&mut PaperAccount),
) -> DeskWindow {
    let scratch = crate::scratch::ScratchDir::new("trade-lock");
    let mut account = PaperAccount::with_trades_dir(scratch.path().join("paper"));
    account.set_symbol("LOCKX");
    account.seed(&print(0));
    before(&mut account);
    let lock = LockHandle::new(TradingLock::new(rules, day));
    lock.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    account.set_trading_lock(lock);
    let mut window = DeskWindow::new(account);
    window.scratch = Some(scratch);
    window.desk.paper.desk.ticket.qty_text = "1".to_owned();
    window
}

/// The rule under test with the stop rule beside it (10 pts), as a trader
/// runs them.
fn with_stop(rule: impl FnOnce(&mut LockRules)) -> LockRules {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rule(&mut rules);
    rules
}

/// The levels each call states: how far a bracket edit widens the working
/// entry's stop, the stop a placement names, and the ticket's stop offset a
/// reversal takes.
struct Levels {
    widen: &'static str,
    entry_stop: &'static str,
    ticket_stop: &'static str,
}

/// How each call answers, in turn, on a desk long 1 at 100 with a buy limit
/// of 1 working at 90 (stop 85, target 110), both from before the lock, under
/// `rules` on a day standing as `day`: `goes`, or the rule a refusal codes.
/// The bracket edits come first — strip, widen, target only, tighten — then
/// a market buy of 1, then a reversal.
fn answers(rules: LockRules, day: RouteDay, levels: &Levels) -> Vec<String> {
    let mut id = 0;
    let today = LockDay {
        session_date: "2026-12-03".to_owned(),
        rules: rules.clone(),
        routes: [("sim".to_owned(), day)].into(),
        killed: false,
    };
    let mut window = desk_with(rules, Some(today), |account| {
        let buy = OrderIntent::market(quantick_engine::Side::Buy, Decimal::ONE);
        account.try_place_intent(buy).expect("no lock yet");
        account.on_trade(&print(1));
        let stop = Bracket::whole(Some(Decimal::from(85)), Some(Decimal::from(110)));
        let limit = OrderIntent::limit(quantick_engine::Side::Buy, Decimal::ONE, Decimal::from(90));
        account
            .try_place_intent(limit.with_bracket(stop))
            .expect("no lock yet");
        id = account.working_orders()[0].id.0;
    });
    window.desk.paper.desk.ticket.stop_offset_text = levels.ticket_stop.to_owned();
    let bracket = |stop: Option<&str>, target| json!({ "order_id": id, "stop_loss": stop, "take_profit": target });
    let calls = [
        (BRACKET_CAPABILITY_ID, bracket(None, "110")),
        (BRACKET_CAPABILITY_ID, bracket(Some(levels.widen), "110")),
        (BRACKET_CAPABILITY_ID, bracket(Some("85"), "115")),
        (BRACKET_CAPABILITY_ID, bracket(Some("88"), "115")),
        (
            PLACE_CAPABILITY_ID,
            json!({ "side": "buy", "kind": "market", "quantity": "1", "stop_loss": levels.entry_stop }),
        ),
        (REVERSE_CAPABILITY_ID, json!({})),
    ];
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let mut access = FakeAccess::with_budget(0);
    let trader = FakeWindow::trader();
    let answer = |(id, input): (&str, Value)| {
        let call = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        match (call.handler)(&mut window, &mut access, &trader, &input) {
            Ok(answer) => {
                assert_eq!(answer["accepted"], true, "{id} {input}: {answer}");
                "goes".to_owned()
            }
            Err(error) => {
                let denied = quantick_control::error::codes::PERMISSION_DENIED;
                assert_eq!(error.code.as_str(), denied, "{id} {input}: {error:?}");
                let details = error.context.details.expect("the rule is named");
                details["trading_lock"]
                    .as_str()
                    .expect("a rule id")
                    .to_owned()
            }
        }
    };
    calls.into_iter().map(answer).collect()
}

const PAST_THE_RULE: Levels = Levels {
    widen: "75",
    entry_stop: "95",
    ticket_stop: "5",
};

#[test]
fn the_stop_rule_refuses_each_call_that_strips_or_widens_a_stop() {
    let levels = Levels {
        entry_stop: "80",
        ticket_stop: "20",
        ..PAST_THE_RULE
    };
    assert_eq!(
        answers(with_stop(|_| {}), RouteDay::default(), &levels),
        ["stop", "stop", "goes", "goes", "stop", "stop"],
    );
}

#[test]
fn the_stop_budget_refuses_each_call_whose_stop_risks_more_than_the_day_has_left() {
    // 3 pts left and a 3 pts overshoot: 6 pts at risk at most.
    let rules = with_stop(|rules| {
        rules.daily_loss.enabled = true;
        rules.daily_loss.limit_points = Decimal::from(3);
        rules.daily_loss.contract_margin_points = Decimal::ONE;
        rules.daily_loss.final_contract_points = Decimal::ONE;
        rules.auto_flatten.overshoot_points = Decimal::from(3);
    });
    let levels = Levels {
        widen: "82",
        entry_stop: "92",
        ticket_stop: "8",
    };
    assert_eq!(
        answers(rules, RouteDay::default(), &levels),
        [
            "stop",
            "stop_budget",
            "goes",
            "goes",
            "stop_budget",
            "stop_budget"
        ],
    );
}

#[test]
fn a_pause_refuses_entries_but_never_a_tighter_stop_or_a_target() {
    let rules = with_stop(|rules| rules.pause.enabled = true);
    let mut paused = RouteDay::default();
    paused.pause_until_ms = Some(600_000);
    assert_eq!(
        answers(rules, paused, &PAST_THE_RULE),
        ["stop", "stop", "goes", "goes", "pause", "pause"],
    );
}

#[test]
fn a_day_past_its_loss_limit_refuses_entries_but_never_a_tighter_stop_or_a_target() {
    let rules = with_stop(|rules| {
        rules.daily_loss.enabled = true;
        rules.daily_loss.limit_points = Decimal::from(5);
    });
    let mut past = RouteDay::default();
    past.net_points = Decimal::from(-10);
    past.gross_loss_points = Decimal::TEN;
    past.locked = Some("day loss -10 passed your limit of -5 pts".to_owned());
    assert_eq!(
        answers(rules, past, &PAST_THE_RULE),
        ["stop", "stop", "goes", "goes", "daily_loss", "daily_loss"],
    );
}

#[test]
fn a_tripped_cutoff_refuses_entries_and_the_read_says_why_with_the_rule_null() {
    let rules = with_stop(|rules| rules.cutoff.enabled = true);
    let mut tripped = RouteDay::default();
    tripped.net_points = Decimal::from(-10);
    tripped.cutoff = Some("from 12:00 the day is at -10 pts - no entries".to_owned());
    assert_eq!(
        answers(rules.clone(), tripped.clone(), &PAST_THE_RULE),
        ["stop", "stop", "goes", "goes", "cutoff", "cutoff"],
    );

    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let today = LockDay {
        session_date: "2026-12-03".to_owned(),
        rules: rules.clone(),
        routes: [("sim".to_owned(), tripped)].into(),
        killed: false,
    };
    let mut window = desk_with(rules, Some(today), |_| {});
    let (agent, mut access) = (FakeWindow::assistant(), FakeAccess::with_budget(0));
    let answer = (read.handler)(&mut window, &mut access, &agent, &json!({})).expect("read");
    read.output
        .validate(&answer)
        .expect("the published v1 result");
    assert_eq!(answer["rules"]["cutoff"]["at"], "12:00");
    let sim = &answer["routes"][0];
    assert_eq!((&sim["locked"], &sim["rule"]), (&json!(true), &Value::Null));
    assert_eq!(sim["why"], "from 12:00 the day is at -10 pts - no entries");
}

#[test]
fn the_max_size_refuses_an_entry_past_it_but_a_reversal_of_the_same_size_goes() {
    let rules = with_stop(|rules| rules.max_size.enabled = true);
    assert_eq!(
        answers(rules, RouteDay::default(), &PAST_THE_RULE),
        ["stop", "stop", "goes", "goes", "max_size", "goes"],
    );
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

#[test]
fn an_agents_loosening_set_waits_for_the_next_session_and_its_tightening_is_todays() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let set = registry
        .lookup(SET_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut access = FakeAccess::with_budget(0);
    let mut window = locked_desk();
    let agent = FakeWindow::assistant();
    let mut call = |preset: &str| {
        let input = json!({ "preset": preset });
        let answer = (set.handler)(&mut window, &mut access, &agent, &input).expect(preset);
        set.output.validate(&answer).expect("the published result");
        answer
    };
    let loosened = call("off");
    assert_eq!(loosened["edit_takes_effect"], "next_session", "a quiet day");
    assert_eq!(
        loosened["rules"]["max_size"]["enabled"], true,
        "today's stand"
    );
    assert_eq!(loosened["next_rules"]["max_size"]["enabled"], false);

    let tightened = call("strict");
    assert_eq!(tightened["edit_takes_effect"], "today");
    assert_eq!(tightened["rules"]["pause"]["minutes"], 30);
    assert_eq!(tightened.get("next_rules"), None, "nothing waits");

    // A preset never takes an agent's waiting warn mode into today.
    let mut warn = Preset::Strict.rules(quantick_paper::trading_lock::LockMode::Warn);
    warn.max_size.enabled = false;
    let input = json!({ "rules": warn });
    (set.handler)(&mut window, &mut access, &agent, &input).expect("the warn set");
    let trader = FakeWindow::trader();
    let input = json!({ "preset": "standard" });
    let standard = (set.handler)(&mut window, &mut access, &trader, &input).expect("standard");
    assert_eq!(standard["edit_takes_effect"], "today");
    assert_eq!(standard["rules"]["mode"], "refuse", "today's mode stays");
}

#[test]
fn an_unreadable_rules_file_reads_as_such_and_an_agent_restores_the_last_rules() {
    use quantick_paper::trading_lock::store;
    let home = crate::scratch::ScratchDir::new("trade-lock-restore");
    let (rules_path, day_path) = (
        home.path().join(store::RULES_FILE),
        home.path().join(store::DAY_FILE),
    );
    let written = "[max_size]\nenabled = true\n[assets.WINFUT]\nenabled = false\n";
    std::fs::write(&rules_path, written).expect("rules written");
    drop(store::HostedLock::open(
        rules_path.clone(),
        day_path.clone(),
    ));
    std::fs::write(&rules_path, "[max_size]\nenabled = \"yes\"\n").expect("broken by hand");
    let hosted = store::HostedLock::open(rules_path, day_path);
    let to = quantick_paper::trading_lock::AssetMove::from((vec!["WIN*".to_owned()], false));
    hosted.handle.tell_moves([("WINFUT".to_owned(), to)]);
    hosted.handle.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    let mut account = PaperAccount::with_trades_dir(home.path().join("paper"));
    account.set_symbol("LOCKX");
    account.seed(&print(0));
    account.set_trading_lock(hosted.handle.clone());
    let mut window = DeskWindow::new(account);

    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let restore = registry
        .lookup(RESTORE_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    assert!(!restore.descriptor.read_only);
    let required: Vec<_> = (restore.descriptor.required_permissions.iter())
        .map(|permission| permission.as_str())
        .collect();
    assert_eq!(required, ["trade"]);

    let (agent, mut access) = (FakeWindow::assistant(), FakeAccess::with_budget(0));
    let before = (read.handler)(&mut window, &mut access, &agent, &json!({})).expect("read");
    read.output.validate(&before).expect("the published result");
    assert_eq!(before["rules_file"]["state"], "unreadable");
    assert_eq!(before["rules_file"]["last_good"], true);
    assert!(
        before["rules_file"]["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty())
    );
    assert_eq!(before["rules"]["max_size"]["enabled"], true, "the copy's");
    let moved = &before["moved_sections"][0];
    assert_eq!(moved["section"], "WINFUT");
    assert_eq!(moved["use_instead"], "WIN*");
    assert!(moved["why"].as_str().is_some_and(|why| !why.is_empty()));
    let row = &before["routes"][0];
    assert_eq!(row["locked"], true, "no entry goes meanwhile");
    assert_eq!(
        (&row["rule"], &row["size_allowed_now"]),
        (&json!(null), &json!("0"))
    );
    let why = row["why"].as_str().expect("said");
    assert!(why.contains("its rules file cannot be read"), "{why}");

    let answer = (restore.handler)(&mut window, &mut access, &agent, &json!({})).expect("restored");
    restore
        .output
        .validate(&answer)
        .expect("the published result");
    assert_eq!(answer["rules_file"]["state"], "read");
    assert_eq!(
        answer["rules"]["max_size"]["enabled"], true,
        "today's again"
    );
    let event = access.events.last().expect("journaled");
    assert_eq!(event.kind.as_str(), RESTORED_EVENT_KIND);
    assert_eq!(event.payload["asked"], json!({}));

    let again = (restore.handler)(&mut window, &mut access, &agent, &json!({})).unwrap_err();
    assert_eq!(
        again.code.as_str(),
        quantick_control::error::codes::INVALID_REQUEST
    );
    assert_eq!(
        again.message,
        "the rules file reads - there is nothing to restore"
    );
}

#[test]
fn lock_now_is_the_traders_and_locks_the_active_charts_asset_or_the_one_named() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let lock_now = registry
        .lookup(LOCK_NOW_CAPABILITY_ID, CAPABILITY_VERSION)
        .expect("docked with the trade calls");
    let required: Vec<_> = (lock_now.descriptor.required_permissions.iter())
        .map(|permission| permission.as_str())
        .collect();
    assert_eq!(required, ["trade"], "the trader's grant");

    let mut window = desk_under(LockRules::default());
    window.desk.paper.account_mut().set_lock_asset("WIN");
    let (trader, mut access) = (FakeWindow::trader(), FakeAccess::with_budget(0));
    let paper = json!({ "route": "paper" });
    let refused = (lock_now.handler)(&mut window, &mut access, &trader, &paper).unwrap_err();
    assert_eq!(
        refused.code.as_str(),
        quantick_control::error::codes::INVALID_REQUEST
    );
    let real_btc = json!({ "route": "real", "asset": "BTC" });
    (lock_now.handler)(&mut window, &mut access, &trader, &real_btc).expect("REAL BTC");
    let answer = (lock_now.handler)(&mut window, &mut access, &trader, &json!({})).expect("here");
    lock_now.output.validate(&answer).expect("its result");
    let row = |route: &str, asset: &str| {
        let rows = answer["routes"].as_array().expect("rows");
        rows.iter()
            .find(|row| row["route"] == route && row["asset"] == asset)
            .cloned()
            .unwrap_or_else(|| panic!("a {route} {asset} row"))
    };
    for (route, asset) in [("sim", "WIN"), ("real", "BTC")] {
        let row = row(route, asset);
        assert_eq!((&row["manual"], &row["rule"]), (&json!(true), &Value::Null));
    }
    let place = registry
        .lookup(PLACE_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let one = json!({ "side": "buy", "kind": "market", "quantity": "1" });
    let refused = (place.handler)(&mut window, &mut access, &trader, &one).unwrap_err();
    assert_eq!(
        refused.context.details.expect("named")["trading_lock"],
        "manual"
    );
}

/// On a chart playing a recording the read and a plain lock are that
/// recording's own day; an edit of the rules, and a broker's route by name,
/// are the live one's.
#[test]
fn on_a_recordings_chart_only_its_own_day_is_read_and_locked() {
    use quantick_paper::report::SessionSource;
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let mut window = desk_with(LockRules::default(), None, |account| {
        account.set_session_source(SessionSource::Replay);
    });
    window.desk.paper.account_mut().set_lock_asset("LOCKX");
    window.desk.paper.on_trade(&print(1));
    let (trader, mut access) = (FakeWindow::trader(), FakeAccess::with_budget(0));
    let mut call = |window: &mut DeskWindow, id: &str, input: Value| {
        let call = registry.lookup(id, CAPABILITY_VERSION).expect(id);
        let answer = (call.handler)(window, &mut access, &trader, &input).expect(id);
        call.output.validate(&answer).expect("the published result");
        answer
    };
    let live = |window: &DeskWindow| {
        let host = window.desk.paper.account().host_lock().expect("one");
        serde_json::to_value(host.report()).expect("a report")
    };
    let before = live(&window);
    assert_eq!(before.get("replay"), None, "said only of a recording");

    call(&mut window, LOCK_NOW_CAPABILITY_ID, json!({}));
    let read = call(&mut window, READ_CAPABILITY_ID, json!({}));
    assert_eq!(read["replay"], true);
    let locked = |report: &Value, route: &str| {
        let rows = report["routes"].as_array().expect("rows").clone();
        (rows.iter()).any(|row| row["route"] == route && row["manual"] == true)
    };
    assert!(locked(&read, "sim"), "{read}");
    assert_eq!(live(&window)["routes"], before["routes"], "untouched");

    let standard = json!({ "preset": "standard" });
    let set = call(&mut window, SET_CAPABILITY_ID, standard);
    assert_eq!(set.get("replay"), None);
    assert_eq!(live(&window)["rules"]["daily_loss"]["enabled"], true);

    call(
        &mut window,
        LOCK_NOW_CAPABILITY_ID,
        json!({ "route": "real" }),
    );
    let after = live(&window);
    assert!(locked(&after, "real") && !locked(&after, "sim"), "{after}");
}

#[test]
fn a_preset_keeps_each_assets_own_rules() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let set = registry
        .lookup(SET_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut rules = LockRules::default();
    rules.assets.insert(
        "BTC".to_owned(),
        LockRules {
            enabled: false,
            ..LockRules::default()
        },
    );
    let mut window = desk_under(rules);
    let (trader, mut access) = (FakeWindow::trader(), FakeAccess::with_budget(0));
    let standard = json!({ "preset": "standard" });
    let answer = (set.handler)(&mut window, &mut access, &trader, &standard).expect("the edit");
    assert_eq!(answer["rules"]["assets"]["BTC"]["enabled"], false);
    assert_eq!(answer["rules"]["daily_loss"]["enabled"], true);
}

/// The toolbar's and the Discipline window's Lock now, the window's Save and
/// the banner's Restore are each the very call an agent sends: one id,
/// version and input, so the registry runs and journals them alike.
#[test]
fn the_hands_lock_calls_are_the_agents_wire_calls() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let rules = Preset::Standard.rules(quantick_paper::trading_lock::LockMode::Refuse);
    let rows = [
        ("lock now", lock_now(), "trade.lock.lock_now", json!({})),
        (
            "save",
            set_rules(rules.clone()),
            "trade.lock.set",
            json!({ "rules": rules }),
        ),
        (
            "restore",
            restore(),
            "trade.lock.restore_last_good",
            json!({}),
        ),
    ];
    for (name, call, id, input) in rows {
        assert_eq!(
            (call.id, call.version, &call.input),
            (id, CAPABILITY_VERSION, &input),
            "{name}"
        );
        assert!(
            registry.lookup(call.id, call.version).is_some(),
            "{name} is docked"
        );
    }
}

#[test]
fn a_refusal_names_the_call_that_reads_the_lock_behind_it() {
    let next = |rule| {
        let sentence = "no".to_owned();
        let refusal = Reason {
            rule,
            sentence,
            question: None,
        };
        locked_error(&refusal).context.next_steps[0].clone()
    };
    let own = quantick_paper::plugin_api::Rule {
        id: "max_size",
        name: "size",
    };
    assert!(next(own).contains("trade.lock.read"));
    assert!(next(SCRIPT_LOCK).contains("trade.lock.script.answers"));
}

/// A lock that says `shut` stands against any entry and lets every order go.
struct Shut;

impl ScriptRuntime for Shut {
    fn load(&self, _: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        Ok(Box::new(Self))
    }
}

impl Script for Shut {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        Ok(if input["standing"] == true {
            json!({ "said": ["refuse", "shut"], "read": [] })
        } else if hook == "__quantickAsk" {
            json!(["nothing"])
        } else {
            let declared = json!({ "kind": "lock", "title": "Mine", "bars": [], "standing": true });
            json!({ "declared": declared, "inputs": [] })
        })
    }
}

#[test]
fn the_read_lists_what_a_lock_script_says_stands_and_not_its_words() {
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let mut window = desk_under(LockRules::default());
    let scripts = |window: &mut DeskWindow| {
        let (agent, mut access) = (FakeWindow::assistant(), FakeAccess::with_budget(0));
        let answer = (read.handler)(window, &mut access, &agent, &json!({})).expect("read");
        read.output.validate(&answer).expect("the published result");
        answer["scripts"].clone()
    };
    assert_eq!(scripts(&mut window), Value::Null);

    let scratch = crate::scratch::ScratchDir::new("trade-lock-scripts");
    let mut locks = WatchedLocks::new(LockWatch::new(&Shut, std::time::Instant::now), &Shut);
    locks.open(&scratch.path().join("watched-locks.json"));
    locks
        .watch("mine.js", "a lock", None, None, false)
        .expect("a lock");
    locks.count("mine.js", true, false).expect("listed");
    let paper = &mut window.desk.paper;
    let host = paper.account().host_lock().expect("a lock").clone();
    locks
        .counting()
        .follow_live(&host, 0, quantick_engine::civil::TzOffset::default());
    paper.count_with(locks.counting());
    paper.ask_standing();
    assert_eq!(scripts(&mut window), json!([{ "script": "mine.js" }]));
    window.desk.paper.ask_standing();
    let said = json!([{ "script": "mine.js", "says": "refuse" }]);
    assert_eq!(scripts(&mut window), said);
}

#[test]
fn the_read_names_a_close_from_before_a_restart_that_was_not_confirmed() {
    use quantick_paper::trading_lock::store;
    let home = crate::scratch::ScratchDir::new("trade-lock-unconfirmed-close");
    let record = "version = 1\n[day]\nsession_date = \"2026-12-03\"\n\
        [day.routes.\"real:WIN\".ledger]\nmanual = true\n\
        [[day.routes.\"real:WIN\".closes_due]]\nsymbol = \"WINZ26\"\naccount = \"7 at DESK-1\"\n";
    std::fs::write(home.path().join(store::RECORD_FILE), record).expect("recorded");
    let hosted = store::HostedLock::open(
        home.path().join(store::RULES_FILE),
        home.path().join(store::DAY_FILE),
    );
    hosted.handle.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    let mut account = PaperAccount::with_trades_dir(home.path().join("paper"));
    account.set_trading_lock(hosted.handle.clone());
    let mut window = DeskWindow::new(account);
    let mut registry = ActionRegistry::<DeskWindow, FakeAccess>::new();
    crate::trade::register(&mut registry).unwrap();
    let read = registry
        .lookup(READ_CAPABILITY_ID, CAPABILITY_VERSION)
        .unwrap();
    let (agent, mut access) = (FakeWindow::assistant(), FakeAccess::with_budget(0));
    let answer = (read.handler)(&mut window, &mut access, &agent, &json!({})).expect("read");
    read.output.validate(&answer).expect("the published result");
    let closes = answer["unconfirmed_closes"].as_array().expect("listed");
    assert_eq!(closes.len(), 1);
    let said = closes[0].as_str().unwrap_or_default();
    assert!(said.starts_with("REAL: "), "{said}");
    assert!(said.contains("WINZ26 on account 7 at DESK-1"), "{said}");
}
