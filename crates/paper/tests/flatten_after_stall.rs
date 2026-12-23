//! The trading lock's flatten over the MetaTrader venue and a fake bridge,
//! after the app was away: it carries an expiry of the time it is sent, one
//! the bridge did not carry out is sent again, and no position ever has two
//! live closes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle};
use quantick_broker_mt5::machine::STALE_AFTER_MS;
use quantick_broker_mt5::machine::closes::{DOUBT_MS, RETRY_AFTER_MS};
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{
    ClockTime, LockHandle, LockMode, LockRules, TradingLock, Verdict,
};
use quantick_trading::VenueNotice;
use rust_decimal::Decimal;
use serde_json::{Value, json};

quantick_test_support::scratch!();

const MAGIC: u64 = 7_710_001;
const POSITION: u64 = 77;
const MINUTE: i64 = 60_000;
/// Any wall clock: the tests never read one.
const START: i64 = 1_800_000_000_000;

/// What the frame does with a routed account: the time and the broker's
/// lines first, the prints after.
struct Desk {
    account: PaperAccount,
    bridge: FakeBridgeHandle,
    lock: LockHandle,
    now: i64,
    prints: u64,
    /// Every close that reached the bridge.
    closes: Vec<Value>,
    _dir: ScratchDir,
}

fn state(open: bool) -> Value {
    let position = json!({
        "ticket": POSITION, "side": "buy", "volume": "1", "price_open": "10000",
        "sl": null, "tp": null, "magic": MAGIC, "time_msc": 0,
    });
    json!({
        "type": "state", "symbol": "WINZ26",
        "account": {
            "login": 1, "server": "Broker-DEMO", "company": "Broker Ltd", "trade_mode": "demo",
            "margin_mode": "exchange", "balance": "1000.00", "currency": "BRL",
        },
        "positions": if open { vec![position] } else { vec![] },
        "orders": [], "deals": [], "closed_orders": [],
    })
}

fn refused(close: &Value, error: &str) -> Value {
    json!({"type": "reply", "id": close["id"], "retcode": null, "error": error})
}

fn accepted(close: &Value, order: u64) -> Value {
    json!({
        "type": "reply", "id": close["id"], "retcode": 10009, "comment": "Request executed",
        "order": order, "deal": 0, "volume": "1", "price": "8900",
    })
}

impl Desk {
    /// Long 1 at 10000 on a demo account, the lock at a daily loss of 1000
    /// with its overshoot of 100, the last print at 10000.
    fn new(name: &str) -> Self {
        let dir = ScratchDir::new(name);
        let mut rules = LockRules {
            mode: LockMode::Refuse,
            ..LockRules::default()
        };
        rules.daily_loss.enabled = true;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(
            START,
            CivilDate::from_ymd(2026, 12, 24),
            ClockTime::hm(9, 0),
        );
        let mut account = PaperAccount::with_trades_dir(dir.join("paper"));
        account.set_symbol("WINZ26");
        account.set_trading_lock(lock.clone());
        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: "WINZ26".into(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "s1".into(),
        };
        account.attach_broker(Box::new(Mt5Venue::new(config, Box::new(link))));
        bridge.connect("bridge-1");
        bridge.push(&state(true));
        let mut desk = Self {
            account,
            bridge,
            lock,
            now: START,
            prints: 0,
            closes: Vec::new(),
            _dir: dir,
        };
        desk.frame(&[10_000]);
        assert!(desk.account.position_summary().is_some(), "long");
        desk
    }

    fn frame(&mut self, prices: &[i64]) -> Vec<VenueNotice> {
        let notices = self.account.poll_broker(self.now);
        for price in prices {
            self.prints += 1;
            self.account.on_trade(&Trade {
                agg_id: self.prints,
                timestamp_ms: self.now,
                price: Decimal::from(*price),
                quantity: Decimal::ONE,
                side: Side::Buy,
            });
        }
        let sent = self.bridge.take_sent();
        self.closes
            .extend(sent.into_iter().filter(|line| line["type"] == "close"));
        notices
    }

    /// `ms` later the bridge says `line`, then a frame with the price still
    /// past the limit.
    fn later(&mut self, ms: i64, line: &Value) {
        self.now += ms;
        self.bridge.push(line);
        self.frame(&[8_900]);
    }

    fn expires(&self) -> i64 {
        self.closes.last().expect("a close")["expires_ms"]
            .as_i64()
            .expect("stamped")
    }

    /// The day passes the limit: one close is out.
    fn fire(&mut self) {
        self.later(100, &state(true));
        assert_eq!(self.closes.len(), 1, "one close: {:?}", self.closes);
    }
}

#[test]
fn a_flatten_after_twenty_minutes_away_expires_by_the_time_it_is_sent() {
    let mut desk = Desk::new("flatten-away");
    // Away: the bridge's states and the prints wait, nothing reads them.
    for _ in 0..3 {
        desk.bridge.push(&state(true));
    }
    desk.now += 21 * MINUTE;
    desk.frame(&[9_500, 9_000, 8_900, 8_800, 8_700]);
    assert_eq!(desk.closes.len(), 1, "one close for the whole backlog");
    assert_eq!(desk.expires(), desk.now + STALE_AFTER_MS);
}

#[test]
fn a_restore_that_finds_the_position_closed_sends_nothing() {
    let mut desk = Desk::new("flatten-restore-flat");
    desk.now += 21 * MINUTE;
    desk.bridge.push(&state(true));
    desk.bridge.push(&state(false));
    desk.frame(&[8_900, 8_800]);
    assert!(desk.closes.is_empty(), "{:?}", desk.closes);
}

#[test]
fn a_refused_flatten_is_sent_again_with_a_new_id_and_expiry() {
    for why in ["expired 3 ms ago: not executed", "Market closed"] {
        let mut desk = Desk::new("flatten-refused");
        desk.fire();
        let first = desk.closes[0].clone();
        // While it is on its way, neither states nor prints send another.
        for _ in 0..5 {
            desk.later(500, &state(true));
        }
        assert_eq!(desk.closes.len(), 1, "{why}: pending");
        desk.later(10, &refused(&first, why));
        assert_eq!(desk.closes.len(), 1, "{why}: the position is unread");
        desk.later(10, &state(true));
        assert_eq!(desk.closes.len(), 1, "{why}: too soon");
        desk.later(RETRY_AFTER_MS, &state(true));
        assert_eq!(desk.closes.len(), 2, "{why}: sent again");
        assert_ne!(desk.closes[1]["id"], first["id"]);
        assert_eq!(desk.expires(), desk.now + STALE_AFTER_MS);
        // The second works: nothing follows it.
        let second = desk.closes[1].clone();
        desk.later(10, &accepted(&second, 900));
        desk.later(10, &state(false));
        for _ in 0..5 {
            desk.later(RETRY_AFTER_MS, &state(false));
        }
        assert_eq!(desk.closes.len(), 2, "{why}: flat");
    }
}

#[test]
fn an_accepted_flatten_is_never_followed_by_another_while_it_fills() {
    let mut desk = Desk::new("flatten-accepted");
    desk.fire();
    let close = desk.closes[0].clone();
    desk.later(10, &accepted(&close, 900));
    for _ in 0..20 {
        desk.later(RETRY_AFTER_MS, &state(true));
    }
    assert_eq!(desk.closes.len(), 1);
}

#[test]
fn a_flatten_with_no_answer_waits_until_it_can_no_longer_work() {
    let mut desk = Desk::new("flatten-doubt");
    desk.fire();
    // The bridge hangs: the link is declared lost and the close given up on.
    desk.now += STALE_AFTER_MS;
    let notices = desk.frame(&[8_900]);
    assert!(notices.contains(&VenueNotice::LinkLost), "{notices:?}");
    let given_up = desk.now;
    while desk.now < given_up + DOUBT_MS - 2_000 {
        desk.later(2_000, &state(true));
        assert_eq!(desk.closes.len(), 1, "it may still have worked");
    }
    for _ in 0..5 {
        desk.later(2_000, &state(true));
    }
    assert_eq!(desk.closes.len(), 2, "expired long since, still open");
}

#[test]
fn the_late_answer_to_a_flatten_given_up_on_decides_it() {
    for worked in [true, false] {
        let mut desk = Desk::new("flatten-late-answer");
        desk.fire();
        let close = desk.closes[0].clone();
        for _ in 0..2 {
            desk.now += STALE_AFTER_MS;
            desk.frame(&[8_900]);
        }
        let answer = if worked {
            accepted(&close, 900)
        } else {
            refused(&close, "expired 9 ms ago: not executed")
        };
        desk.later(10, &answer);
        for _ in 0..4 {
            desk.later(RETRY_AFTER_MS, &state(true));
        }
        let expected = if worked { 1 } else { 2 };
        assert_eq!(desk.closes.len(), expected, "worked: {worked}");
    }
}

#[test]
fn an_answer_that_says_nothing_of_the_outcome_is_not_a_refusal() {
    for told in [
        json!({"code": "order.no_answer"}),
        json!({"unknown": true}),
        json!({"retcode": 10012}),
        json!({"retcode": 10009, "order": 0}),
    ] {
        let mut desk = Desk::new("flatten-no-result");
        desk.fire();
        let mut answer = refused(&desk.closes[0], "no word of the order");
        for (key, value) in told.as_object().unwrap() {
            answer[key] = value.clone();
        }
        desk.later(10, &answer);
        for _ in 0..3 {
            desk.later(RETRY_AFTER_MS, &state(true));
        }
        assert_eq!(desk.closes.len(), 1, "{told}: it may have gone out");
    }
}

#[test]
fn a_manual_close_on_its_way_is_not_joined_by_the_flatten() {
    let mut desk = Desk::new("flatten-manual");
    let _ = desk.account.close_position();
    desk.fire();
    let manual = desk.closes[0].clone();
    desk.later(RETRY_AFTER_MS, &state(true));
    assert_eq!(desk.closes.len(), 1);
    desk.later(10, &refused(&manual, "Requote"));
    desk.later(RETRY_AFTER_MS, &state(true));
    desk.later(10, &state(true));
    assert_eq!(
        desk.closes.len(),
        2,
        "the manual one failed: the lock's goes"
    );
}

#[test]
fn the_day_stays_locked_while_the_close_is_pending_and_after_a_refusal() {
    let mut desk = Desk::new("flatten-locked");
    desk.fire();
    let locked = |desk: &Desk| matches!(desk.account.lock_standing(), Verdict::Refuse(_));
    assert!(locked(&desk), "pending");
    let close = desk.closes[0].clone();
    desk.later(10, &refused(&close, "Market closed"));
    // A better price does not unlock it either.
    desk.bridge.push(&state(true));
    desk.frame(&[10_500]);
    assert!(locked(&desk), "refused");
    assert!(desk.lock.report().routes[0].auto_flattened.is_some());
}
