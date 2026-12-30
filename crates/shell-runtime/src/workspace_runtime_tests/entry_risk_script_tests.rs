//! The entry-risk lock an author is handed, saved and switched on through the
//! named calls alone: its rules on real simulator orders, a recording at several
//! speeds, its question, and the values of two assets. Each row is read from the
//! decision kept of its order. What a simulator always knows and a broker may
//! not is asked in `crates/shell-runtime/tests/lock_script.rs`.

use std::rc::Rc;

use quantick_engine::{Side, Trade};
use quantick_indicators::javascript::ENTRY_RISK_LOCK;
use quantick_paper::PaperAccount;
use quantick_paper::account::EntryRefusal;
use quantick_paper::plugin_api::notices::Reply;
use quantick_paper::report::SessionSource;
use quantick_replay::clock::{PlaybackConfig, Playhead};
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::lock_decisions::Decision;
use quantick_trading::{Bracket, OrderIntent};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::lock_calls_tests::Host;
use super::lock_count_tests::{healthy, said, timed_by};
use super::*;

const FILE_NAME: &str = "entry-risk.js";
const MINUTE: i64 = 60_000;
/// 2026-12-28 at noon, UTC: the first candle of a row.
const NOON: i64 = 1_798_459_200_000;
/// Where every row trades, unless it moves the price.
const PRICE: i64 = 100_000;

/// What is done to the account; prices are points from [`PRICE`].
#[derive(Debug, Clone, Copy)]
enum Act {
    /// The next print.
    Price(i64),
    Market(Side, i64, Option<i64>),
    /// Side, quantity, its price and its stop.
    Limit(Side, i64, i64, Option<i64>),
    /// The resting entry given another price.
    Reprice(i64),
    /// The position's stop put there.
    Stop(i64),
    Reverse,
}
use Act::{Limit, Market, Price, Reprice, Reverse, Stop};
use Side::{Buy, Sell};

struct App {
    host: Host,
    home: ScratchDir,
    /// The tab traded on.
    tab: usize,
    now_ms: i64,
    price: i64,
    prints: u64,
}

fn at(points: i64) -> Decimal {
    Decimal::from(PRICE + points)
}

fn stopped(stop: Option<i64>) -> Bracket {
    Bracket::whole(stop.map(at), None)
}

/// `float` and `int` values as the calls take them.
fn float(value: &str) -> Value {
    json!({ "type": "float", "value": value })
}

fn int(value: i64) -> Value {
    json!({ "type": "int", "value": value })
}

impl App {
    /// The lock counts, with the values it is written with.
    fn open() -> Self {
        let mut app = Self::watched();
        app.count();
        app
    }

    fn count(&mut self) {
        self.count_row(FILE_NAME);
    }

    fn count_row(&mut self, row: &str) {
        let input = json!({ "row": row, "counts": true });
        let counts = self.host.invoke("trade.lock.script.count", &input);
        counts.unwrap_or_else(|refused| panic!("{refused:?}"));
        // A chart hands its prints over with the next tick.
        self.play(Vec::new());
    }

    /// Saved and watched, so that a looser value holds at once.
    fn watched() -> Self {
        let home = ScratchDir::new("entry-risk");
        let mut host = Host::open(&home);
        for (call, input) in [
            (
                "script.save",
                json!({ "name": FILE_NAME, "source": ENTRY_RISK_LOCK, "role": "lock" }),
            ),
            ("trade.lock.script.watch", json!({ "script": FILE_NAME })),
        ] {
            if let Err(refused) = host.invoke(call, &input) {
                panic!("{call}: {refused:?}");
            }
        }
        Self {
            host,
            home,
            tab: 0,
            now_ms: NOON,
            price: PRICE,
            prints: 0,
        }
    }

    fn set(&mut self, row: &str, values: &Value) {
        let input = json!({ "row": row, "values": values });
        let set = self.host.invoke("trade.lock.script.inputs.set", &input);
        set.unwrap_or_else(|refused| panic!("{input}: {refused:?}"));
    }

    /// Another tab beside the first, of `symbol`, and trade there.
    fn add_tab(&mut self, symbol: &str, source: SessionSource) {
        let desk = &mut self.host.desk;
        let plan = desk.runtime.tabs.plan_open();
        let now = Now {
            at: Instant::now(),
            wall_ms: 0,
        };
        let (feed, port) = ("binance".into(), FakePort::default());
        let trades = desk.dir.join("beside");
        let mut tab: TestTab = Tab::new(20, feed, symbol.into(), TICK.of(50), port, trades, now);
        let account: &mut PaperAccount = tab.paper.account_mut().borrow_mut();
        account.set_session_source(source);
        desk.runtime.tabs.append(plan, tab);
        self.tab = 1;
    }

    fn account(&mut self) -> &mut PaperAccount {
        let tab = self.host.desk.runtime.tabs.runtime_mut(self.tab);
        tab.paper.account_mut().borrow_mut()
    }

    fn play(&mut self, trades: Vec<Trade>) {
        crate::metrics::pin_wall_clock(Some(self.now_ms));
        let runtime = &mut self.host.desk.runtime;
        let tab = runtime.tabs.runtime_mut(self.tab);
        tab.port.events.push_back(FeedEvent::LiveBatch(trades));
        runtime.drain_tabs(&test_config());
    }

    /// One print, a second after the last.
    fn print(&mut self, price: i64) {
        self.price = price;
        self.now_ms += 1_000;
        self.prints += 1;
        self.play(vec![print(self.prints, self.now_ms, price)]);
    }

    /// Twelve one-minute candles from here, the last one forming. Of the newest
    /// five, one reaches `away` points under and over [`PRICE`]; one before them
    /// reaches much farther.
    fn candles(&mut self, away: i64) {
        let from = self.now_ms - self.now_ms.rem_euclid(MINUTE) + MINUTE;
        for minute in 0..12 {
            self.now_ms = from + minute * MINUTE;
            let reach = match minute {
                5 => 5_000,
                8 => away,
                _ => 0,
            };
            for price in [PRICE - reach, PRICE + reach, PRICE] {
                self.print(price);
            }
        }
    }

    /// Do `act`; the decision kept of it, `None` when no lock was asked.
    fn decided(&mut self, act: Act) -> Option<Decision> {
        let locks = Rc::clone(self.host.desk.runtime.watched_locks.counting());
        let _ = locks.take_decided();
        let account = self.account();
        let lock_alone = |sent: Result<_, EntryRefusal>| match sent {
            Ok(_) | Err(EntryRefusal::Lock(_)) => {}
            Err(other) => panic!("{act:?}: {other:?}"),
        };
        match act {
            Price(points) => self.print(PRICE + points),
            Market(side, quantity, stop) => {
                let order = OrderIntent::market(side, quantity.into()).with_bracket(stopped(stop));
                lock_alone(account.try_place_intent(order));
            }
            Limit(side, quantity, price, stop) => {
                let order = OrderIntent::limit(side, quantity.into(), at(price));
                lock_alone(account.try_place_intent(order.with_bracket(stopped(stop))));
            }
            Reprice(price) => {
                let resting = account.working_orders().iter();
                let id = resting.map(|order| order.id).next().expect("one rests");
                let _ = account.amend_order_price(id, at(price));
            }
            Stop(price) => {
                (account.set_position_bracket(Some(at(price)), None)).expect("it stops there");
            }
            Reverse => lock_alone(account.try_reverse_position(Bracket::none())),
        }
        let mut decided = locks.take_decided();
        assert!(decided.len() <= 1, "{act:?}: one order");
        decided.pop().map(|decided| decided.row())
    }

    /// Do `act` and let the next print fill it; the decision in one line.
    fn tell(&mut self, act: Act) -> String {
        let decided = self.decided(act);
        if !matches!(act, Price(_)) {
            self.print(self.price);
        }
        decided.map_or_else(|| "not asked".to_owned(), |decided| line(&decided))
    }

    fn held(&mut self) -> Option<(Side, Decimal)> {
        let open = self.account().venue().position()?;
        Some((open.side, open.quantity))
    }
}

fn print(id: u64, at_ms: i64, price: i64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: at_ms,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Buy,
    }
}

/// `trim 1: why; sent 1`.
fn line(decided: &Decision) -> String {
    let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let with = |says: &Value, quantity: &Value| match word(quantity) {
        quantity if quantity.is_empty() => word(says),
        quantity => format!("{} {quantity}", word(says)),
    };
    let (answer, order) = (&decided.locks[0].answer, &decided.outcome["order"]);
    let said = with(&answer["says"], &answer["quantity"]);
    let became = with(&order["became"], &order["quantity"]);
    match word(&answer["reason"]) {
        why if why.is_empty() => format!("{said}; {became}"),
        why => format!("{said}: {why}; {became}"),
    }
}

/// A row: its name, how far the candles' extreme is, what goes before, the order
/// and what its decision says, in parts.
type Case = (
    &'static str,
    i64,
    &'static [Act],
    Act,
    &'static [&'static str],
);

/// One bought and held, its stop 400 points away.
const HOLD_ONE: Act = Market(Buy, 1, Some(-400));
/// One whose stop is 200 points away.
const HOLD_NEAR: Act = Market(Buy, 1, Some(-200));
const TRIMMED: &[&str] = &["trim 1: risk too high: ", " points away, over 250; sent 1"];
const REFUSED: &[&str] = &["refuse: risk too high: ", " points away, over 400; refused"];

#[rustfmt::skip]
const RULES: &[Case] = &[
    // One order on a flat account.
    ("2 at 250", 250, &[], Market(Buy, 2, None), &["nothing; sent 2"]),
    ("2 over 250", 251, &[], Market(Buy, 2, None),
        &["trim 1: risk too high: the low of the last 5 candles is 251 points away, over 250; sent 1"]),
    ("1 at 400", 400, &[], Market(Buy, 1, None), &["nothing; sent 1"]),
    ("1 over 400", 401, &[], Market(Buy, 1, None),
        &["refuse: risk too high: the low of the last 5 candles is 401 points away, over 400; refused"]),
    ("2 over 400: 1 is too far as well", 401, &[], Market(Buy, 2, None), REFUSED),
    ("a sell of 2 at 250", 250, &[], Market(Sell, 2, None), &["nothing; sent 2"]),
    ("a sell of 2 over 250", 251, &[], Market(Sell, 2, None),
        &["trim 1: risk too high: the high of the last 5 candles is 251 points away, over 250; sent 1"]),
    ("a sell of 1 over 400", 401, &[], Market(Sell, 1, None), REFUSED),
    ("3 within 250 are over the total", 200, &[], Market(Buy, 3, None),
        &["trim 2: ", "200 points away, with 500 of 500 points left to risk; sent 2"]),
    ("5 near ones are not", 100, &[], Market(Buy, 5, None), &["nothing; sent 5"]),
    ("at the low itself", 300, &[Price(-300)], Market(Buy, 2, None), &["nothing; sent 2"]),
    // Its own stop.
    ("a nearer stop changes nothing", 251, &[], Market(Buy, 2, Some(-10)), TRIMMED),
    ("a farther stop counts, for 2", 100, &[], Market(Buy, 2, Some(-300)),
        &["trim 1: risk too high: its own stop is 300 points away, over 250; sent 1"]),
    ("a farther stop counts, for 1", 100, &[], Market(Buy, 1, Some(-401)),
        &["refuse: risk too high: its own stop is 401 points away, over 400; refused"]),
    // A resting order goes by its own price.
    ("resting nearer the low", 400, &[], Limit(Buy, 2, -150, None), &["nothing; sent 2"]),
    ("resting not near enough", 400, &[], Limit(Buy, 2, -149, None), TRIMMED),
    ("resting under the low", 400, &[], Limit(Buy, 1, -500, None),
        &["refuse: its price is already past 99600, the low of the last 5 candles: give it a stop of its own; refused"]),
    ("resting under the low with a stop", 400, &[], Limit(Buy, 2, -500, Some(-700)), &["nothing; sent 2"]),
    ("moved too far from the low", 400, &[Limit(Buy, 2, -200, None)], Reprice(-100),
        &["trim 1: ", "300 points away, over 250; refused"]),
    ("moved and still near", 400, &[Limit(Buy, 2, -200, None)], Reprice(-160), &["nothing; sent 2"]),
    // Adding stays inside the total of 500, each contract to the farthest stop.
    ("adding what is left", 300, &[HOLD_NEAR], Market(Buy, 1, None), &["nothing; sent 1"]),
    ("adding more than is left", 301, &[HOLD_NEAR], Market(Buy, 1, None),
        &["refuse: ", "301 points away, with 300 of 500 points left to risk; refused"]),
    ("adding 2, 1 fits", 100, &[HOLD_NEAR], Market(Buy, 2, None),
        &["trim 1: ", "the stop already set is 200 points away, with 300 of 500 points left to risk; sent 1"]),
    ("a sell adding 2, 1 fits", 100, &[Market(Sell, 1, Some(200))], Market(Sell, 2, None),
        &["trim 1: ", "the stop already set is 200 points away, with 300 of 500 points left to risk; sent 1"]),
    ("the new contract gets the far stop there", 100, &[HOLD_ONE], Market(Buy, 1, None),
        &["refuse: ", "the stop already set is 400 points away, with 100 of 500 points left to risk; refused"]),
    ("its far stop becomes the held one's", 100, &[Market(Buy, 1, Some(-10))], Market(Buy, 1, Some(-400)),
        &["refuse: ", "its own stop is 400 points away, with 100 of 500 points left to risk; refused"]),
    ("and so does a resting order's", 100, &[Market(Buy, 1, Some(-10))], Limit(Buy, 1, -50, Some(-400)),
        &["refuse: ", "its own stop is 350 points away, with 100 of 500 points left to risk; refused"]),
    ("a resting order counts", 100, &[Limit(Buy, 1, -50, Some(-450))], Market(Buy, 1, None),
        &["refuse: ", "the stop already set is 450 points away, with 100 of 500 points left to risk; refused"]),
    ("one of the other side does not", 250, &[Limit(Sell, 1, 100, None)], Market(Buy, 2, None), &["nothing; sent 2"]),
    ("adding in loss", 100, &[HOLD_NEAR, Price(-50)], Market(Buy, 3, None),
        &["trim 2: ", "the stop already set is 150 points away, with 300 of 500 points left to risk; sent 2"]),
    ("adding in profit, the stop where it was", 100, &[HOLD_ONE, Price(300)], Market(Buy, 1, None),
        &["refuse: ", "the stop already set is 700 points away, with 100 of 500 points left to risk; refused"]),
    ("adding in profit, the stop past the entry", 100, &[HOLD_ONE, Price(300), Stop(50)], Market(Buy, 1, None),
        &["nothing; sent 1"]),
    ("adding to one without a stop", 100, &[Market(Buy, 1, None)], Market(Buy, 1, None),
        &["refuse: the position has contracts without a stop, so its risk is not known; refused"]),
    ("a stop moved away is not judged", 100, &[HOLD_ONE], Stop(-900), &["nothing; "]),
    // Contracts that close risk nothing.
    ("closing alone", 100, &[HOLD_ONE, Price(450), Price(0)], Market(Sell, 1, None), &["not asked"]),
    ("reversing, too far", 100, &[HOLD_ONE, Price(450), Price(0)], Market(Sell, 2, None),
        &["trim 1: ", "450 points away, over 400: only what closes goes; sent 1"]),
    ("reversing by its button, too far", 100, &[HOLD_ONE, Price(450), Price(0)], Reverse,
        &["trim 1: ", "over 400: only what closes goes; "]),
    ("closing 1 and opening 2", 100, &[HOLD_ONE, Price(300), Price(0)], Market(Sell, 3, None),
        &["trim 1: ", "300 points away, over 250: only what closes goes; sent 1"]),
    ("reversing near", 100, &[HOLD_ONE], Reverse, &["nothing; sent 2"]),
    // A larger one may fill once the position is gone, so all of it counts.
    ("a reversal within the total", 100, &[HOLD_ONE], Market(Sell, 5, None), &["nothing; sent 5"]),
    ("a reversal of more", 100, &[HOLD_ONE], Market(Sell, 6, None),
        &["trim 5: ", "100 points away, with 500 of 500 points left to risk; sent 5"]),
    ("resting, closing 1 and opening 2", 100, &[HOLD_ONE], Limit(Sell, 3, 50, Some(300)),
        &["trim 2: ", "its own stop is 250 points away, with 500 of 500 points left to risk; sent 2"]),
    ("resting, too far for more than what closes", 100, &[HOLD_ONE], Limit(Sell, 3, 50, Some(500)),
        &["trim 1: ", "450 points away, over 400: only what closes goes; sent 1"]),
    ("closing beside one that would turn the position", 100, &[HOLD_ONE, Limit(Sell, 2, 50, Some(300))],
        Market(Sell, 1, None), &["nothing; sent 1"]),
];

#[test]
fn every_rule_decides_a_real_order() {
    let _healthy = healthy();
    for (name, away, before, order, expected) in RULES {
        let mut app = App::open();
        app.candles(*away);
        for act in *before {
            let told = app.tell(*act);
            assert!(
                told.starts_with("nothing") || told == "not asked",
                "{name}, before it: {told}"
            );
        }
        let told = app.tell(*order);
        for part in *expected {
            assert!(told.contains(part), "{name}: {told}");
        }
    }
}

/// The print that fills a reversal reaches the stop of the position first: what
/// opens then, the whole order, was judged.
#[test]
fn a_reversal_that_finds_the_position_stopped_opens_no_more_than_was_judged() {
    let _healthy = healthy();
    let mut app = App::open();
    app.candles(100);
    assert_eq!(
        app.tell(Market(Buy, 2, Some(-200))),
        "nothing; sent 2",
        "held"
    );
    let decided = app.decided(Market(Sell, 6, Some(100))).expect("asked");
    app.print(PRICE - 200);
    let held = app.held();
    assert_eq!(held, Some((Sell, Decimal::from(5))), "{}", line(&decided));
}

/// With 150 points for each of 2, the total is 300: a first entry of 1 may go past
/// it, up to 400 points, and nothing else may.
#[test]
fn the_total_follows_the_numbers_it_is_made_of() {
    let _healthy = healthy();
    for (away, before, order, expected) in [
        (100, None, Market(Buy, 3, None), "nothing; sent 3"),
        (
            100,
            None,
            Market(Buy, 4, None),
            "with 300 of 300 points left to risk; sent 3",
        ),
        (
            130,
            None,
            Market(Buy, 3, None),
            "with 300 of 300 points left to risk; sent 2",
        ),
        (400, None, Market(Buy, 1, None), "nothing; sent 1"),
        (400, None, Market(Buy, 2, None), "over 150; sent 1"),
        (
            100,
            Some(HOLD_NEAR),
            Market(Buy, 1, None),
            "the stop already set is 200 points away, with 100 of 300 points left to risk; refused",
        ),
    ] {
        let mut app = App::watched();
        app.set(FILE_NAME, &json!({ "most": float("150") }));
        app.count();
        app.candles(away);
        if let Some(act) = before {
            assert_eq!(app.tell(act), "nothing; sent 1");
        }
        let told = app.tell(order);
        assert!(told.ends_with(expected), "{away}: {told}");
    }
}

/// The words of a trim, and the order the venue got: smaller, and no stop put in.
#[test]
fn a_trimmed_order_is_said_and_given_no_stop() {
    let _healthy = healthy();
    let mut app = App::open();
    app.candles(300);
    let _ = said(app.account());
    let _ = app.decided(Market(Buy, 2, None));
    let words = said(app.account());
    let why = "trimmed to 1 by Entry risk by recent candles: risk too high: the low of the last 5 candles is 300 points away, over 250";
    assert!(words.contains(why), "{words}");
    app.print(PRICE);
    assert_eq!(app.held(), Some((Buy, Decimal::ONE)));
    let open = app.account().venue().position().expect("held");
    assert_eq!(open.stop_loss, None);
}

/// Yesterday's last candles count until five of today are there: farther never
/// lets more through. Without ten candles to read there is no entry at all.
#[test]
fn the_first_minutes_of_a_day_go_by_the_candles_before_them() {
    let _healthy = healthy();
    let mut app = App::open();
    for minute in 0..14 {
        app.now_ms = NOON + minute * MINUTE;
        app.print(PRICE - 3_000);
        let told = app.tell(Market(Buy, 1, None));
        // The first candle may be cut, so it is not one of them.
        if minute < 10 {
            assert!(
                told.starts_with("refuse: the last candles are not known: "),
                "minute {minute}: {told}"
            );
        } else {
            assert_eq!(told, "nothing; sent 1", "minute {minute}");
            let _ = app.account().flatten();
            app.print(PRICE - 3_000);
        }
    }
    let morning = NOON + 21 * 60 * MINUTE;
    for minute in 0..6 {
        app.now_ms = morning + minute * MINUTE;
        app.print(PRICE);
        let told = app.tell(Market(Buy, 1, None));
        let expected = if minute < 4 {
            "refuse: risk too high: the low of the last 5 candles is 3000 points away"
        } else {
            "nothing; sent 1"
        };
        assert!(told.starts_with(expected), "minute {minute}: {told}");
        let _ = app.account().flatten();
        app.print(PRICE);
    }
}

#[test]
fn over_the_most_it_asks_for_a_pause_and_goes_by_the_answer() {
    let _healthy = healthy();
    for reply in [Reply::Yes, Reply::No, Reply::None] {
        let mut app = App::open();
        app.candles(401);
        assert!(app.tell(Market(Buy, 1, None)).starts_with("refuse: "));
        let (now, now_ms) = (Instant::now(), app.now_ms);
        let paper = &mut app.host.desk.runtime.active_tab_mut().paper;
        paper.settle_lock_words(now, now_ms, Some(0));
        let (asks, left) = paper.lock_notices().question().expect("it asks");
        assert_eq!(
            (asks.text.as_str(), asks.yes.as_str(), asks.no.as_str()),
            ("Pause for 15 minutes?", "Pause", "Not now")
        );
        assert_eq!(left, 10, "seconds to answer");
        if reply == Reply::None {
            paper.settle_lock_words(now + Duration::from_secs(10), now_ms, Some(0));
        } else {
            (paper.answer_lock_question("pause", reply)).expect("it stands");
        }
        assert!(paper.lock_notices().question().is_none(), "{reply:?}");
        assert_eq!(app.held(), None, "{reply:?}: no answer sends the order");

        // Twelve minutes on, near enough: only the pause is in its way.
        app.candles(100);
        let decided = app.decided(Market(Buy, 1, None));
        app.print(PRICE);
        if reply == Reply::Yes {
            assert!(decided.is_none(), "paused before any lock script is asked");
            assert_eq!(app.held(), None);
            app.candles(100);
            assert_eq!(app.tell(Market(Buy, 1, None)), "nothing; sent 1", "over");
        } else {
            let decided = decided.expect("asked");
            assert_eq!(line(&decided), "nothing; sent 1", "{reply:?}");
            assert_eq!(decided.locks[0].answers[0]["answer"], reply.id());
        }
    }
}

#[test]
fn two_assets_go_by_values_of_their_own() {
    let _healthy = healthy();
    let mut app = App::watched();
    app.candles(300);
    app.candles(300);
    let first = app.account().lock_at().asset.to_owned();
    app.add_tab("ETHUSDT", SessionSource::Live);
    app.candles(300);
    let second = app.account().lock_at().asset.to_owned();
    assert_ne!(first, second);
    // A row for each, and none for every asset.
    let stop = json!({ "row": FILE_NAME });
    (app.host.invoke("trade.lock.script.stop", &stop)).expect("off");
    let rows = [&first, &second].map(|asset| {
        let watch = json!({ "script": FILE_NAME, "asset": asset });
        (app.host.invoke("trade.lock.script.watch", &watch)).expect("watched");
        format!("{FILE_NAME}@{asset}")
    });
    app.set(
        &rows[0],
        &json!({ "most": float("300"), "full": float("3") }),
    );
    app.set(
        &rows[1],
        &json!({ "most": float("100"), "mostAlone": float("200"), "pause": int(30) }),
    );
    for row in &rows {
        app.count_row(row);
    }
    let refused = app.decided(Market(Buy, 1, None)).expect("asked");
    let told = line(&refused);
    assert!(
        told.contains("300 points away, over 200; refused"),
        "{told}"
    );
    let question = &refused.locks[0].answer["question"];
    assert_eq!(question["text"], "Pause for 30 minutes?");
    app.tab = 0;
    assert_eq!(app.tell(Market(Buy, 3, None)), "nothing; sent 3");
    let _ = app.account().flatten();
    app.print(PRICE);

    // More candles and longer ones only tighten, so they hold at once.
    for (value, told) in [
        (
            json!({ "candles": int(9) }),
            "the low of the last 9 candles is 5000 points away",
        ),
        (
            json!({ "candles": int(9), "minutes": int(2) }),
            "the low of the last 9 candles is 5000 points away",
        ),
        (json!({ "minutes": int(3) }), "candles of 1, 2 or 5 minutes"),
        (
            json!({ "minutes": int(5) }),
            "the last candles are not known: only ",
        ),
    ] {
        app.set(&rows[0], &value);
        let said = app.tell(Market(Buy, 1, None));
        assert!(said.contains(told), "{value}: {said}");
    }
}

/// When the first order of the recorded day goes, and the seconds between two.
const FIRST_ORDER_S: i64 = 12 * 60;
const BETWEEN_S: i64 = 70;

/// A walk of one print a second, silent for the nine after an order is due: a
/// frame of up to five seconds then ends on the same print at every speed.
fn walk(seconds: i64) -> Vec<Trade> {
    let mut seed = 11_u64;
    let mut price = PRICE;
    let mut tape = Vec::new();
    for at in 0..seconds {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        price += i64::try_from(seed >> 33).expect("31 bits") % 41 - 20;
        if !(1..10).contains(&(at - FIRST_ORDER_S).rem_euclid(BETWEEN_S)) {
            tape.push(print(at.unsigned_abs() + 1, NOON + at * 1_000, price));
        }
    }
    tape
}

/// The answer the rules give, worked out from the kept decision alone.
fn worked_out(row: &Decision) -> &'static str {
    let number = |value: &Value| -> Decimal {
        let text = value.as_str().unwrap_or_else(|| panic!("{value}"));
        text.parse().expect("a decimal")
    };
    let asked = &row.question;
    let buy = asked["side"] == "buy";
    let lost = |from: Decimal, to: Decimal| if buy { from - to } else { to - from };
    let candles = &row.bars["1m"].as_array().expect("known")[..5];
    let ends = |end: &str| {
        candles
            .iter()
            .map(|bar| number(&bar[end]))
            .collect::<Vec<_>>()
    };
    let extreme = if buy {
        ends("low").into_iter().min()
    } else {
        ends("high").into_iter().max()
    };
    let price = number(&asked["price"]);
    let own = lost(price, number(&asked["stops"][0]["price"]));
    let away = lost(price, extreme.expect("five")).max(own);
    let position = &asked["position"];
    // The farther stop of the two is every contract's once the order fills.
    let (used, each) = if position["side"] == asked["side"] {
        let there = number(&position["stops"][0]["price"]);
        let entry = number(&position["entry"]);
        let new = number(&asked["stops"][0]["price"]);
        let held = lost(entry, there).max(lost(entry, new)).max(Decimal::ZERO);
        (
            number(&position["quantity"]) * held,
            away.max(lost(price, there)),
        )
    } else {
        (Decimal::ZERO, away)
    };
    let left = Decimal::from(500) - used;
    let fits = |quantity: Decimal| {
        let size_ok = away <= Decimal::from(250) || quantity <= Decimal::ONE;
        left > Decimal::ZERO && quantity * each <= left && size_ok
    };
    if away > Decimal::from(400) {
        "refuse"
    } else if fits(number(&asked["quantity"])) {
        "nothing"
    } else if fits(Decimal::ONE) {
        "trim"
    } else {
        "refuse"
    }
}

#[test]
fn a_recorded_day_gets_the_same_explained_answers_at_any_speed() {
    let _healthy = healthy();
    let tape = walk(5_400);
    // One wall-clock frame of each: one, three and five prints together.
    let days = [(1.0_f32, 1_000.0_f64), (10.0, 300.0), (50.0, 100.0)].map(|(speed, frame)| {
        let mut app = App::open();
        app.print(PRICE);
        app.add_tab("TESTUSDT", SessionSource::Replay);
        let config = PlaybackConfig {
            speed,
            skip_idle_over_ms: None,
            ..PlaybackConfig::default()
        };
        let mut playhead = Playhead::new(&tape, config);
        playhead.play();
        let mut day = Vec::new();
        let mut order = 0_i64;
        while !playhead.is_finished() {
            app.now_ms += 20;
            let batch = playhead.advance(&tape, frame);
            app.play(tape[batch.range()].to_vec());
            let due = NOON + (FIRST_ORDER_S + order * BETWEEN_S) * 1_000;
            if playhead.position_ms() < due {
                continue;
            }
            order += 1;
            let side = if order % 4 < 2 { Buy } else { Sell };
            if app.held().is_some_and(|(held, _)| held != side) || order % 6 == 0 {
                let _ = app.account().flatten();
                continue;
            }
            let mark = app.account().venue().mark_price().expect("a price");
            let away = Decimal::from(60 + order % 5 * 90);
            let stop = if side == Buy {
                mark - away
            } else {
                mark + away
            };
            let intent = OrderIntent::market(side, Decimal::from(1 + order % 3))
                .with_bracket(Bracket::whole(Some(stop), None));
            let locks = Rc::clone(app.host.desk.runtime.watched_locks.counting());
            let _ = locks.take_decided();
            let _ = app.account().try_place_intent(intent);
            let decided = locks.take_decided().pop().expect("asked").row();
            assert!(decided.replay);
            let says = decided.locks[0].answer["says"].clone();
            assert_eq!(
                says,
                worked_out(&decided),
                "{speed}x, order {order}: {} {}",
                line(&decided),
                decided.question
            );
            let of = |name: &str| decided.question[name].to_string();
            day.push((of("side") + &of("quantity") + &of("price"), line(&decided)));
        }
        day
    });
    for word in ["nothing", "trim", "refuse"] {
        let said = days[0].iter().filter(|(_, line)| line.starts_with(word));
        assert!(said.count() > 3, "{word}: {:?}", days[0]);
    }
    assert_eq!(days[0], days[1], "1x and 10x");
    assert_eq!(days[0], days[2], "1x and 50x");
}

/// Not a test of speed: prints how long an order waits for the lock, over an
/// hour of 500, 2,000 and 5,000 prints a minute.
/// `cargo test --release -p quantick-shell-runtime --features
/// quantick-engine/test-support --lib entry_risk_answers -- --ignored --nocapture`
#[test]
#[ignore = "prints timings, asserts nothing"]
fn how_soon_entry_risk_answers() {
    let _healthy = healthy();
    for a_minute in [500_u64, 2_000, 5_000] {
        let mut app = App::watched();
        let file = app.home.join(quantick_stores::watched_locks::FILE);
        timed_by(&mut app.host.desk, Instant::now, &file);
        // After the clock: a chart keeps the locks of its first tick.
        app.count();
        let count = a_minute * 60;
        let hour = 60 * MINUTE.unsigned_abs();
        let tape = (1..=count).map(|id| {
            let at_ms = NOON + i64::try_from(id * hour / count).expect("an hour");
            print(id, at_ms, PRICE + i64::try_from(id % 90).expect("small"))
        });
        app.now_ms = NOON + 60 * MINUTE;
        app.prints = count;
        app.play(tape.collect());
        let mut waited: Vec<u64> = Vec::new();
        let mut faults = 0;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(20));
            let decided = app.decided(Limit(Buy, 1, 0, None)).expect("asked");
            faults += usize::from(decided.locks[0].answer["says"] == "fault");
            waited.extend(decided.locks[0].took_us);
            let _ = app.account().cancel_all_orders();
            app.print(PRICE + 10);
        }
        waited.sort_unstable();
        let share = |part: usize| waited[(waited.len() - 1) * part / 100];
        println!(
            "{a_minute} prints a minute: median {} us, p95 {} us, most {} us, {faults} of 200 without an answer",
            share(50),
            share(95),
            share(100)
        );
    }
}
