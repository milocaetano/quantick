//! The trading lock after a long broker outage, on the real MetaTrader venue
//! behind the desk that routes it: the route has gone back to Simulated, and
//! the lock's close still goes to the broker, once.

use quantick_paper::route::Route;

use super::venue_stays_independent_tests::{Day, WIN};

const OPENED: i64 = 10_000;
/// Two contracts 550 points down: past the limit of 1000 and the 100 over it.
const PAST_THE_LIMIT: i64 = 9_450;

impl Day {
    /// Long 2 on REAL, then forty seconds without a link at `price`; the route
    /// gives up after thirty.
    fn after_an_outage(price: i64) -> Self {
        let mut day = Self::long(0);
        assert_eq!(day.at(WIN).route_kind(), Route::Real);
        day.exchange.bridge.disconnect();
        for _ in 0..40 {
            day.second(false);
            day.charts.print(WIN, price);
        }
        assert_eq!(day.charts.desk.route().route(), Route::Sim, "disarmed");
        assert!(!day.at(WIN).broker_routed());
        assert_eq!(day.at(WIN).route_kind(), Route::Real, "still in view");
        assert_eq!(day.closes(), 0, "nothing leaves without a link");
        day.exchange.price = PAST_THE_LIMIT;
        day.exchange.bridge.connect("bridge-1");
        day
    }

    /// One frame a second later, after a state arrived or not.
    fn second(&mut self, state: bool) {
        if state {
            self.exchange.state();
        }
        self.charts.frame_after(1_000);
    }

    /// The closes the broker got, answered.
    fn closes(&mut self) -> usize {
        self.exchange.accept();
        let log = self.exchange.log.iter();
        log.filter(|line| line.starts_with("close")).count()
    }

    /// The one close fills and the venue is let go: the simulator under it
    /// never had anything of it.
    fn fill_the_one_close(&mut self) {
        assert_eq!(self.closes(), 1, "to the broker");
        assert_eq!(self.exchange.log, ["close -2"]);
        self.second(true);
        self.exchange.fill_all();
        for _ in 0..5 {
            self.second(true);
            self.charts.print(WIN, PAST_THE_LIMIT);
        }
        assert_eq!(self.closes(), 1, "never a second");
        let win = self.at(WIN);
        assert_eq!(win.route_kind(), Route::Sim, "the venue is let go");
        assert!(win.is_flat(), "nothing was sent to the simulator");
        assert!(win.simulator_trades().is_empty());
    }
}

#[test]
fn a_limit_crossed_after_a_long_outage_closes_once_at_the_broker() {
    let mut day = Day::after_an_outage(OPENED);
    day.second(false);
    day.second(true);
    day.charts.print(WIN, PAST_THE_LIMIT);
    day.fill_the_one_close();
}

/// The first state is read together with the link.
#[test]
fn a_limit_crossed_in_a_long_outage_closes_once_when_the_state_comes_with_the_link() {
    let mut day = Day::after_an_outage(PAST_THE_LIMIT);
    let waits = (day.at(WIN).take_lock_close()).expect("said while it waits");
    assert!(waits.message.contains("nothing was sent"), "{waits:?}");
    day.second(true);
    day.fill_the_one_close();
}

/// The link is read before the first state: the close waits for the state.
#[test]
fn a_limit_crossed_in_a_long_outage_closes_once_when_the_state_comes_after_the_link() {
    let mut day = Day::after_an_outage(PAST_THE_LIMIT);
    for _ in 0..3 {
        day.second(false);
        day.charts.print(WIN, PAST_THE_LIMIT);
        assert_eq!(day.closes(), 0, "nothing is read yet");
    }
    day.second(true);
    day.fill_the_one_close();
}

/// Another login is in when the link is back: it gets nothing, and the close
/// is still there for the first one. So it is with the kill switch pressed on
/// the first one too: it neither sends the close elsewhere nor takes it away.
#[test]
fn a_close_due_on_one_login_waits_while_another_is_in() {
    for (state_with_the_link, halted) in
        [(true, false), (false, false), (true, true), (false, true)]
    {
        let mut day = Day::after_an_outage(PAST_THE_LIMIT);
        if halted {
            let _ = day.charts.desk.kill(&mut day.charts.tabs, true);
        }
        let _ = day.at(WIN).take_lock_close();
        day.exchange.other_login = true;
        day.second(state_with_the_link);
        for _ in 0..5 {
            day.second(true);
            day.charts.print(WIN, PAST_THE_LIMIT);
        }
        assert_eq!(day.closes(), 0, "{:?}", day.exchange.log);
        let other = day.at(WIN).take_lock_close().expect("said");
        assert!(other.message.contains("is not sent"), "{other:?}");
        assert!(other.message.contains("still goes out once"), "{other:?}");
        day.exchange.bridge.disconnect();
        day.second(false);
        day.exchange.other_login = false;
        day.exchange.bridge.connect("bridge-1");
        day.second(state_with_the_link);
        day.second(true);
        let tried = day.at(WIN).take_lock_close().expect("said too");
        assert_eq!(tried.title, "REAL: the lock tried to close WINZ26");
        day.fill_the_one_close();
    }
}
