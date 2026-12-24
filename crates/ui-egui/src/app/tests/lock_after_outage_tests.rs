//! The trading lock after a long outage, on the real venue: its close still goes there, once.

use quantick_paper::route::Route;

use super::venue_stays_independent_tests::exchange::Answer;
use super::venue_stays_independent_tests::{Day, WIN};

const OPENED: i64 = 10_000;
/// Two contracts 550 points down: past the limit of 1000 and the 100 over it.
const PAST_THE_LIMIT: i64 = 9_450;

impl Day {
    /// Long 2 on REAL, then 40 s without a link at `price`; the route gives up after 30.
    fn after_an_outage(price: i64) -> Self {
        let mut day = Self::long(0);
        day.exchange.bridge.disconnect();
        for _ in 0..40 {
            day.second(false);
            day.charts.print(WIN, price);
        }
        assert_eq!(day.charts.desk.route().route(), Route::Sim, "disarmed");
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

    /// The one close fills and the venue is let go; the simulator never had any of it.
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

/// The bridge that cannot read the account sends nothing: the lock asks again.
#[test]
fn a_limit_crossed_in_a_long_outage_or_after_it_closes_once_when_a_state_is_read() {
    for (price, late, unread) in [
        (OPENED, 1, 0),
        (PAST_THE_LIMIT, 0, 3),
        (PAST_THE_LIMIT, 3, 1),
    ] {
        let mut day = Day::after_an_outage(price);
        let said = day.at(WIN).take_lock_close().is_some();
        assert_eq!(said, price == PAST_THE_LIMIT);
        for _ in 0..late {
            day.second(false);
            day.charts.print(WIN, price);
            assert_eq!(day.closes(), 0, "nothing is read yet");
        }
        day.second(true);
        day.charts.print(WIN, PAST_THE_LIMIT);
        for _ in 0..unread {
            day.exchange.answers.push_back(Answer::Unread);
            assert_eq!(day.closes(), 0, "refused");
            day.second(true);
            day.second(true);
        }
        day.fill_the_one_close();
    }
}

/// Another login gets nothing, and the first one its close, halted or not.
#[test]
fn a_close_due_on_one_login_waits_while_another_is_in() {
    for (at_once, halted) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut day = Day::after_an_outage(PAST_THE_LIMIT);
        let _ = halted.then(|| day.charts.desk.kill(&mut day.charts.tabs, true));
        day.exchange.other_login = true;
        for state in [at_once, true, true, true] {
            day.second(state);
            day.charts.print(WIN, PAST_THE_LIMIT);
        }
        assert_eq!(day.closes(), 0, "{:?}", day.exchange.log);
        let other = day.at(WIN).take_lock_close().expect("said");
        assert!(other.message.contains("still goes out once"), "{other:?}");
        day.exchange.bridge.disconnect();
        day.second(false);
        day.exchange.other_login = false;
        day.exchange.bridge.connect("bridge-1");
        day.second(at_once);
        day.second(true);
        let tried = day.at(WIN).take_lock_close().expect("said too");
        assert_eq!(tried.title, "REAL: the lock tried to close WINZ26");
        day.fill_the_one_close();
    }
}

/// The position went during the outage: the lock sends nothing for it.
#[test]
fn a_position_gone_in_the_outage_is_not_closed_by_the_lock() {
    let mut day = Day::after_an_outage(PAST_THE_LIMIT);
    day.exchange.stop();
    day.second(false);
    for _ in 0..5 {
        day.second(true);
        day.charts.print(WIN, PAST_THE_LIMIT);
    }
    assert_eq!(day.closes(), 0, "{:?}", day.exchange.log);
    assert_eq!(day.exchange.net, 0);
}
