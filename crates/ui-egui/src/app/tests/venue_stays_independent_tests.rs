//! What the day counts and where an exit ends when the trader looks away.
//! Here because only this crate may link the real venue and the paper account.

#[path = "../../../../broker-mt5/tests/support/exchange.rs"]
pub(super) mod exchange;

use exchange::{Answer, Exchange, MAGIC, OTHER, SYMBOL};
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::Side;
use quantick_paper::PaperAccount;
use quantick_paper::two_charts::Charts;
use quantick_trading::OrderIntent;
use rust_decimal::Decimal;

use crate::scratch::ScratchDir;

pub(super) const WIN: u64 = 1;
const WDO: u64 = 2;

pub(super) struct Day {
    pub(super) charts: Charts,
    pub(super) exchange: Exchange,
    _dir: ScratchDir,
}

impl Day {
    /// REAL armed on WIN, long 2; the other chart shows WDO, long `other`.
    pub(super) fn long(other: i64) -> Self {
        let mut day = Self::of(2, other, false);
        assert!(day.at(WIN).position_summary().is_some());
        day
    }

    /// The same, or armed on another login, flat, this one never read.
    fn of(net: i64, other: i64, other_login: bool) -> Self {
        let dir = ScratchDir::new("venue-stays-independent");
        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: SYMBOL.to_owned(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "t".to_owned(),
        };
        let venue = Box::new(Mt5Venue::new(config, Box::new(link)));
        bridge.connect("bridge-1");
        let mut exchange = Exchange::new(bridge, net, "real");
        exchange.other_login = other_login;
        exchange.other_net = other;
        let charts = Charts::new(dir.path(), &[SYMBOL, OTHER], venue);
        let mut day = Self {
            charts,
            exchange,
            _dir: dir,
        };
        day.charts.frame();
        day.pump(2);
        assert!(day.charts.arm_real());
        day.pump(1);
        day.charts.print(WIN, 10_000);
        day.charts.print(WDO, 5_000);
        day
    }

    pub(super) fn at(&mut self, key: u64) -> &mut PaperAccount {
        self.charts.tabs.accounts.get_mut(&key).expect("a tab")
    }

    fn pump(&mut self, times: usize) {
        for _ in 0..times {
            self.exchange.now = self.charts.now_ms;
            self.exchange.accept();
            self.exchange.state();
            self.charts.frame();
        }
    }

    fn show(&mut self, key: u64) {
        self.charts.tabs.active = key;
        self.charts.frame();
        self.pump(3);
    }

    fn is(&self, points: i64, when: &str) {
        assert_eq!(self.charts.day(), Some(Decimal::from(points)), "{when}");
    }
}

/// That chart sends nothing meanwhile, and looking back and forth adds nothing.
#[test]
fn a_loss_behind_the_other_chart_counts_once_and_no_order_leaves_it() {
    let mut day = Day::long(0);
    day.show(WDO);
    let _ = (day.at(WDO)).try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    day.pump(2);
    assert!(day.exchange.log.is_empty(), "{:?}", day.exchange.log);
    assert!(day.at(WDO).is_flat(), "nor to the simulator");
    day.exchange.price = 9_700;
    day.exchange.stop();
    day.pump(4);
    for key in [WDO, WIN, WDO, WIN] {
        day.is(-600, "once");
        day.show(key);
    }
}

/// WDO has a position of its own, so the venue goes there in the middle of
/// WIN's exit: WIN's tab stays, and its loss is counted without going back.
#[test]
fn an_exit_left_half_way_keeps_its_tab_and_reaches_the_day_by_itself() {
    let mut day = Day::long(1);
    let _ = day.at(WIN).flatten();
    day.exchange.accept();
    day.show(WDO);
    assert!(day.at(WDO).position_summary().is_some(), "WDO is served");
    assert!(day.at(WIN).leave_block().is_some());
    let _ = (day.at(WDO)).try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    assert!(day.exchange.bridge.take_sent().is_empty(), "entries wait");
    day.exchange.price = 9_000;
    day.exchange.fill_all();
    day.pump(4);
    day.is(-2_000, "read by itself");
    assert!(day.at(WDO).position_summary().is_some(), "and back on WDO");
    assert_eq!(day.at(WIN).leave_block(), None);
    day.show(WIN);
    day.is(-2_000, "once");
}

/// The close of an account whose deals are not read yet times out and fills:
/// the lock counts the loss at the first read, before an entry can go out.
#[test]
fn a_loss_closed_without_a_clear_answer_before_the_first_read_reaches_the_lock() {
    for leaves in [false, true] {
        let mut day = Day::of(2, 0, true);
        day.exchange.names = true;
        day.exchange.other_login = false;
        // The bridge is asked for the deals again and does not answer yet.
        for _ in 0..4 {
            day.exchange.state();
            day.charts.frame();
        }
        assert!(day.charts.arm_real(), "the change of account disarmed");
        assert!(day.at(WIN).position_summary().is_some(), "shown, not read");
        day.exchange.answers.push_back(Answer::Timeout(Some(0)));
        let _ = day.at(WIN).flatten();
        if leaves {
            day.exchange.other_login = true;
            day.exchange.state();
            day.charts.frame();
            day.exchange.other_login = false;
        } else {
            day.exchange.accept_at_most(2);
        }
        day.exchange.accept();
        day.exchange.price = 9_000;
        // Sent and filled between two states.
        day.exchange.mute = true;
        day.exchange.state();
        day.exchange.mute = false;
        day.exchange.fill_all();
        let (made, log) = (day.exchange.realised, &day.exchange.log);
        assert_eq!(made, Decimal::from(-2_000), "{leaves}: {log:?}");
        day.pump(4);
        day.is(-2_000, "counted");
        day.charts.print(WIN, 9_000);
        // Looking at another account left REAL disarmed: armed again, it locks.
        assert!(!leaves || day.charts.arm_real());
        let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
        let entered = day.at(WIN).try_place_intent(entry);
        assert!(entered.is_err(), "locked, {leaves}");
        day.pump(4);
        day.is(-2_000, "once");
    }
}
