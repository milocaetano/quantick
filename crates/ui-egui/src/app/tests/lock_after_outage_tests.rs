//! The trading lock after a long broker outage, on the real MetaTrader venue
//! behind the desk that routes it: the route has gone back to Simulated, and
//! the lock's close still goes to the broker, once. Here because only this
//! crate may link both the venue and the paper account.

use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle};
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::route::{AccountsPort, BrokerDesk, HOLD_TO_ARM_MS, Route, SourceFacts};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_test_support::ScratchDir;
use rust_decimal::Decimal;
use serde_json::{Value, json};

const SYMBOL: &str = "WINZ26";
const MAGIC: u64 = 7_710_001;
const OPENED: i64 = 125_000;
/// Two contracts 550 points down: past the limit of 1000 and the 100 over it.
const PAST_THE_LIMIT: i64 = 124_450;
const LIVE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

/// The one tab, and the bridge its venue talks to.
struct Chart {
    account: PaperAccount,
    desk: BrokerDesk,
    bridge: FakeBridgeHandle,
    now_ms: i64,
    prints: u64,
    _dir: ScratchDir,
}

struct OneTab<'a>(&'a mut PaperAccount);

impl AccountsPort for OneTab<'_> {
    fn active_tab(&self) -> u64 {
        1
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        (key == 1).then_some(&*self.0)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        (key == 1).then_some(&mut *self.0)
    }
    fn tabs(&self) -> Vec<u64> {
        vec![1]
    }
}

/// A state of the REAL account: long `held`, and the orders that ended.
fn state(held: i64, ended: &[u64]) -> Value {
    let mut positions = Vec::new();
    if held > 0 {
        positions.push(json!({
            "ticket": 77, "side": "buy", "volume": held.to_string(),
            "price_open": OPENED.to_string(), "sl": null, "tp": null,
            "magic": MAGIC, "time_msc": 0,
        }));
    }
    let ended: Vec<_> = (ended.iter())
        .map(|ticket| json!({"ticket": ticket, "state": "filled"}))
        .collect();
    json!({
        "type": "state", "symbol": SYMBOL,
        "account": {
            "login": 1_234_567, "server": "Broker-REAL", "company": "Broker Ltd",
            "trade_mode": "real", "margin_mode": "exchange",
            "balance": "100000.00", "currency": "BRL",
        },
        "positions": positions, "orders": [], "deals": [], "closed_orders": ended,
    })
}

impl Chart {
    /// Long 2 on REAL, armed, under a daily limit.
    fn long_on_real() -> Self {
        let dir = ScratchDir::new("lock-after-outage");
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = true;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
        let _ = account.set_symbol(SYMBOL);
        account.set_trading_lock(lock);

        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: SYMBOL.to_owned(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "t".to_owned(),
        };
        let mut desk = BrokerDesk::new();
        desk.install(Box::new(Mt5Venue::new(config, Box::new(link))));
        bridge.connect("bridge-1");
        let mut chart = Self {
            account,
            desk,
            bridge,
            now_ms: 0,
            prints: 0,
            _dir: dir,
        };
        chart.frame(Some(state(2, &[])));
        let mut port = OneTab(&mut chart.account);
        (chart.desk.hold_start(&port, LIVE, chart.now_ms)).expect("REAL is available");
        chart.now_ms += HOLD_TO_ARM_MS;
        (chart.desk).hold_still(&mut port, LIVE, chart.now_ms);
        chart.frame(Some(state(2, &[])));
        chart.print(OPENED);
        assert_eq!(chart.account.route_kind(), Route::Real);
        assert!(chart.account.position_summary().is_some(), "long 2");
        chart
    }

    /// One frame a second later, after `line` arrived.
    fn frame(&mut self, line: Option<Value>) {
        self.now_ms += 1_000;
        if let Some(line) = line {
            self.bridge.push(&line);
        }
        self.account.tell_broker_time(self.now_ms);
        (self.desk).frame(&mut OneTab(&mut self.account), LIVE, self.now_ms);
    }

    fn print(&mut self, price: i64) {
        self.prints += 1;
        self.account.on_trade(&Trade {
            agg_id: self.prints,
            timestamp_ms: self.now_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        });
    }

    /// Forty seconds without a link; the route gives up after thirty.
    fn lose_the_link(&mut self, price: i64) {
        self.bridge.disconnect();
        for _ in 0..40 {
            self.frame(None);
            self.print(price);
        }
        assert_eq!(self.desk.route().route(), Route::Sim, "disarmed");
        assert!(!self.account.broker_routed());
        assert_eq!(self.account.route_kind(), Route::Real, "still in view");
        assert!(self.closes().is_empty(), "nothing leaves without a link");
    }

    fn closes(&self) -> Vec<Value> {
        let mut sent = self.bridge.sent();
        sent.retain(|line| line["type"] == "close");
        sent
    }

    /// The one close fills and the venue is let go: the simulator under it
    /// never had anything of it.
    fn fill_the_one_close(&mut self) {
        let sent = self.closes();
        assert_eq!(sent.len(), 1, "one close, to the broker: {sent:?}");
        assert_eq!(sent[0]["volume"], "2");
        self.bridge.push(&json!({
            "type": "reply", "id": sent[0]["id"], "retcode": 10009,
            "comment": "Request executed", "order": 900, "deal": 0,
            "volume": "0", "price": "0", "cached": false,
        }));
        self.frame(Some(state(2, &[])));
        for _ in 0..5 {
            self.frame(Some(state(0, &[900])));
            self.print(PAST_THE_LIMIT);
        }
        assert_eq!(self.closes().len(), 1, "never a second");
        assert_eq!(self.account.route_kind(), Route::Sim, "the venue is let go");
        assert!(self.account.is_flat(), "nothing was sent to the simulator");
        assert!(self.account.session_trades().is_empty());
    }
}

#[test]
fn a_limit_crossed_after_a_long_outage_closes_once_at_the_broker() {
    let mut chart = Chart::long_on_real();
    chart.lose_the_link(OPENED);
    chart.bridge.connect("bridge-1");
    chart.frame(None);
    chart.frame(Some(state(2, &[])));
    chart.print(PAST_THE_LIMIT);
    chart.fill_the_one_close();
}

/// The first state is read together with the link.
#[test]
fn a_limit_crossed_in_a_long_outage_closes_once_when_the_state_comes_with_the_link() {
    let mut chart = Chart::long_on_real();
    chart.lose_the_link(PAST_THE_LIMIT);
    let waits = chart
        .account
        .take_lock_close()
        .expect("said while it waits");
    assert!(waits.message.contains("nothing was sent"), "{waits:?}");
    chart.bridge.connect("bridge-1");
    chart.frame(Some(state(2, &[])));
    chart.fill_the_one_close();
}

/// The link is read before the first state: the lock's one attempt is blocked
/// in between, nothing is sent, and the popup says to close by hand.
#[test]
fn a_limit_crossed_in_a_long_outage_is_said_when_the_state_comes_after_the_link() {
    let mut chart = Chart::long_on_real();
    chart.lose_the_link(PAST_THE_LIMIT);
    let _ = chart.account.take_lock_close();
    chart.bridge.connect("bridge-1");
    chart.frame(None);
    let _ = chart.account.take_lock_close();
    for _ in 0..3 {
        chart.frame(Some(state(2, &[])));
        chart.print(PAST_THE_LIMIT);
    }
    assert!(chart.closes().is_empty(), "the attempt was spent");
    let open = chart.account.take_lock_close().expect("said");
    assert_eq!(open.title, "REAL: WINZ26 is still open");
    assert!(open.message.contains("close it by hand"), "{open:?}");
}
