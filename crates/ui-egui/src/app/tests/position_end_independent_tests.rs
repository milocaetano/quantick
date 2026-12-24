//! Reverse, the trading lock's flatten and the way back to Simulated, over
//! the real MetaTrader venue with an order still on its way. Here because
//! only this crate may link both the venue and the paper account.

use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::route::{
    AccountsPort, Actor, BrokerDesk, HOLD_TO_ARM_MS, Leave, Route, RouteRequest, SourceFacts,
};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;

use super::venue_stays_independent_tests::exchange::{Answer, Exchange, MAGIC, SYMBOL};
use crate::scratch::ScratchDir;

const OPENED: i64 = 125_000;
/// Two contracts 550 points down: past the limit of 1000 and the 100 over it.
const PAST_THE_LIMIT: i64 = 124_450;
const LIVE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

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

struct Chart {
    account: PaperAccount,
    desk: BrokerDesk,
    exchange: Exchange,
    now_ms: i64,
    prints: u64,
    _dir: ScratchDir,
}

impl Chart {
    fn long_on_real(net: i64, daily_limit: bool) -> Self {
        let dir = ScratchDir::new("position-end-independent");
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = daily_limit;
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
        let mut exchange = Exchange::new(bridge, net, "real");
        exchange.price = OPENED;
        exchange.average = Decimal::from(OPENED);
        let mut chart = Self {
            account,
            desk,
            exchange,
            now_ms: 0,
            prints: 0,
            _dir: dir,
        };
        chart.frame();
        chart.pump();
        chart.pump();
        let mut port = OneTab(&mut chart.account);
        (chart.desk.hold_start(&port, LIVE, chart.now_ms)).expect("REAL is available");
        chart.now_ms += HOLD_TO_ARM_MS;
        (chart.desk).hold_still(&mut port, LIVE, chart.now_ms);
        chart.pump();
        chart.print(OPENED);
        assert_eq!(chart.account.route_kind(), Route::Real);
        assert_eq!(chart.shown(), net);
        chart
    }

    fn frame(&mut self) {
        self.now_ms += 500;
        self.exchange.now = self.now_ms;
        self.account.tell_broker_time(self.now_ms);
        (self.desk).frame(&mut OneTab(&mut self.account), LIVE, self.now_ms);
    }

    /// The bridge answers what was sent and says its state; a frame reads it.
    fn pump(&mut self) {
        self.exchange.accept();
        self.exchange.state();
        self.frame();
    }

    fn settle(&mut self) {
        for _ in 0..24 {
            self.pump();
            self.exchange.fill_all();
        }
        self.pump();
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

    fn sell(&mut self, intent: OrderIntent) {
        let sent = self.account.try_place_intent(intent);
        assert!(sent.is_ok(), "{sent:?}");
    }

    fn sell_market(&mut self) {
        self.sell(OrderIntent::market(Side::Sell, Decimal::ONE));
    }

    fn leave(&mut self, leave: Leave) {
        let request = RouteRequest::new(Route::Sim, Actor::Trader, Some(leave));
        let left = (self.desk).request(&mut OneTab(&mut self.account), LIVE, request);
        assert_eq!(left, Ok(()));
    }

    fn shown(&self) -> i64 {
        self.account.position_summary().map_or(0, |open| {
            let quantity: i64 = open
                .quantity
                .normalize()
                .to_string()
                .parse()
                .expect("whole");
            if open.side == Side::Buy {
                quantity
            } else {
                -quantity
            }
        })
    }

    fn end(&self) -> (i64, i64) {
        (self.exchange.net, self.shown())
    }
}

#[test]
fn two_reverses_at_the_broker_turn_once() {
    let mut chart = Chart::long_on_real(1, false);
    let _ = chart.account.try_reverse_position(Bracket::none());
    assert!(chart.account.try_reverse_position(Bracket::none()).is_err());
    chart.pump();
    assert!(chart.account.try_reverse_position(Bracket::none()).is_err());
    chart.settle();
    assert_eq!(chart.end(), (-1, -1), "{:?}", chart.exchange.log);
}

/// The first Reverse is answered with a timeout and goes out after the second.
#[test]
#[ignore = "known: fails on #2313, reported"]
fn a_reverse_after_a_timed_out_one_does_not_open_a_larger_position() {
    let mut chart = Chart::long_on_real(1, false);
    let late = Answer::Timeout(Some(1_500));
    chart.exchange.answers.push_back(late);
    let _ = chart.account.try_reverse_position(Bracket::none());
    chart.pump();
    let _ = chart.account.try_reverse_position(Bracket::none());
    chart.settle();
    assert_eq!(chart.end(), (-1, -1), "{:?}", chart.exchange.log);
}

/// A sell limit not answered yet may take the position off before the
/// Reverse sized on it arrives.
#[test]
#[ignore = "known: fails on #2313, reported"]
fn a_reverse_beside_an_unanswered_limit_does_not_open_a_larger_position() {
    let mut chart = Chart::long_on_real(1, false);
    let price = Decimal::from(OPENED + 5);
    chart.sell(OrderIntent::limit(Side::Sell, Decimal::ONE, price));
    let _ = chart.account.try_reverse_position(Bracket::none());
    chart.settle();
    assert_eq!(chart.end(), (-1, -1), "{:?}", chart.exchange.log);
}

/// The lock fires while his sell is on its way, with and without his own
/// Flatten before or after it.
#[test]
fn the_locks_flatten_beside_an_order_on_its_way_ends_flat() {
    for (before, after) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("his flatten before {before}, after {after}");
        let mut chart = Chart::long_on_real(2, true);
        chart.sell_market();
        if before {
            let _ = chart.account.flatten();
        }
        chart.print(PAST_THE_LIMIT);
        chart.frame();
        if after {
            let _ = chart.account.flatten();
        }
        chart.settle();
        let log = chart.exchange.log.join(", ");
        assert_eq!(chart.end(), (0, 0), "{case}: {log}");
        assert_eq!(
            chart.exchange.crossed,
            Vec::<String>::new(),
            "{case}: {log}"
        );
        assert_eq!(log.matches("close -").count(), 1, "{case}: {log}");
        let notice = chart.account.take_lock_close();
        assert!(
            notice.iter().all(|said| said.title.contains("is closed")),
            "{case}: {notice:?}"
        );
    }
}

/// Back to Simulated during the wait, either way: the broker's exit still
/// ends, and nothing of it reaches the simulator.
#[test]
fn back_to_simulated_during_the_wait_ends_flat_at_the_broker() {
    for leave in [Leave::FlattenFirst, Leave::LeaveAtBroker] {
        let mut chart = Chart::long_on_real(3, false);
        chart.sell_market();
        chart.pump();
        if leave == Leave::LeaveAtBroker {
            let _ = chart.account.flatten();
        }
        chart.leave(leave);
        assert_eq!(chart.desk.route().route(), Route::Sim);
        assert_eq!(chart.account.route_kind(), Route::Real, "still in view");
        chart.settle();
        let log = &chart.exchange.log;
        assert_eq!(chart.end(), (0, 0), "{leave:?}: {log:?}");
        assert_eq!(chart.exchange.crossed, Vec::<String>::new(), "{leave:?}");
        assert_eq!(chart.account.route_kind(), Route::Sim, "{leave:?}");
        assert!(chart.account.is_flat(), "{leave:?}");
    }
}

/// Back to Simulated after a sell that timed out: the late one is still told.
#[test]
#[ignore = "known: fails on #2313, reported"]
fn a_timed_out_order_that_goes_out_after_leaving_is_not_left_open_unseen() {
    let mut chart = Chart::long_on_real(1, false);
    let late = Answer::Timeout(Some(4_000));
    chart.exchange.answers.push_back(late);
    chart.sell_market();
    chart.pump();
    chart.leave(Leave::FlattenFirst);
    chart.settle();
    let (net, shown) = chart.end();
    let route = chart.account.route_kind();
    assert_eq!(net, shown, "{route:?}: {:?}", chart.exchange.log);
}
