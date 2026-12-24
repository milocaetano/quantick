//! Two charts and one broker venue: which one it serves, what the day counts
//! and where an exit ends when the trader looks away. Here because only this
//! crate may link both the venue and the paper account.

#[path = "../../../../broker-mt5/tests/independent/day_loss.rs"]
mod day_loss;
#[path = "../../../../broker-mt5/tests/independent/desk.rs"]
pub(super) mod desk;
#[path = "../../../../broker-mt5/tests/independent/exchange.rs"]
pub(super) mod exchange;

use std::collections::BTreeMap;

use exchange::{Exchange, MAGIC, OTHER, SYMBOL};
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::route::{AccountsPort, BrokerDesk, HOLD_TO_ARM_MS, Route, SourceFacts};
use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;

use crate::scratch::ScratchDir;

const WIN: u64 = 1;
const WDO: u64 = 2;
const LIVE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

struct Tabs {
    active: u64,
    accounts: BTreeMap<u64, PaperAccount>,
}

impl AccountsPort for Tabs {
    fn active_tab(&self) -> u64 {
        self.active
    }
    fn account(&self, key: u64) -> Option<&PaperAccount> {
        self.accounts.get(&key)
    }
    fn account_mut(&mut self, key: u64) -> Option<&mut PaperAccount> {
        self.accounts.get_mut(&key)
    }
    fn tabs(&self) -> Vec<u64> {
        self.accounts.keys().copied().collect()
    }
}

struct Charts {
    tabs: Tabs,
    desk: BrokerDesk,
    exchange: Exchange,
    lock: LockHandle,
    now_ms: i64,
    prints: u64,
    _dir: ScratchDir,
}

impl Charts {
    /// REAL armed on WIN, long `net`; the other chart shows WDO.
    fn long(net: i64, other_net: i64) -> Self {
        let dir = ScratchDir::new("day-across-charts");
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = true;
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
        let mut accounts = BTreeMap::new();
        for (key, symbol) in [(WIN, SYMBOL), (WDO, OTHER)] {
            let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
            let _ = account.set_symbol(symbol);
            account.set_trading_lock(lock.clone());
            accounts.insert(key, account);
        }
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
        exchange.other_net = other_net;
        let mut charts = Self {
            tabs: Tabs {
                active: WIN,
                accounts,
            },
            desk,
            exchange,
            lock,
            now_ms: 0,
            prints: 0,
            _dir: dir,
        };
        charts.frame();
        charts.pump(2);
        (charts.desk.hold_start(&charts.tabs, LIVE, charts.now_ms)).expect("REAL is available");
        charts.now_ms += HOLD_TO_ARM_MS;
        (charts.desk).hold_still(&mut charts.tabs, LIVE, charts.now_ms);
        charts.pump(1);
        charts.print(WIN, 10_000);
        charts.print(WDO, 5_000);
        assert_eq!(charts.tabs.accounts[&WIN].route_kind(), Route::Real);
        assert!(charts.tabs.accounts[&WIN].position_summary().is_some());
        charts
    }

    fn at(&mut self, key: u64) -> &mut PaperAccount {
        self.tabs.accounts.get_mut(&key).expect("a tab")
    }

    fn frame(&mut self) {
        self.now_ms += 500;
        self.exchange.now = self.now_ms;
        for account in self.tabs.accounts.values_mut() {
            account.tell_broker_time(self.now_ms);
        }
        self.desk.frame(&mut self.tabs, LIVE, self.now_ms);
    }

    fn pump(&mut self, times: usize) {
        for _ in 0..times {
            self.exchange.accept();
            self.exchange.state();
            self.frame();
        }
    }

    fn settle(&mut self) {
        for _ in 0..24 {
            self.pump(1);
            self.exchange.fill_all();
        }
        self.pump(1);
    }

    fn show(&mut self, key: u64) {
        self.tabs.active = key;
        self.frame();
        self.pump(3);
    }

    fn print(&mut self, key: u64, price: i64) {
        self.prints += 1;
        let trade = Trade {
            agg_id: self.prints,
            timestamp_ms: self.now_ms,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        self.at(key).on_trade(&trade);
    }

    /// What the day says of REAL, over its assets.
    fn day(&self) -> Decimal {
        (self.lock.report().routes.iter())
            .filter(|row| row.route.eq_ignore_ascii_case("real"))
            .map(|row| {
                (row.result_points.parse::<Decimal>())
                    .unwrap_or_else(|_| panic!("points: {:?}", row.result_points))
            })
            .sum()
    }
}

/// A stop filled behind the other chart counts once, that chart sends
/// nothing meanwhile, and looking back and forth adds nothing.
#[test]
fn a_loss_behind_the_other_chart_counts_once_and_no_order_leaves_it() {
    let mut charts = Charts::long(2, 0);
    charts.show(WDO);
    let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
    let _ = charts.at(WDO).try_place_intent(entry);
    charts.pump(2);
    assert!(charts.exchange.log.is_empty(), "{:?}", charts.exchange.log);
    assert!(charts.at(WDO).is_flat(), "nor to the simulator");
    charts.exchange.price = 9_700;
    charts.exchange.stop();
    charts.pump(4);
    assert_eq!(charts.day(), Decimal::from(-600));
    for key in [WIN, WDO, WIN] {
        charts.show(key);
        assert_eq!(charts.day(), Decimal::from(-600), "once, on tab {key}");
    }
}

/// The other asset has something of its own, so the venue goes there in the
/// middle of an exit: the exit's loss still reaches the day.
#[test]
fn an_exit_left_half_way_for_an_asset_with_its_own_position_is_counted_on_return() {
    let mut charts = Charts::long(2, 1);
    charts.exchange.price = 9_700;
    let _ = charts.at(WIN).flatten();
    charts.exchange.accept();
    charts.show(WDO);
    assert!(charts.at(WDO).position_summary().is_some(), "WDO is served");
    charts.exchange.fill_all();
    charts.pump(3);
    charts.show(WIN);
    charts.settle();
    assert_eq!(charts.exchange.net, 0, "{:?}", charts.exchange.log);
    assert_eq!(charts.day(), Decimal::from(-600));
}

/// The same, and the trader tries to close the WIN tab before going back: its
/// loss would be read by nobody.
#[test]
fn a_tab_whose_exit_the_venue_left_half_way_may_not_close() {
    let mut charts = Charts::long(2, 1);
    let _ = charts.at(WIN).flatten();
    charts.exchange.accept();
    charts.show(WDO);
    assert!(charts.at(WDO).position_summary().is_some(), "WDO is served");
    assert!(charts.at(WIN).leave_block().is_some());
}

/// While WIN has a loss the day does not know, WDO takes no new entry that
/// the day limit would refuse.
#[test]
fn the_day_limit_holds_on_the_other_chart_for_a_loss_not_read_yet() {
    let mut charts = Charts::long(2, 1);
    let _ = charts.at(WIN).flatten();
    charts.exchange.accept();
    charts.show(WDO);
    charts.exchange.price = 9_000;
    charts.exchange.fill_all();
    charts.pump(4);
    let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
    let sent = charts.at(WDO).try_place_intent(entry);
    assert_eq!(charts.day(), Decimal::from(-2_000), "sent anyway: {sent:?}");
}

/// Looking at another asset during the wait: the venue stays, the exit ends,
/// and its loss counts once.
#[test]
fn an_exit_waiting_behind_another_asset_ends_flat_and_counts_once() {
    let mut charts = Charts::long(3, 0);
    let sell = OrderIntent::market(Side::Sell, Decimal::ONE);
    assert!(charts.at(WIN).try_place_intent(sell).is_ok());
    charts.exchange.accept();
    let _ = charts.at(WIN).flatten();
    charts.show(WDO);
    charts.exchange.price = 9_700;
    charts.settle();
    assert_eq!(charts.exchange.net, 0, "{:?}", charts.exchange.log);
    assert_eq!(charts.exchange.crossed, Vec::<String>::new());
    assert_eq!(charts.day(), Decimal::from(-900));
    charts.show(WIN);
    assert!(charts.at(WIN).is_flat());
    assert_eq!(charts.day(), Decimal::from(-900));
}

/// The venue goes to an asset with its own position during the wait: the exit
/// is given up aloud, and a press on the way back ends flat.
#[test]
fn a_venue_that_moves_during_the_wait_says_the_exit_is_gone() {
    let mut charts = Charts::long(1, 1);
    let sell = OrderIntent::market(Side::Sell, Decimal::from(2));
    assert!(charts.at(WIN).try_place_intent(sell).is_ok());
    charts.exchange.accept();
    let _ = charts.at(WIN).flatten();
    let _ = (charts.at(WIN).take_toast(), charts.at(WDO).take_toast());
    charts.tabs.active = WDO;
    let mut said = Vec::new();
    for _ in 0..4 {
        charts.pump(1);
        said.extend(charts.at(WIN).take_toast());
        said.extend(charts.at(WDO).take_toast());
    }
    assert!(charts.at(WDO).position_summary().is_some(), "WDO is served");
    let dropped = quantick_trading::VenueNotice::ExitDropped.to_string();
    assert!(
        said.iter().any(|toast| toast.contains(&dropped)),
        "{said:?}"
    );
    charts.exchange.fill_all();
    charts.show(WIN);
    let _ = charts.at(WIN).flatten();
    charts.settle();
    assert_eq!(charts.exchange.net, 0, "{:?}", charts.exchange.log);
}

/// An order in doubt on WIN, then WDO and back: WDO takes entries meanwhile,
/// WIN does not until the doubt ends, and what went out behind is found.
#[test]
fn a_doubt_on_win_waits_on_win_and_not_on_wdo() {
    use exchange::{Answer, Comments};
    let mut wrong = Vec::new();
    for goes_out in [None, Some(200), Some(3_000)] {
        for comments in [Comments::Kept, Comments::NoField] {
            let case = format!("{goes_out:?}, {comments:?}");
            let mut charts = Charts::long(1, 1);
            charts.exchange.comments = comments;
            let answer = Answer::Code(10012, goes_out);
            charts.exchange.answers.push_back(answer);
            let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
            let _ = charts.at(WIN).try_place_intent(entry);
            charts.pump(1);
            let blocked = charts.at(WIN).entry_block();
            charts.show(WDO);
            let there = charts.at(WDO).entry_block();
            for _ in 0..12 {
                charts.pump(1);
                charts.exchange.fill_all();
            }
            charts.show(WIN);
            charts.pump(6);
            let back = charts.at(WIN).entry_block();
            let ended = goes_out.is_some() && comments == Comments::Kept;
            if blocked.is_none() || there.is_some() || back.is_none() != ended {
                wrong.push(format!(
                    "{case}: on WIN {blocked:?}, on WDO {there:?}, back {back:?}, {:?}",
                    charts.exchange.log
                ));
            }
            let shown =
                (charts.at(WIN).position_summary()).map_or(Decimal::ZERO, |open| open.quantity);
            if shown != Decimal::from(charts.exchange.net) {
                wrong.push(format!(
                    "{case}: shown {shown}, held {}",
                    charts.exchange.net
                ));
            }
            let _ = charts.at(WIN).flatten();
            charts.settle();
            if charts.exchange.net != 0 {
                wrong.push(format!("{case}: ends {}", charts.exchange.net));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
