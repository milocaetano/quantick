//! A drain after the window was away: the broker is told the time and heard
//! before the prints that waited reach the account.

use std::cell::RefCell;
use std::rc::Rc;

use quantick_broker_mt5::fake::{FakeBridge, FakeBridgeHandle, StagedSession};
use quantick_broker_mt5::machine::STALE_AFTER_MS;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_paper::route::{BrokerSession, Route, RoutePress};
use quantick_paper::trading_lock::LockRules;
use quantick_sources::feed_event::FeedEvent;
use quantick_trading::{BrokerConnector, BrokerVenue};

use super::{Desk, test_config};

const MAGIC: u64 = 7_710_001;
const ENTRY: i64 = 10_000;

/// A demo account long 1 at [`ENTRY`], and the bridge's end of it.
#[derive(Default)]
struct Demo(Rc<RefCell<Option<FakeBridgeHandle>>>);

impl BrokerConnector for Demo {
    fn connect(&mut self, symbol: &str) -> Option<Box<dyn BrokerVenue>> {
        let (link, bridge) = FakeBridge::new();
        bridge.stage(&StagedSession {
            symbol,
            magic: MAGIC,
            login: 1,
            company: "Broker Ltd",
            trade_mode: "demo",
            balance: "100000.00",
            currency: "BRL",
            entry: ENTRY.into(),
        });
        *self.0.borrow_mut() = Some(bridge);
        let config = BrokerConfig {
            symbol: symbol.to_owned(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "s1".to_owned(),
        };
        Some(Box::new(Mt5Venue::new(config, Box::new(link))))
    }
}

#[test]
fn a_flatten_the_waiting_prints_order_expires_by_the_time_now() {
    let mut desk = Desk::new();
    let mut config = test_config();
    config.broker.metatrader.enabled = true;
    let connector = Demo::default();
    let bridge = Rc::clone(&connector.0);
    desk.runtime.broker = BrokerSession::new(Box::new(connector), false);
    let link = &mut desk.runtime.active_tab_mut().link;
    link.feed_capabilities.order_routing = true;
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    (desk.runtime.lock.handle).set_rules(rules).expect("rules");

    // Each drain: the time, then what waited for it.
    let start = 1_800_000_000_000;
    let mut drain = |now: i64, prices: &[i64], press: &[RoutePress]| {
        let prints = prices.iter().map(|price| quantick_engine::Trade {
            timestamp_ms: now,
            price: (*price).into(),
            ..quantick_session::tab::test_support::trade(now as u64)
        });
        let batch = FeedEvent::LiveBatch(prints.collect());
        let port = &mut desk.runtime.active_tab_mut().port;
        port.events.push_back(batch);
        crate::metrics::pin_wall_clock(Some(now));
        desk.runtime.drain_tabs(&config);
        for press in press {
            desk.runtime.route(&config).press(*press);
        }
        crate::metrics::pin_wall_clock(None);
    };
    drain(start, &[ENTRY], &[RoutePress::OpenList]);
    drain(start + 100, &[ENTRY], &[RoutePress::Click(Route::Demo)]);
    drain(start + 200, &[ENTRY], &[]);
    let restored = start + 21 * 60_000;
    drain(restored, &[1_000], &[]);

    let sent = bridge.borrow().as_ref().expect("connected").sent();
    let closes: Vec<_> = sent.iter().filter(|line| line["type"] == "close").collect();
    assert_eq!(closes.len(), 1, "{sent:?}");
    assert_eq!(closes[0]["expires_ms"], restored + STALE_AFTER_MS);
}
