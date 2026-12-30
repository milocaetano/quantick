//! The trader's account in front of the plugin venue: a stop dragged on the chart is
//! judged by the trading lock before anything reaches the plugin.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use quantick_broker_plugin::{
    ExecEvent, ExecLink, ExecSymbols, MappedSymbol, PluginVenue, PluginVenueConfig,
};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::account::Leg;
use quantick_paper::desk::gesture::{Gesture, PaperDrag};
use quantick_paper::kept_day::ClockTime;
use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
use quantick_sources::plugin::{HostToPluginMsg, PluginExecution, PluginToHostMsg};
use quantick_trading::BracketTarget;
use rust_decimal::Decimal;
use serde_json::{Value, json};

mod scratch {
    quantick_test_support::scratch!();
}

const SYMBOL: &str = "WINZ26";

#[derive(Default)]
struct Wire {
    sent: Vec<HostToPluginMsg>,
    heard: Vec<ExecEvent>,
}

struct WireLink(Arc<Mutex<Wire>>);

impl ExecLink for WireLink {
    fn send(&mut self, _session: u64, message: HostToPluginMsg) {
        self.0.lock().unwrap().sent.push(message);
    }

    fn poll(&mut self, out: &mut Vec<ExecEvent>) {
        out.append(&mut self.0.lock().unwrap().heard);
    }
}

fn say(wire: &Mutex<Wire>, line: Value) {
    let message: PluginToHostMsg = serde_json::from_value(line).expect("a protocol message");
    let mut wire = wire.lock().unwrap();
    wire.heard.push(ExecEvent::Message(Box::new(message)));
}

/// The stops asked for so far.
fn amended(wire: &Mutex<Wire>) -> Vec<Decimal> {
    let sent = &wire.lock().unwrap().sent;
    let stop = |message: &HostToPluginMsg| match message {
        HostToPluginMsg::OrderAmend { stop_price, .. } => *stop_price,
        _ => None,
    };
    sent.iter().filter_map(stop).collect()
}

/// Where the chart draws the stop, and whether it says that it is not confirmed.
fn drawn(account: &PaperAccount) -> (Decimal, bool) {
    let line = PaperDrag::Leg {
        owner: BracketTarget::Position,
        leg: Leg::StopLoss,
    };
    let held = account.venue().position().expect("open").stop_loss;
    let shown = Gesture::default().shown_level(line, held, account);
    shown.map(|shown| (shown.level, shown.changing)).unwrap()
}

/// Long 1 at 168000 with its stop at 167900 on a demo account, under a lock that takes
/// no stop farther than 150 points.
fn long_with_a_stop(dir: &scratch::ScratchDir) -> (PaperAccount, Arc<Mutex<Wire>>) {
    let wire = Arc::new(Mutex::new(Wire::default()));
    let mapped = MappedSymbol {
        symbol: SYMBOL.to_owned(),
        until_ms: None,
    };
    let config = PluginVenueConfig {
        run: "k7f2".to_owned(),
        symbols: ExecSymbols::from([(SYMBOL.to_owned(), mapped)]),
        treat_as_real: false,
        allow_real_account: false,
        max_price_gap_percent: None,
    };
    let link = Box::new(WireLink(Arc::clone(&wire)));

    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::from(150);
    rules.auto_flatten.enabled = false;
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol(SYMBOL);
    account.set_trading_lock(lock);
    account.attach_broker(Box::new(PluginVenue::new(config, SYMBOL, link)));
    account.tell_broker_time(1_000);
    account.seed(&Trade {
        agg_id: 1,
        timestamp_ms: 1_000,
        price: Decimal::from(168_000),
        quantity: Decimal::ONE,
        side: Side::Buy,
    });

    let execution: PluginExecution = serde_json::from_value(json!({
        "version": 1, "venue": "Example Broker", "stops": "market",
        "linked_exits": true, "flatten_cancels": "own"
    }))
    .expect("an execution object");
    let hello = ExecEvent::Connected {
        session: 1,
        execution,
    };
    wire.lock().unwrap().heard.push(hello);
    say(&wire, json!({"type": "exec_link", "up": true}));
    say(
        &wire,
        json!({
            "type": "exec_account", "login": 100_200, "server": "example-demo",
            "company": "Example Broker", "trade_mode": "demo", "margin_mode": "netting",
            "currency": "BRL"
        }),
    );
    account.poll_broker(1_000);
    let request = (wire.lock().unwrap().sent.iter())
        .find_map(|message| match message {
            HostToPluginMsg::ExecSnapshotRequest { request, .. } => Some(*request),
            _ => None,
        })
        .expect("a snapshot is asked for");
    say(
        &wire,
        json!({
            "type": "exec_snapshot", "request": request, "symbol": SYMBOL, "complete": true,
            "position": {"symbol": SYMBOL, "net": "1", "avg_price": "168000", "inferred": false},
            "orders": [{
                "id": "a1b2-1", "own": true, "symbol": SYMBOL, "side": "sell", "kind": "stop",
                "role": "stop", "status": "working", "quantity": "1", "filled": "0",
                "stop_price": "167900", "triggered": false
            }]
        }),
    );
    account.poll_broker(1_001);
    let stop = account.venue().position().expect("open").stop_loss;
    assert_eq!(stop, Some(Decimal::from(167_900)));
    account.take_notice();
    (account, wire)
}

#[test]
fn a_stop_dragged_past_the_locks_distance_never_reaches_the_plugin() {
    let dir = scratch::ScratchDir::new("plugin-lock");
    let (mut account, wire) = long_with_a_stop(&dir);
    let mut drag = |to: i64| {
        let to = Some(Decimal::from(to));
        account.amend_leg(BracketTarget::Position, Leg::StopLoss, to);
        (account.take_notice()).map_or_else(String::new, |notice| notice.words)
    };
    let toast = drag(167_800);
    assert!(toast.contains("over your limit of 150 pts"), "{toast}");
    assert!(amended(&wire).is_empty());
    drag(167_950);
    assert_eq!(amended(&wire), [Decimal::from(167_950)]);
}

#[test]
fn a_dropped_stop_stays_where_it_was_dropped_until_the_broker_answers() {
    let dir = scratch::ScratchDir::new("plugin-dropped");
    let (mut account, wire) = long_with_a_stop(&dir);
    let at = |price: i64| Decimal::from(price);
    let drag = |account: &mut PaperAccount, to: i64| {
        account.amend_leg(BracketTarget::Position, Leg::StopLoss, Some(at(to)));
    };
    drag(&mut account, 167_800);
    assert_eq!(drawn(&account), (at(167_900), false), "the lock refused it");

    drag(&mut account, 167_950);
    assert_eq!(drawn(&account), (at(167_950), true));
    let held = account.venue().position().expect("open").stop_loss;
    assert_eq!(held, Some(at(167_900)), "the broker's own is what counts");
    let answer = |ok: bool| {
        let sent = &wire.lock().unwrap().sent;
        let request = sent.iter().rev().find_map(|message| match message {
            HostToPluginMsg::OrderAmend { request, .. } => Some(*request),
            _ => None,
        });
        json!({"type": "request_result", "request": request, "ok": ok})
    };
    let refused = answer(false);
    say(&wire, refused);
    account.poll_broker(1_002);
    assert_eq!(drawn(&account), (at(167_900), false), "refused");

    drag(&mut account, 167_950);
    let taken = answer(true);
    say(&wire, taken);
    account.poll_broker(1_003);
    assert_eq!(
        drawn(&account),
        (at(167_950), true),
        "accepted, not reported"
    );
    say(
        &wire,
        json!({
            "type": "order_report", "id": "a1b2-1", "own": true, "symbol": SYMBOL,
            "side": "sell", "kind": "stop", "role": "stop", "status": "working",
            "quantity": "1", "filled": "0", "stop_price": "167950", "triggered": false
        }),
    );
    account.poll_broker(1_004);
    assert_eq!(drawn(&account), (at(167_950), false), "confirmed");
}
