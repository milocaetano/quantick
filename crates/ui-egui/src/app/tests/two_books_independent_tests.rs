//! Two charts, each with something of its own at the broker, and the venue
//! that reads one at a time: exits pressed while it is away, results read
//! late, and the day limit over both. Here because only this crate may link
//! both the venue and the paper account.

#[path = "../../../../broker-mt5/tests/independent/random_runner.rs"]
mod random;
#[path = "../../../../broker-mt5/tests/independent/two_books.rs"]
mod two_books;

use proptest::prelude::*;
use quantick_broker_mt5::fake::FakeBridge;
use quantick_broker_mt5::{BrokerConfig, Mt5Venue};
use quantick_engine::Side;
use quantick_paper::PaperAccount;
use quantick_paper::route::{Actor, Leave, Route, RouteRequest, SourceFacts};
use quantick_paper::two_charts::Charts;
use quantick_trading::{Bracket, OrderIntent, VenueEvent};
use rust_decimal::Decimal;
use two_books::{MAGIC, TwoBooks};

use crate::scratch::ScratchDir;

const W: &str = "WINZ26";
const D: &str = "WDOZ26";
const WIN: u64 = 1;
const WDO: u64 = 2;

struct Two {
    charts: Charts,
    broker: TwoBooks,
    /// Every sentence shown to the trader.
    told: Vec<String>,
    _dir: ScratchDir,
}

impl Two {
    /// REAL armed on WIN, long `win` at 10000; WDO's chart, long `wdo` at 5000.
    fn long(win: i64, wdo: i64) -> Self {
        Self::on(&[W, D], win, wdo)
    }

    /// The same with these assets on the two charts.
    fn on(symbols: &[&str], win: i64, wdo: i64) -> Self {
        let dir = ScratchDir::new("two-books-independent");
        let (link, bridge) = FakeBridge::new();
        let config = BrokerConfig {
            symbol: W.to_owned(),
            magic: MAGIC,
            deviation_points: 10,
            session_tag: "t".to_owned(),
        };
        let venue = Box::new(Mt5Venue::new(config, Box::new(link)));
        bridge.connect("bridge-1");
        let mut two = Self {
            charts: Charts::new(dir.path(), symbols, venue),
            broker: TwoBooks::new(bridge, &[(W, win, 10_000), (D, wdo, 5_000)]),
            told: Vec::new(),
            _dir: dir,
        };
        two.steps(5);
        assert!(two.charts.arm_real());
        two.steps(2);
        two.prints();
        assert_eq!(two.held_by(), WIN);
        two
    }

    fn at(&mut self, key: u64) -> &mut PaperAccount {
        self.charts.tabs.accounts.get_mut(&key).expect("a tab")
    }

    /// The tab whose account shows the broker; 0 for none.
    fn held_by(&self) -> u64 {
        let mut accounts = self.charts.tabs.accounts.iter();
        accounts
            .find(|(_, account)| account.broker_shown())
            .map_or(0, |(key, _)| *key)
    }

    fn frame(&mut self) {
        self.charts.frame_after(100);
        self.broker.now = self.charts.now_ms;
        self.told.extend(self.charts.desk.take_toast());
        for account in self.charts.tabs.accounts.values_mut() {
            self.told.extend(account.take_toast());
            if let Some(notice) = account.take_lock_close() {
                self.told
                    .push(format!("{}: {}", notice.title, notice.message));
            }
        }
    }

    /// A tenth of a second: the bridge answers, says its state, a frame reads.
    fn step(&mut self) {
        self.broker.accept();
        self.broker.state();
        self.frame();
    }

    fn steps(&mut self, times: usize) {
        for _ in 0..times {
            self.step();
        }
    }

    fn show(&mut self, key: u64) {
        self.charts.tabs.active = key;
        self.frame();
    }

    /// Both tapes print the price their asset has.
    fn prints(&mut self) {
        for (key, symbol) in [(WIN, W), (WDO, D)] {
            let price = self.broker.at(symbol).price;
            self.charts.print(key, price);
        }
    }

    fn settle(&mut self) {
        for _ in 0..20 {
            self.steps(5);
            self.broker.fill_all();
        }
        self.steps(5);
    }

    fn made(&self) -> Decimal {
        self.broker.books.values().map(|book| book.realised).sum()
    }

    /// The day has every close once, after both charts were looked at.
    fn exact(&mut self) -> Result<(), String> {
        self.settle();
        for key in [WIN, WDO, WIN, WDO] {
            self.show(key);
            self.steps(55);
        }
        let (day, made) = (self.charts.day(), self.made());
        if day.is_some_and(|day| (day - made).abs() < Decimal::ONE) {
            return Ok(());
        }
        Err(format!(
            "made {made}, the day says {day:?}: {}",
            self.broker.did()
        ))
    }
}

/// `(WIN, WDO)`, with WIN's close at the exchange and WDO just looked at: the
/// venue is still on WIN.
fn away(win: i64, wdo: i64) -> Two {
    let mut two = Two::long(win, wdo);
    let _ = two.at(WIN).flatten();
    two.broker.accept();
    two.show(WDO);
    assert_eq!(two.held_by(), WIN, "the close is unread");
    two.told.clear();
    two
}

fn refused(events: &[VenueEvent]) -> bool {
    (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)))
}

// --- the second the venue stays ------------------------------------------------

#[test]
fn the_venue_stays_for_a_second_at_most() {
    for bridge_says_nothing in [false, true] {
        let mut two = away(2, 1);
        two.broker.deaf = bridge_says_nothing;
        let mut frames = 1;
        while two.held_by() == WIN && frames < 60 {
            two.step();
            frames += 1;
        }
        random::log(&format!(
            "STAYED {frames}00 ms, bridge silent {bridge_says_nothing}"
        ));
        assert!(frames <= 12, "{frames} frames, {bridge_says_nothing}");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Flatten,
    Close,
    Reverse,
}

fn press(account: &mut PaperAccount, press: Press) -> bool {
    match press {
        Press::Flatten => refused(&account.flatten()),
        Press::Close => refused(&account.close_position()),
        Press::Reverse => match account.try_reverse_position(Bracket::none()) {
            Ok(events) => refused(&events),
            Err(_) => true,
        },
    }
}

/// Pressed at every moment of that second: it reaches the broker or it is
/// said, in the answer and on the chart, and one more press goes out.
/// `visiting`: not the second after his look, but a visit back to WIN.
fn pressed_while_away(kind: Press, visiting: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    for steps in 0..14 {
        let mut two = if visiting {
            silent_visit(2)
        } else {
            away(2, 2)
        };
        two.steps(steps);
        two.broker.deaf = false;
        let venue_away = two.held_by() == WIN;
        two.told.clear();
        let answered = press(two.at(WDO), kind);
        two.frame();
        let shown = !two.told.is_empty();
        two.steps(3);
        let went_out = two.broker.did().contains("WDOZ26");
        if !went_out && !(answered && shown) {
            wrong.push(format!(
                "after {steps}00 ms, away {venue_away}: refused {answered}, shown {shown}, {}",
                two.broker.did()
            ));
        }
        // A Reverse opens: it waits for WIN's result, and says so.
        if !went_out && kind != Press::Reverse {
            two.steps(12);
            let _ = press(two.at(WDO), kind);
            two.steps(2);
            if !two.broker.did().contains("WDOZ26") {
                wrong.push(format!("after {steps}00 ms, again: {}", two.broker.did()));
            }
        }
        two.settle();
        let end = two.broker.at(D).net;
        let ends_well = end == 0 || (kind == Press::Reverse && end.abs() == 2);
        if !ends_well {
            wrong.push(format!(
                "after {steps}00 ms: ends {end}, {}",
                two.broker.did()
            ));
        }
    }
    wrong
}

#[test]
fn a_flatten_while_the_venue_is_away_is_never_lost() {
    let mut wrong = pressed_while_away(Press::Flatten, false);
    wrong.push("in a visit:".to_owned());
    wrong.extend(pressed_while_away(Press::Flatten, true));
    assert!(wrong.len() == 1, "\n{}", wrong.join("\n"));
}

#[test]
fn a_close_while_the_venue_is_away_is_never_lost() {
    let mut wrong = pressed_while_away(Press::Close, false);
    wrong.push("in a visit:".to_owned());
    wrong.extend(pressed_while_away(Press::Close, true));
    assert!(wrong.len() == 1, "\n{}", wrong.join("\n"));
}

#[test]
fn a_reverse_while_the_venue_is_away_is_never_lost() {
    let mut wrong = pressed_while_away(Press::Reverse, false);
    wrong.push("in a visit:".to_owned());
    wrong.extend(pressed_while_away(Press::Reverse, true));
    assert!(wrong.len() == 1, "\n{}", wrong.join("\n"));
}

/// A resting order on WDO and Cancel all in that second: done, or said.
#[test]
fn cancel_all_while_the_venue_is_away_is_never_silent() {
    let mut wrong = Vec::new();
    for steps in [0, 3, 6, 9, 13] {
        // His limit on WDO, placed before.
        let mut two = with_a_limit_on_wdo();
        let _ = two.at(WIN).flatten();
        two.broker.accept();
        two.show(WDO);
        two.told.clear();
        two.steps(steps);
        let venue_away = two.held_by() == WIN;
        two.told.clear();
        let events = two.at(WDO).cancel_all_orders();
        two.frame();
        let said = refused(&events) || !two.told.is_empty();
        two.steps(3);
        let left = two.broker.resting(D);
        if left > 0 && !said {
            wrong.push(format!(
                "after {steps}00 ms, away {venue_away}: {left} still rests, said nothing"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

fn with_a_limit_on_wdo() -> Two {
    let mut two = Two::long(2, 1);
    two.show(WDO);
    two.steps(15);
    assert_eq!(two.held_by(), WDO);
    two.prints();
    let limit = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(4_900));
    let sent = two.at(WDO).try_place_intent(limit);
    assert!(sent.is_ok(), "{sent:?}");
    two.steps(3);
    assert_eq!(two.broker.resting(D), 1, "{}", two.broker.did());
    two.show(WIN);
    two.steps(15);
    assert_eq!(two.held_by(), WIN);
    two
}

/// An entry in that second goes nowhere, and says so.
#[test]
fn an_entry_while_the_venue_is_away_is_refused_aloud() {
    let mut wrong = Vec::new();
    for wdo in [0, 1] {
        for steps in 0..14 {
            let mut two = away(2, wdo);
            two.steps(steps);
            let venue_away = two.held_by() == WIN;
            let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
            let sent = two.at(WDO).try_place_intent(entry);
            let said = match &sent {
                Ok(events) => refused(events),
                Err(_) => true,
            };
            two.steps(3);
            let went_out = two.broker.did().contains("submit");
            if went_out || !said {
                wrong.push(format!(
                    "WDO {wdo}, after {steps}00 ms, away {venue_away}: said {said}, {}",
                    two.broker.did()
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

// --- the visits back -------------------------------------------------------------

/// The venue on WDO and WIN's close still at the exchange.
fn moved(win: i64, wdo: i64) -> Two {
    let mut two = away(win, wdo);
    two.steps(15);
    assert_eq!(two.held_by(), WDO, "{}", two.broker.did());
    two
}

/// Until the venue is on `key`; how many tenths of a second it took.
fn until(two: &mut Two, key: u64, most: usize) -> Option<usize> {
    for took in 0..most {
        if two.held_by() == key {
            return Some(took);
        }
        two.step();
    }
    None
}

/// The venue back on WIN for its result, and a bridge that says nothing, so
/// that the visit lasts.
fn silent_visit(wdo: i64) -> Two {
    let mut two = moved(1, wdo);
    // WIN loses 600: alone it does not pass the limit of 1000.
    two.broker.at(W).price = 9_400;
    two.broker.fill(W, 9);
    assert!(until(&mut two, WIN, 80).is_some(), "never went back");
    two.broker.deaf = true;
    two
}

/// How long a visit lasts when the bridge says nothing, and when it is over.
#[test]
fn a_visit_is_a_second_at_most() {
    let mut two = silent_visit(1);
    let stayed = until(&mut two, WDO, 60);
    random::log(&format!(
        "SILENT VISIT stayed {stayed:?} tenths of a second"
    ));
    assert!(stayed.is_some_and(|stay| stay <= 11), "{stayed:?}");
    two.broker.deaf = false;
    assert_eq!(two.exact(), Ok(()));
}

#[test]
fn a_close_filled_in_parts_is_counted_over_several_visits() {
    let mut two = moved(3, 1);
    let mut visits = Vec::new();
    for price in [9_900, 9_800, 9_700] {
        two.broker.at(W).price = price;
        two.broker.fill(W, 1);
        let came = until(&mut two, WIN, 80);
        let stayed = until(&mut two, WDO, 80);
        visits.push(format!("came after {came:?}, stayed {stayed:?}"));
        assert!(came.is_some(), "{visits:?}: never went back");
        assert!(stayed.is_some_and(|stay| stay <= 12), "{visits:?}");
        assert_eq!(two.charts.day(), Some(two.made()), "{visits:?}");
    }
    random::log(&format!("VISITS in tenths of a second: {visits:?}"));
    assert_eq!(two.made(), Decimal::from(-600));
    assert_eq!(two.exact(), Ok(()));
}

/// WIN's close is refused, or dropped at the exchange, with the venue away or
/// just before it left: WIN stays open, that is said, and it can be closed.
#[test]
fn a_close_that_fails_while_the_venue_is_away_is_said_and_can_be_pressed_again() {
    let mut wrong = Vec::new();
    for case in ["refused", "dropped", "dropped half filled"] {
        let mut two = Two::long(2, 1);
        two.told.clear();
        if case == "refused" {
            two.broker.refuse_closes = 1;
            let _ = two.at(WIN).flatten();
            two.show(WDO);
            two.steps(15);
        } else {
            let _ = two.at(WIN).flatten();
            two.broker.accept();
            two.show(WDO);
            two.steps(15);
            if case == "dropped half filled" {
                two.broker.at(W).price = 9_900;
                two.broker.fill(W, 1);
            }
            two.broker.drop_oldest(W);
            two.steps(80);
        }
        let away = !two.told.is_empty();
        let told = std::mem::take(&mut two.told);
        two.show(WIN);
        two.steps(15);
        let back = !two.told.is_empty();
        random::log(&format!(
            "FAILED CLOSE, {case}: said while away {away} {told:?}, on return {back} {:?}",
            two.told
        ));
        if !(away || back) {
            wrong.push(format!("{case}: never said"));
        }
        if two.at(WIN).position_summary().is_none() {
            wrong.push(format!("{case}: WIN not shown open"));
        }
        let _ = two.at(WIN).flatten();
        two.settle();
        if two.broker.at(W).net != 0 {
            wrong.push(format!("{case}: {}", two.broker.did()));
        }
        wrong.extend(two.exact().err().map(|why| format!("{case}: {why}")));
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn a_reconnect_during_a_visit_loses_no_result() {
    let mut wrong = Vec::new();
    for same in [true, false] {
        for seconds_down in [0, 2, 10] {
            for into_the_visit in [0, 1, 2] {
                let mut two = moved(2, 1);
                two.broker.at(W).price = 9_700;
                two.broker.fill(W, 9);
                // The bridge answers nothing of the visit before it breaks.
                for _ in 0..80 {
                    if two.held_by() == WIN {
                        break;
                    }
                    two.step();
                }
                let case = format!("same {same}, {seconds_down} s, {into_the_visit}");
                if two.held_by() != WIN {
                    wrong.push(format!("{case}: never went back"));
                    continue;
                }
                two.steps(into_the_visit);
                two.broker.bridge.disconnect();
                for _ in 0..=seconds_down * 10 {
                    two.frame();
                }
                two.broker.reconnect(same);
                two.steps(100);
                // Known: a deal still missing waits until its chart is shown.
                // Until then nothing new may be opened.
                if two.charts.day() != Some(Decimal::from(-600)) {
                    let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
                    let sent = two.at(WDO).try_place_intent(entry);
                    two.steps(2);
                    let out = two.broker.did().contains("submit");
                    let stays = two.at(WIN).leave_block();
                    random::log(&format!(
                        "RECONNECT {case}: not counted after 10 s; an entry: {sent:?}; tab: {stays:?}"
                    ));
                    if out || stays.is_none() {
                        wrong.push(format!("{case}: entry out {out}, tab {stays:?}"));
                    }
                }
                wrong.extend(two.exact().err().map(|why| format!("{case}: {why}")));
                if two.held_by() != WDO {
                    wrong.push(format!("{case}: not back on WDO"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// A stop on WDO, whole or in part, while the venue is on WIN: its loss
/// counts, and what is left of WDO is closed once the day is past its limit.
#[test]
fn a_stop_on_wdo_during_a_visit_counts_and_the_day_limit_still_flattens() {
    let mut wrong = Vec::new();
    for into_the_visit in 0..8 {
        for wdo in [2, 1] {
            let case = format!("{into_the_visit}00 ms into the visit, WDO {wdo}");
            let mut two = silent_visit(wdo);
            two.steps(into_the_visit);
            assert_eq!(two.held_by(), WIN, "{case}: during the visit");
            // WDO loses 700 on one contract, and shows 700 on the other.
            two.broker.at(D).price = 4_300;
            two.broker.stop(D, 1);
            two.prints();
            two.steps(1);
            two.broker.deaf = false;
            for _ in 0..80 {
                two.step();
                two.prints();
            }
            let day = two.charts.day();
            if day != Some(Decimal::from(-1_300)) {
                wrong.push(format!("{case}: the day says {day:?}"));
            }
            let closes = two.broker.did().matches("WDOZ26 close").count();
            if closes != usize::from(wdo == 2) {
                let (told, did) = (&two.told, two.broker.did());
                wrong.push(format!("{case}: {closes} closes, told {told:?}, {did}"));
            }
            wrong.extend(two.exact().err().map(|why| format!("{case}: {why}")));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The price alone takes WDO past the limit while the venue is on WIN, with
/// WDO's tape printing all along: the lock's one close is not spent on a
/// moment when nothing can go out.
#[test]
fn a_limit_crossed_by_price_during_a_visit_still_flattens() {
    let mut wrong = Vec::new();
    for into_the_visit in 0..8 {
        for silent_for in [1, 3, 12] {
            let mut two = silent_visit(2);
            two.steps(into_the_visit);
            two.broker.at(D).price = 4_400;
            for _ in 0..silent_for {
                two.prints();
                two.step();
            }
            two.broker.deaf = false;
            for _ in 0..80 {
                two.prints();
                two.step();
            }
            let closes = two.broker.did().matches("WDOZ26 close").count();
            if closes != 1 {
                let (told, day) = (&two.told, two.charts.day());
                wrong.push(format!(
                    "{into_the_visit}00 ms in, silent {silent_for}: {closes} closes, day {day:?}, told {told:?}"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// Only looked at: a stop on an asset with a position from before the app
/// started, whose chart was not shown yet in this run.
#[test]
fn a_stop_on_an_asset_not_shown_yet_is_only_looked_at() {
    let mut two = Two::long(1, 1);
    two.broker.at(D).price = 4_000;
    two.broker.stop(D, 1);
    let end = two.exact();
    random::log(&format!(
        "LOOKED AT a stop never shown: {end:?}, told {:?}",
        two.told
    ));
}

// --- the day limit and a result read late ------------------------------------------

/// WIN loses more than the day allows with the venue on WDO. An entry on WDO
/// pressed at any moment, before and after that is read, is refused.
#[test]
fn an_entry_after_a_late_result_passed_the_day_limit_is_refused() {
    let mut wrong = Vec::new();
    for steps in 0..90 {
        let mut two = moved(2, 1);
        two.broker.at(W).price = 9_000;
        two.broker.fill(W, 9);
        two.steps(steps);
        let day = two.charts.day();
        let entry = OrderIntent::market(Side::Buy, Decimal::ONE);
        let sent = two.at(WDO).try_place_intent(entry);
        let said = match &sent {
            Ok(events) => refused(events),
            Err(_) => true,
        };
        two.steps(2);
        if two.broker.did().contains("submit") || !said {
            wrong.push(format!(
                "after {steps}00 ms, the day at {day:?}: {sent:?}, {}",
                two.broker.did()
            ));
        }
        if steps == 0 || steps == 89 {
            random::log(&format!("ENTRY after {steps}00 ms, day {day:?}: {sent:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

// --- anything, in any order ----------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Step {
    Show(u64),
    Order(i64),
    Flatten,
    Close,
    Reverse,
    Wait(usize),
    Fill(bool, i64),
    Drop(bool),
    Stop(bool, i64),
    Price(bool, i64),
    RefuseClose,
    Reconnect(bool, usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        5 => prop::sample::select(vec![WIN, WDO]).prop_map(Step::Show),
        2 => prop::sample::select(vec![-2_i64, -1, 1, 2]).prop_map(Step::Order),
        3 => Just(Step::Flatten),
        1 => Just(Step::Close),
        1 => Just(Step::Reverse),
        6 => prop::sample::select(vec![1_usize, 2, 4, 9, 12, 30, 60]).prop_map(Step::Wait),
        4 => (any::<bool>(), 1_i64..=3).prop_map(|(win, most)| Step::Fill(win, most)),
        1 => any::<bool>().prop_map(Step::Drop),
        2 => (any::<bool>(), 1_i64..=3).prop_map(|(win, most)| Step::Stop(win, most)),
        2 => (any::<bool>(), -3_i64..=3).prop_map(|(win, by)| Step::Price(win, by * 20)),
        1 => Just(Step::RefuseClose),
        1 => (any::<bool>(), 0_usize..30).prop_map(|(same, down)| Step::Reconnect(same, down)),
    ]
}

fn run((win, wdo): (i64, i64), steps: &[Step]) -> Result<(), String> {
    let mut two = Two::long(win, wdo);
    // Its deals from before the first look are history.
    two.show(WDO);
    two.steps(15);
    two.show(WIN);
    two.steps(15);
    for step in steps {
        let active = two.charts.tabs.active;
        let asset = |win: bool| if win { W } else { D };
        match *step {
            Step::Show(key) => two.show(key),
            Step::Order(signed) => {
                let side = if signed > 0 { Side::Buy } else { Side::Sell };
                let intent = OrderIntent::market(side, Decimal::from(signed.abs()));
                let _ = two.at(active).try_place_intent(intent);
            }
            Step::Flatten | Step::Close => {
                let account = two.at(active);
                let kind = if matches!(step, Step::Flatten) {
                    Press::Flatten
                } else {
                    Press::Close
                };
                let _ = press(account, kind);
            }
            Step::Reverse => {
                let _ = press(two.at(active), Press::Reverse);
            }
            Step::Wait(times) => two.steps(times),
            Step::Fill(win, most) => two.broker.fill(asset(win), most),
            Step::Drop(win) => two.broker.drop_oldest(asset(win)),
            Step::Stop(win, most) => two.broker.stop(asset(win), most),
            Step::Price(win, by) => {
                two.broker.at(asset(win)).price += by;
                two.prints();
            }
            Step::RefuseClose => two.broker.refuse_closes = 1,
            Step::Reconnect(same, down) => {
                two.broker.bridge.disconnect();
                for _ in 0..=down {
                    two.frame();
                }
                two.broker.reconnect(same);
                two.steps(1);
            }
        }
    }
    two.exact()
}

/// Whatever is looked at, closed, stopped or cut off, the day has every close
/// of both assets once.
#[test]
fn whatever_two_charts_do_the_day_is_exact() {
    let one = prop::sample::select(vec![-2_i64, -1, 1, 2]);
    let start = (one.clone(), prop_oneof![one, Just(0_i64)]);
    let sessions = (start, prop::collection::vec(step(), 1..14));
    random::try_all("two charts", 4, 1_000, &sessions, |(start, steps)| {
        run(*start, steps)
    });
}

/// One order at market from the chart under `key`: whether it went out.
fn enters(two: &mut Two, key: u64) -> bool {
    let before = two.broker.log.len();
    let intent = OrderIntent::market(Side::Buy, Decimal::ONE);
    let _ = two.at(key).try_place_intent(intent);
    two.steps(2);
    (two.broker.log[before..].iter()).any(|line| line.contains(" submit "))
}

/// An order on WIN is in doubt and a tab closes: the one that holds the
/// broker, with WIN or with another asset. It may not close in silence, or
/// what is in doubt is still known on the other tab.
#[test]
fn closing_a_tab_never_forgets_an_order_in_doubt() {
    let mut wrong = Vec::new();
    for (symbols, closes, other) in [([W, W], WIN, WDO), ([W, D], WIN, WDO), ([W, D], WDO, WIN)] {
        let case = format!("{symbols:?}, tab {closes} closes");
        let mut two = Two::on(&symbols, 0, 0);
        two.broker.unclear_entries = 1;
        assert!(!enters(&mut two, WIN));
        assert!(two.at(WIN).entry_block().is_some(), "{case}: in doubt");
        two.show(closes);
        for _ in 0..100 {
            two.step();
            if two.held_by() == closes {
                break;
            }
        }
        two.steps(5);
        let mut free_at = None;
        for tenth in 0..150 {
            if two.at(closes).leave_block().is_none() {
                free_at = Some(tenth * 100);
                break;
            }
            two.step();
        }
        let held = two.held_by();
        let Some(free_at) = free_at else {
            random::log(&format!("CLOSING {case}: refused for 15 s"));
            continue;
        };
        two.charts.tabs.accounts.remove(&closes);
        two.show(other);
        // The venue went with the tab: the app builds another.
        if !two.charts.desk.has_venue() {
            let (link, bridge) = FakeBridge::new();
            let config = BrokerConfig {
                symbol: W.to_owned(),
                magic: MAGIC,
                deviation_points: 10,
                session_tag: "u".to_owned(),
            };
            let venue = Mt5Venue::new(config, Box::new(link));
            two.charts.desk.install(Box::new(venue));
            two.broker.replace_bridge(bridge);
        }
        // The question is about WIN: the chart left shows it.
        let _ = two.at(other).set_symbol(W);
        two.steps(20);
        let armed = two.charts.arm_real();
        two.steps(20);
        two.charts.print(other, 10_000);
        let block = two.at(other).entry_block();
        let entered = enters(&mut two, other);
        random::log(&format!(
            "CLOSING {case}: free after {free_at} ms, broker held by {held}, armed again {armed}, then {block:?}, an entry goes out {entered}, told {:?}",
            two.told
        ));
        if entered {
            wrong.push(format!(
                "{case}: closed in silence, and the next entry went out"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// The source of both charts, as the harness has it.
const SOURCE: SourceFacts = SourceFacts {
    broker_enabled: true,
    source_routes: true,
    replay: false,
};

impl Two {
    fn go_simulated(&mut self, leave: Option<Leave>) -> bool {
        let ask = RouteRequest::new(Route::Sim, Actor::Trader, leave);
        let desk = &mut self.charts.desk;
        let taken = desk.request(&mut self.charts.tabs, SOURCE, ask).is_ok();
        self.frame();
        taken && !self.charts.desk.route().route().is_broker()
    }

    fn ack(&mut self) -> bool {
        let shown = self.charts.desk.venue(&self.charts.tabs);
        let Some(revision) = shown.map(|venue| venue.reconcile().revision) else {
            return false;
        };
        let now = self.charts.now_ms;
        let desk = &mut self.charts.desk;
        let taken = desk.ack(&mut self.charts.tabs, Actor::Trader, revision, now);
        self.frame();
        taken.is_ok()
    }

    fn held(&mut self, key: u64) -> bool {
        self.at(key).leave_block().is_some()
    }

    /// Show `key` until the venue is there, two seconds at most.
    fn look_at(&mut self, key: u64) {
        self.show(key);
        self.steps(20);
    }

    /// An order from the chart shown gets no clear answer.
    fn doubt(&mut self, key: u64) {
        self.broker.unclear_entries = 1;
        assert!(!enters(self, key));
        assert!(self.at(key).entry_block().is_some(), "in doubt");
    }
}

/// Over the real venue: Simulated frees the tab, the tab closes, and the next
/// one to arm finds the order still in doubt on that asset and no other.
#[test]
fn a_doubt_outlives_simulated_and_its_tab() {
    for symbols in [[W, W], [W, D]] {
        for at_once in [true, false] {
            let case = format!("{symbols:?}, Simulated at once {at_once}");
            let mut two = Two::on(&symbols, 0, 0);
            two.doubt(WIN);
            assert!(two.held(WIN), "{case}");
            if at_once {
                // The order may still go out: how to leave is asked first.
                assert!(!two.go_simulated(None), "{case}: asked how to leave");
                assert!(two.go_simulated(Some(Leave::LeaveAtBroker)), "{case}");
            } else {
                two.steps(70);
                assert!(two.held(WIN), "{case}: still held");
                assert!(two.go_simulated(None), "{case}: Simulated");
            }
            two.steps(70);
            assert!(!two.held(WIN), "{case}: free after Simulated");
            two.charts.tabs.accounts.remove(&WIN);
            two.show(WDO);
            two.steps(100);
            assert!(two.charts.arm_real(), "{case}: REAL again");
            two.steps(20);
            two.prints();
            let same = symbols[1] == W;
            assert_eq!(enters(&mut two, WDO), !same, "{case}: an entry");
            if same {
                assert!(two.ack(), "{case}");
                two.steps(3);
                assert!(enters(&mut two, WDO), "{case}: acknowledged");
            } else {
                two.settle();
                let _ = two.at(WDO).flatten();
                two.settle();
                let _ = two.at(WDO).set_symbol(W);
                two.steps(20);
                two.prints();
                assert!(!enters(&mut two, WDO), "{case}: back on the first asset");
            }
        }
    }
}

/// A doubt on WIN, a position on WDO, Simulated, both links fine: the ways the
/// trader has to free WDO's tab.
#[test]
fn a_tab_held_in_simulated_by_another_assets_doubt_can_be_freed() {
    for way in ["REAL on WIN and acknowledge", "close WDO's position"] {
        let mut two = Two::on(&[W, D], 0, 1);
        two.doubt(WIN);
        two.look_at(WDO);
        two.steps(70);
        assert!(two.go_simulated(Some(Leave::LeaveAtBroker)));
        two.steps(20);
        let held = two.held(WDO);
        if way.starts_with("REAL") {
            two.look_at(WIN);
            assert!(two.charts.arm_real(), "{way}");
            two.steps(20);
            two.prints();
            assert!(!enters(&mut two, WIN), "{way}: still in doubt");
            assert!(two.ack(), "{way}");
        } else {
            let _ = two.at(WDO).flatten();
            two.settle();
        }
        two.steps(20);
        random::log(&format!(
            "HELD IN SIMULATED {held}, then {way}: held {:?}, WDO {}",
            [two.held(WIN), two.held(WDO)],
            two.broker.at(D).net
        ));
        if way.starts_with("REAL") {
            assert!(two.go_simulated(Some(Leave::LeaveAtBroker)), "{way}");
            two.steps(20);
        }
        assert_eq!([two.held(WIN), two.held(WDO)], [false; 2], "{way}");
    }
}

/// With a position open too, Simulated does not free the tab; the
/// acknowledgement does.
#[test]
fn a_doubt_beside_a_position_keeps_the_tab_until_it_is_acknowledged() {
    let mut two = Two::on(&[W, D], 2, 0);
    two.doubt(WIN);
    assert!(two.go_simulated(Some(Leave::LeaveAtBroker)));
    two.steps(100);
    assert!(two.held(WIN), "held after Simulated");
    assert!(two.ack());
    two.steps(3);
    assert!(!two.held(WIN), "acknowledged");
    assert_eq!(two.broker.at(W).net, 2);
}

/// A doubt on WIN, a position on WDO and the bridge gone, WIN or WDO on
/// screen: what the trader can still do, and that it ends once it is back.
#[test]
fn a_doubt_and_a_position_elsewhere_with_the_bridge_gone_trap_nobody() {
    let mut wrong = Vec::new();
    for wdo_shown in [false, true] {
        for back in [false, true] {
            let mut two = Two::on(&[W, D], 0, 1);
            two.doubt(WIN);
            if wdo_shown {
                two.look_at(WDO);
            }
            two.broker.bridge.disconnect();
            for _ in 0..600 {
                two.frame();
            }
            let held = [two.held(WIN), two.held(WDO)];
            let keeper = two.held_by();
            let simulated = two.go_simulated(Some(Leave::LeaveAtBroker));
            for _ in 0..20 {
                two.frame();
            }
            let after = [two.held(WIN), two.held(WDO)];
            let acked = two.ack();
            let last = [two.held(WIN), two.held(WDO)];
            let case = format!("WDO on screen {wdo_shown}, bridge back {back}");
            random::log(&format!(
                "BRIDGE GONE {case}: venue on tab {keeper}, held {held:?}; Simulated taken {simulated}, held {after:?}; acknowledged {acked}, held {last:?}; why {:?}",
                [WIN, WDO].map(|key| two.at(key).leave_block())
            ));
            if !simulated {
                wrong.push(format!("{case}: Simulated refused"));
            }
            if after == [true, true] {
                wrong.push(format!("{case}: no tab can close"));
            }
            if back {
                two.broker.reconnect(false);
                two.steps(20);
                for key in [WIN, WDO] {
                    two.look_at(key);
                    let _ = two.ack();
                    two.steps(20);
                }
                let end = [two.held(WIN), two.held(WDO)];
                random::log(&format!("BRIDGE BACK {case}: held {end:?}"));
                // On WDO the venue stays with the position; the ways out of that
                // are the test above.
                if end != [false, false] && !wdo_shown {
                    wrong.push(format!("{case}: held after it came back, {end:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
