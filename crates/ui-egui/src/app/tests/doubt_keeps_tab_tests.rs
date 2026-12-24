//! An order with no answer and the tab it was sent from, over the real
//! MetaTrader venue: neither closing the tab nor Simulated loses it, and no
//! other tab enters until the trader acknowledged it.

use quantick_engine::Side;
use quantick_paper::PaperAccount;
use quantick_paper::route::{Actor, Refusal, Route, RouteRequest, SourceFacts};
use quantick_trading::OrderIntent;
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use rust_decimal::Decimal;

use super::venue_stays_independent_tests::{Day, WIN};

const SECOND: u64 = 2;
const ASSET: &str = "WINZ26";

impl Day {
    /// Flat on REAL. A buy sent from WIN's tab never got an answer, and ten
    /// seconds went by with the bridge saying its state.
    fn in_doubt() -> Self {
        let mut day = Self::long(0);
        let _ = day.at(WIN).flatten();
        day.half_seconds(1);
        day.exchange.fill_all();
        day.half_seconds(4);
        assert_eq!(day.at(WIN).leave_block(), None, "flat");
        assert!(day.enters(WIN));
        day.half_seconds(20);
        assert_eq!(day.at(WIN).entry_block(), Some(ORDER_IN_DOUBT));
        day
    }

    fn half_seconds(&mut self, times: usize) {
        for _ in 0..times {
            self.exchange.now = self.charts.now_ms;
            self.exchange.accept();
            self.exchange.state();
            self.charts.frame();
        }
    }

    /// Whether an entry from this tab leaves for the broker, which never
    /// reads it.
    fn enters(&mut self, key: u64) -> bool {
        self.charts.print(key, 10_000);
        let buy = OrderIntent::market(Side::Buy, Decimal::ONE);
        let _ = self.at(key).try_place_intent(buy);
        let sent = self.exchange.bridge.take_sent();
        sent.iter().any(|line| line["type"] == "submit")
    }

    /// The second tab on screen, showing `symbol`.
    fn second_tab_on(&mut self, symbol: &str) {
        let _ = self.at(SECOND).set_symbol(symbol);
        self.charts.tabs.active = SECOND;
        self.half_seconds(4);
    }

    fn acknowledge(&mut self, by: Actor) -> Result<(), Refusal> {
        let charts = &mut self.charts;
        let venue = charts.desk.venue(&charts.tabs).expect("a venue");
        let revision = venue.reconcile().revision;
        (charts.desk).ack(&mut charts.tabs, by, revision, charts.now_ms)
    }
}

#[test]
fn a_tab_with_an_order_in_doubt_stays_until_the_trader_acknowledges_it() {
    let mut day = Day::in_doubt();
    let why = day.at(WIN).leave_block().expect("it does not close");
    assert!(why.starts_with("WINZ26 has an order that may be live"));
    assert!(why.ends_with("or go back to Simulated"), "{why}");

    day.second_tab_on(ASSET);
    assert!(!day.enters(SECOND), "from another tab");
    assert!(
        day.at(SECOND).leave_block().is_some(),
        "the tab that has the venue now stays too"
    );
    assert!(day.acknowledge(Actor::Agent).is_err(), "not an agent's");
    assert!(!day.enters(SECOND));
    assert_eq!(day.acknowledge(Actor::Trader), Ok(()));
    assert_eq!(day.at(SECOND).leave_block(), None);
    assert!(day.enters(SECOND));
}

/// Simulated frees the tab; the desk keeps the venue, and with it the doubt.
#[test]
fn an_order_in_doubt_outlives_its_tab_after_simulated() {
    let mut day = Day::in_doubt();
    let source = SourceFacts {
        broker_enabled: true,
        source_routes: true,
        replay: false,
    };
    let to_sim = RouteRequest::new(Route::Sim, Actor::Trader, None);
    let charts = &mut day.charts;
    assert_eq!(
        charts.desk.request(&mut charts.tabs, source, to_sim),
        Ok(())
    );
    day.half_seconds(1);
    assert_eq!(day.at(WIN).leave_block(), None, "free");
    day.charts.tabs.active = SECOND;
    let closed: Option<PaperAccount> = day.charts.tabs.accounts.remove(&WIN);
    assert!(closed.is_some_and(|tab| tab.broker().is_none()));

    day.second_tab_on(ASSET);
    assert!(day.charts.arm_real(), "armed again");
    day.half_seconds(4);
    assert_eq!(day.at(SECOND).entry_block(), Some(ORDER_IN_DOUBT));
    assert!(!day.enters(SECOND));

    day.second_tab_on("WDOZ26");
    assert_eq!(day.at(SECOND).entry_block(), None, "another asset");
    assert!(day.at(SECOND).leave_block().is_some(), "still known here");
    day.second_tab_on(ASSET);
    assert!(!day.enters(SECOND), "and back");
    assert_eq!(day.acknowledge(Actor::Trader), Ok(()));
    assert!(day.enters(SECOND));
}
