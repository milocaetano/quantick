//! A halt is for the account it was pressed on: what the app asks a bridge,
//! new or old, what it says, and whether exits wait for the bridge's sweep.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use quantick_broker_mt5::Mt5Venue;
use quantick_broker_mt5::fake::FakeBridgeHandle;
use quantick_broker_mt5::machine::NO_ACCOUNT;
use quantick_broker_mt5::wire::EXEC_SCHEMA_VERSION;
use quantick_trading::broker::HaltedAccount;
use quantick_trading::{
    BrokerVenue, ExitReason, OrderIntent, RejectReason, TradingVenue, VenueEvent,
};
use serde_json::{Value, json};
use support::{LOGIN, MAGIC, Snapshot, account, deal, dec, only, order, position, venue};

const OTHER: u64 = 7;

fn named(logins: &[u64]) -> Value {
    let name = |login: &u64| json!({"login": login, "server": "Broker-DEMO", "trade_mode": "demo"});
    logins.iter().map(name).collect()
}

/// A bridge that keeps halts to their account, or one from before.
fn hello(bridge: &FakeBridgeHandle, by_account: bool) {
    bridge.push(&json!({
        "type": "exec_hello", "schema": EXEC_SCHEMA_VERSION, "instance": "b",
        "halts_by_account": by_account,
    }));
}

/// A state on `login` with a long of 2, halted for `on` if it is.
fn state(login: u64, on: Option<&[u64]>) -> Value {
    let mut state = Snapshot::new().position(position(77, "buy", 2, 125_000, MAGIC));
    state.account = account(login, "demo", "exchange");
    let mut line = state.line();
    line["halted"] = json!(on.is_some());
    if let Some(on) = on {
        line["halted_on"] = named(on);
    }
    line
}

/// Connected and read on `login`, everything sent so far taken.
fn read_on(login: u64, by_account: bool) -> (Mt5Venue, FakeBridgeHandle) {
    let (mut venue, bridge) = venue();
    bridge.connect("b");
    venue.poll();
    hello(&bridge, by_account);
    bridge.push(&state(login, None));
    venue.poll();
    venue.tick(0);
    bridge.take_sent();
    (venue, bridge)
}

fn halts(bridge: &FakeBridgeHandle) -> Vec<Value> {
    let sent = bridge.take_sent().into_iter();
    sent.filter(|line| line["type"] == "halt").collect()
}

fn note(venue: &Mt5Venue) -> String {
    venue.kill_bridge().note.unwrap_or_default()
}

#[test]
fn a_press_names_the_account_on_screen_to_any_bridge_at_once() {
    for by_account in [true, false] {
        let (mut venue, bridge) = read_on(LOGIN, by_account);
        venue.halt();
        let halt = only(&bridge.take_sent(), "halt");
        assert_eq!(halt["accounts"], named(&[LOGIN]), "{by_account}");
        bridge.push(&json!({"type": "reply", "id": halt["id"], "retcode": null, "halted": true}));
        bridge.push(&state(
            LOGIN,
            by_account.then_some(&[LOGIN][..]).or(Some(&[])),
        ));
        venue.poll();
        assert_eq!(note(&venue), "", "its own account: nothing to explain");
        assert!(halts(&bridge).is_empty(), "held: not asked again");
    }
}

#[test]
fn a_press_with_the_link_down_reaches_its_own_account_when_the_link_is_back() {
    for by_account in [true, false] {
        for back_on in [LOGIN, OTHER] {
            let case = format!("{by_account}, {back_on}");
            let (mut venue, bridge) = read_on(LOGIN, by_account);
            bridge.disconnect();
            venue.poll();
            venue.halt();
            assert!(halts(&bridge).is_empty(), "{case}");
            bridge.connect("b");
            hello(&bridge, by_account);
            venue.poll();
            let first = halts(&bridge);
            assert!(first.iter().all(|h| h["accounts"] == named(&[LOGIN])));
            // The bridge hears it before it says a state, or not at all yet.
            assert_eq!(first.is_empty(), !by_account, "{case}");
            bridge.push(&state(back_on, by_account.then_some(&[LOGIN][..])));
            venue.poll();
            let asked = halts(&bridge).len();
            let expected = usize::from(!by_account && back_on == LOGIN);
            assert_eq!(asked, expected, "an older one would close there: {case}");
            assert!(venue.halted(), "{case}");
            let buy = OrderIntent::market(quantick_engine::Side::Buy, dec(1));
            let entry = venue.submit(buy);
            assert!(matches!(entry[..], [VenueEvent::Rejected(_)]), "{case}");
            let other = "1234567 at Broker-DEMO, not confirmed flat";
            assert_eq!(note(&venue).contains(other), back_on == OTHER, "{case}");
        }
    }
}

#[test]
fn a_bridge_that_does_not_hold_the_halt_for_this_account_is_asked_again() {
    for by_account in [true, false] {
        let (mut venue, bridge) = read_on(LOGIN, by_account);
        venue.halt();
        let id = only(&bridge.take_sent(), "halt")["id"].clone();
        bridge.push(&state(LOGIN, None));
        venue.poll();
        assert!(halts(&bridge).is_empty(), "the first is still on its way");
        bridge.push(&json!({"type": "reply", "id": id, "retcode": null, "halted": true}));
        bridge.push(&state(LOGIN, None));
        venue.poll();
        assert_eq!(halts(&bridge).len(), 1, "{by_account}");
    }
}

#[test]
fn a_press_on_a_second_account_halts_both() {
    let (mut venue, bridge) = read_on(LOGIN, true);
    venue.halt();
    bridge.push(&state(OTHER, Some(&[LOGIN])));
    venue.poll();
    bridge.take_sent();
    venue.halt();
    let halt = only(&bridge.take_sent(), "halt");
    assert_eq!(halt["accounts"], named(&[LOGIN, OTHER]));
    let said = note(&venue);
    assert!(said.contains("1234567 at Broker-DEMO"), "{said}");
    assert!(said.contains("for this account too"), "{said}");
}

#[test]
fn a_press_before_any_account_was_seen_is_for_the_first_that_logs_in() {
    for by_account in [true, false] {
        let (mut venue, bridge) = venue();
        venue.halt();
        assert!(note(&venue).contains("the first account that logs in"));
        bridge.connect("b");
        hello(&bridge, by_account);
        venue.poll();
        // A new bridge latches for no account yet.
        for halt in halts(&bridge) {
            assert_eq!(halt["accounts"], json!([]));
            let id = &halt["id"];
            bridge.push(&json!({"type": "reply", "id": id, "retcode": null, "halted": true}));
        }
        let mut out = state(LOGIN, by_account.then_some(&[][..]));
        out["account"] = Value::Null;
        out["positions"] = json!([]);
        bridge.push(&out);
        venue.poll();
        assert!(halts(&bridge).is_empty());
        bridge.push(&state(LOGIN, by_account.then_some(&[][..])));
        venue.poll();
        let sent = halts(&bridge);
        assert_eq!(venue.kill_bridge().accounts.len(), 1, "{by_account}");
        assert_eq!(sent.len(), 1, "asked for it by name: {by_account}");
        assert_eq!(sent[0]["accounts"], named(&[LOGIN]));
    }
}

/// The app starts again with a halt file: whoever logs in is not halted by it.
#[test]
fn a_halt_kept_from_an_earlier_run_names_no_account_by_itself() {
    let (mut venue, bridge) = venue();
    venue.hold_halt(&[]);
    assert!(venue.halted());
    bridge.connect("b");
    hello(&bridge, true);
    venue.poll();
    let sent = halts(&bridge);
    assert!(sent.iter().all(|h| h["accounts"] == json!([])), "{sent:?}");
    bridge.push(&state(OTHER, Some(&[LOGIN])));
    venue.poll();
    venue.tick(0);
    assert!(halts(&bridge).is_empty());
    assert!(note(&venue).contains("1234567 at Broker-DEMO"));
    bridge.push(&state(OTHER, Some(&[])));
    venue.poll();
    venue.halt();
    let sent = halts(&bridge);
    let on = &sent.last().expect("a press asks")["accounts"];
    assert_eq!(*on, named(&[LOGIN, OTHER]), "a press names it");
}

/// The venue is built again while the halt stands: it is for the same account.
#[test]
fn a_halt_handed_to_a_new_venue_is_asked_for_by_name_and_for_no_other() {
    for by_account in [true, false] {
        let (mut venue, bridge) = venue();
        venue.hold_halt(&[HaltedAccount {
            login: LOGIN,
            server: "Broker-DEMO".into(),
            trade_mode: quantick_trading::TradeMode::Demo,
        }]);
        bridge.connect("b");
        hello(&bridge, by_account);
        bridge.push(&state(OTHER, None));
        venue.poll();
        venue.tick(0);
        let sent = halts(&bridge);
        let held = named(&[LOGIN]);
        assert!(sent.iter().all(|h| h["accounts"] == held), "{sent:?}");
        assert_eq!(sent.is_empty(), !by_account, "an older one closes here");
        assert!(note(&venue).contains("1234567 at Broker-DEMO"));
        bridge.push(&state(LOGIN, None));
        venue.poll();
        venue.tick(0);
        let asked = !halts(&bridge).is_empty();
        assert!(asked || by_account, "asked on its own account");
    }
}

#[test]
fn a_halt_for_no_known_account_says_so_until_pressed_again_or_cleared() {
    let (mut venue, bridge) = read_on(LOGIN, true);
    bridge.push(&state(LOGIN, Some(&[])));
    venue.poll();
    assert!(note(&venue).contains("an account that is not known"));
    let refused = venue.submit(OrderIntent::market(quantick_engine::Side::Buy, dec(1)));
    assert!(matches!(refused[..], [VenueEvent::Rejected(_)]));
    assert!(halts(&bridge).is_empty(), "nothing asked by guess");
    venue.resume();
    let id = only(&bridge.take_sent(), "resume")["id"].clone();
    bridge.push(&json!({"type": "reply", "id": id, "retcode": null, "halted": false}));
    bridge.push(&state(LOGIN, None));
    venue.poll();
    assert!(!venue.halted());
    assert_eq!(note(&venue), "");
    assert!(venue.kill_bridge().accounts.is_empty());
}

#[test]
fn an_older_bridge_that_closes_on_any_account_is_said_to() {
    let (mut venue, bridge) = read_on(OTHER, false);
    bridge.push(&state(OTHER, Some(&[])));
    venue.poll();
    let said = note(&venue);
    assert!(
        said.contains("older bridge closes on any account"),
        "{said}"
    );
}

/// On an account no halt is for, no sweep comes: a flatten that waits for an
/// order is finished here.
#[test]
fn a_waiting_flatten_is_left_to_the_sweep_only_where_one_comes() {
    for (on, own_closes) in [([LOGIN], 0), ([OTHER], 1)] {
        let (mut venue, bridge) = read_on(LOGIN, true);
        let mut listed = state(LOGIN, Some(&on));
        listed["orders"] = json!([order(501, "sell", "limit", 2, 125_500, MAGIC)]);
        bridge.push(&listed);
        venue.poll();
        venue.flatten();
        let sent = bridge.take_sent();
        assert!(sent.iter().all(|line| line["type"] != "close"), "{sent:?}");
        let cancel = only(&sent, "cancel")["id"].clone();
        bridge.push(&json!({
            "type": "reply", "id": cancel, "retcode": 10009, "comment": "", "order": 501,
        }));
        let mut gone = state(LOGIN, Some(&on));
        gone["closed_orders"] = json!([{"ticket": 501, "state": "canceled"}]);
        let mut closes = 0;
        for _ in 0..4 {
            bridge.push(&gone);
            venue.poll();
            let sent = bridge.take_sent();
            closes += sent.iter().filter(|line| line["type"] == "close").count();
        }
        assert_eq!(closes, own_closes, "{on:?}");
    }
}

/// A close asked for here, the trader's or the lock's, does not wait for the
/// sweep, nor for the halt to be this account's.
#[test]
fn a_flatten_goes_out_at_once_whichever_account_is_halted() {
    for on in [LOGIN, OTHER] {
        let (mut venue, bridge) = read_on(LOGIN, true);
        bridge.push(&state(LOGIN, Some(&[on])));
        venue.poll();
        assert!(venue.halted());
        venue.flatten();
        let close = only(&bridge.take_sent(), "close");
        assert_eq!(close["position"], 77, "{on}");
    }
}

/// "Close it by hand" beside the sweep's own close would turn the position.
#[test]
fn a_close_refused_beside_the_sweeps_own_says_that_it_is_being_closed() {
    let (mut venue, bridge) = read_on(LOGIN, true);
    bridge.push(&state(LOGIN, Some(&[LOGIN])));
    venue.poll();
    venue.flatten();
    let close = only(&bridge.take_sent(), "close");
    let words =
        "kill.halted: the kill switch is already closing this position, wait for it - not executed";
    bridge.push(&json!({"type": "reply", "id": close["id"], "retcode": null, "error": words, "code": "kill.halted"}));
    let refused = [VenueEvent::Rejected(RejectReason::KillCloses)];
    assert_eq!(venue.poll(), refused);
    assert_eq!(venue.closes_in_flight(), 0, "nothing of it is waited for");
}

/// A close this side never sent is the sweep's only where one comes.
#[test]
fn a_close_is_booked_as_the_kill_switchs_only_on_an_account_it_is_for() {
    for (on, booked) in [
        ([LOGIN], ExitReason::KillSwitch),
        ([OTHER], ExitReason::Manual),
    ] {
        let (mut venue, bridge) = read_on(LOGIN, true);
        bridge.push(&state(LOGIN, Some(&on)));
        venue.poll();
        let mut flat = state(LOGIN, Some(&on));
        flat["positions"] = json!([]);
        let gone = deal(9_001, 7_001, 77, "sell", "out", "expert", 2, 124_900);
        flat["deals"] = json!([gone]);
        bridge.push(&flat);
        let reason = venue.poll().into_iter().find_map(|event| match event {
            VenueEvent::Closed { trade, .. } => Some(trade.exit_reason),
            _ => None,
        });
        assert_eq!(reason, Some(booked), "{on:?}");
    }
}

/// An older bridge writes login 0 while the terminal is logged out: no
/// account was seen, so the halt is for the first that logs in.
#[test]
fn login_zero_is_no_account_anywhere() {
    let (mut venue, bridge) = venue();
    bridge.connect("b");
    venue.poll();
    hello(&bridge, false);
    let mut out = state(0, None);
    out["account"]["server"] = json!("");
    out["positions"] = json!([]);
    bridge.push(&out);
    venue.poll();
    venue.tick(0);
    assert!(venue.account().is_none());
    assert_eq!(venue.core().write_block(), Some(NO_ACCOUNT));
    venue.halt();
    bridge.push(&out);
    venue.poll();
    let said = note(&venue);
    assert!(said.contains("the first account that logs in"), "{said}");
    assert!(venue.kill_bridge().accounts.is_empty(), "{said}");

    bridge.push(&state(LOGIN, None));
    venue.poll();
    let accounts = venue.kill_bridge().accounts;
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].login, LOGIN);
}

/// The bridge closes every few seconds at most, but the terminal may answer
/// nothing clear: then the trader has to look there.
#[test]
fn what_the_sweep_leaves_open_is_said_after_its_longest_wait() {
    let elsewhere = |mut line: Value| {
        line["positions"] = json!([]);
        line["own_elsewhere"] =
            json!([{"symbol": "WDOZ26", "net_volume": "1", "positions": 1, "orders": 0}]);
        line
    };
    let here = |line: Value| line;
    let unreadable = |mut line: Value| {
        line["positions"][0]["volume"] = json!("?");
        line
    };
    let resting = |mut line: Value| {
        line["positions"] = json!([]);
        line["orders"] = json!([order(650, "buy", "limit", 1, 124_000, MAGIC)]);
        line
    };
    let resting_elsewhere = |mut line: Value| {
        line["positions"] = json!([]);
        line["own_elsewhere"] =
            json!([{"symbol": "WDOZ26", "net_volume": "0", "positions": 0, "orders": 1}]);
        line
    };
    let shapes: [&dyn Fn(Value) -> Value; 5] =
        [&here, &elsewhere, &unreadable, &resting, &resting_elsewhere];
    for shape in shapes {
        for (on, late) in [(LOGIN, true), (OTHER, false)] {
            let (mut venue, bridge) = read_on(LOGIN, true);
            for second in 1..=20 {
                bridge.push(&shape(state(LOGIN, Some(&[on]))));
                venue.poll();
                venue.tick(second * 1_000);
                let said = note(&venue).contains("not closed yet, check the terminal");
                assert_eq!(said, late && second >= 13, "{on} at {second} s");
            }
            let mut flat = state(LOGIN, Some(&[on]));
            flat["positions"] = json!([]);
            flat["closed_orders"] = json!([{"ticket": 650, "state": "canceled"}]);
            bridge.push(&flat);
            venue.poll();
            venue.tick(21_000);
            assert!(!note(&venue).contains("not closed yet"), "closed");
        }
    }
}

/// Each account has its own wait, and a state that names none ends none.
#[test]
fn the_wait_of_a_position_left_open_belongs_to_its_account() {
    let (mut venue, bridge) = read_on(LOGIN, true);
    for second in 1..=30 {
        let login = if second <= 10 { LOGIN } else { OTHER };
        let mut line = state(login, Some(&[LOGIN, OTHER]));
        if second == 15 {
            line["account"] = Value::Null;
        }
        bridge.push(&line);
        venue.poll();
        venue.tick(second * 1_000);
        let said = note(&venue).contains("not closed yet");
        // The other account's position is read a second after its log-in.
        assert_eq!(said, second >= 24, "at {second} s");
    }
}

/// Pressed after the bridge cleared the halt and before a state says so.
#[test]
fn a_press_right_after_a_clear_is_not_for_the_account_cleared() {
    let (mut venue, bridge) = read_on(OTHER, true);
    bridge.push(&state(OTHER, Some(&[LOGIN])));
    venue.poll();
    venue.resume();
    let resume = only(&bridge.take_sent(), "resume");
    bridge.push(&json!({"type": "reply", "id": resume["id"], "retcode": null, "halted": false}));
    venue.poll();
    venue.halt();
    let halt = only(&bridge.take_sent(), "halt");
    assert_eq!(halt["accounts"], named(&[OTHER]));
    // Sent before the bridge read the press: it does not undo it.
    bridge.push(&state(OTHER, None));
    venue.poll();
    assert!(venue.halted(), "the press is not lost");
    assert_eq!(venue.kill_bridge().accounts.len(), 1);
}

/// Restarted beside a halt that stands, nobody logged in, and pressed.
#[test]
fn a_press_before_a_log_in_still_names_the_account_already_halted() {
    let (mut venue, bridge) = venue();
    bridge.connect("b");
    venue.poll();
    hello(&bridge, true);
    let mut out = state(0, Some(&[LOGIN]));
    out["positions"] = json!([]);
    bridge.push(&out);
    venue.poll();
    venue.tick(0);
    venue.halt();
    let said = note(&venue);
    for part in ["the first account that logs in", "1234567 at Broker-DEMO"] {
        assert!(said.contains(part), "{part}: {said}");
    }
    bridge.push(&state(OTHER, Some(&[LOGIN])));
    venue.poll();
    let halted: Vec<_> = (venue.kill_bridge().accounts.iter())
        .map(|account| account.login)
        .collect();
    assert_eq!(halted, [LOGIN, OTHER], "taken for the next one read");
}

/// Beside no account the lists say nothing, however often they come.
#[test]
fn another_programs_order_is_not_counted_again_while_nobody_is_logged_in() {
    let (mut venue, bridge) = read_on(LOGIN, true);
    let mut line = state(LOGIN, None);
    line["orders"] = json!([order(650, "buy", "limit", 1, 124_000, 0)]);
    bridge.push(&line);
    venue.poll();
    assert_eq!(venue.foreign_counts(), (0, 1));
    line["account"] = Value::Null;
    for _ in 0..3 {
        bridge.push(&line);
        venue.poll();
        assert_eq!(venue.foreign_counts(), (0, 1));
    }
}

/// The first state after a restart is enough: nothing here waits for a second.
#[test]
fn one_state_says_whether_the_halt_is_held_here_and_what_is_open_elsewhere() {
    for (by_account, on, held) in [
        (true, vec![LOGIN], true),
        (true, vec![OTHER], false),
        (false, vec![], true),
    ] {
        let (mut venue, bridge) = venue();
        bridge.connect("b");
        venue.poll();
        hello(&bridge, by_account);
        let mut line = state(LOGIN, Some(&on));
        line["positions"] = json!([]);
        line["own_elsewhere"] = json!([
            {"symbol": "WDOF27", "net_volume": "1", "positions": 1, "orders": 0}
        ]);
        bridge.push(&line);
        venue.poll();
        let kill = venue.kill_bridge();
        let said = (kill.held_here, kill.open_elsewhere, kill.late);
        assert_eq!(said, (held, true, false), "{by_account}, {on:?}");
        if held {
            for now in [0, 11_999, 12_000] {
                venue.tick(now);
                assert_eq!(venue.kill_bridge().late, now == 12_000, "{now}");
                bridge.push(&line);
                venue.poll();
            }
        }
        line["own_elsewhere"] = json!([]);
        bridge.push(&line);
        venue.poll();
        assert!(!venue.kill_bridge().open_elsewhere);
    }
}

/// An older bridge names no mode: its halt is for either of the two, and the
/// app's own, pressed on demo, is not for the real namesake, nor for the same
/// login on another server.
#[test]
fn a_halt_pressed_on_demo_is_not_for_the_real_namesake() {
    for (field, value, named) in [
        ("trade_mode", "real", "(demo)"),
        ("server", "Broker-REAL", "1234567 at Broker-DEMO"),
    ] {
        let (mut venue, bridge) = read_on(LOGIN, true);
        venue.halt();
        assert_eq!(
            only(&bridge.take_sent(), "halt")["accounts"][0]["trade_mode"],
            "demo"
        );
        let mut namesake = state(LOGIN, None);
        namesake["account"][field] = json!(value);
        bridge.push(&namesake);
        venue.poll();
        assert!(halts(&bridge).is_empty(), "not asked for there: {field}");
        assert!(note(&venue).contains(named), "{field}: {}", note(&venue));
    }
}

/// The bridge away and the tab closed: what the port kept is all a new venue has.
#[test]
fn a_halt_built_again_stays_on_the_mode_it_was_pressed_on() {
    for (pressed, now, asked) in [
        ("demo", "real", false),
        ("real", "real", true),
        ("", "real", true),
    ] {
        let case = format!("pressed {pressed:?}, now {now}");
        let on = |mode: &str| {
            let mut line = state(LOGIN, None);
            line["account"]["trade_mode"] = json!(mode);
            line
        };
        let (mut first, bridge) = venue();
        bridge.connect("b");
        first.poll();
        hello(&bridge, false);
        bridge.push(&on(pressed));
        first.poll();
        bridge.disconnect();
        first.poll();
        first.halt();
        let (mut venue, bridge) = venue();
        venue.hold_halt(&first.kill_bridge().accounts);
        bridge.connect("b");
        hello(&bridge, false);
        bridge.push(&on(now));
        venue.poll();
        assert_eq!(!halts(&bridge).is_empty(), asked, "{case}");
    }
}
