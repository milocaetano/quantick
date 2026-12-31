//! The sample questions `script.check` asks a lock: each kind of order, buy and
//! sell, flat and holding; a new order on days a rule on the day tells apart;
//! then a new order and a moved stop of the position with each fact not known,
//! one at a time. A lock that declares `standing` is also asked that, without an
//! order.
//!
//! Contract: the figures are made up and always the same, so a script gets the
//! same answers every time; they show that a lock answers, never that its rule
//! is right. A line none of these questions reaches is not checked.

use std::collections::BTreeMap;

use quantick_engine::{Bar, Side};
use rust_decimal::Decimal;

use super::lock::JS_LOCK_ANSWER;
use super::{
    AskKind, BarsRead, Fact, JsError, LockAccount, LockAnswer, LockAsk, LockBar, LockClose,
    LockDay, LockOrder, LockPosition, LockScript, LockStop, Missing,
};

/// How many timeframes are left out one at a time; a lock may name 500.
const FRAMES_HIDDEN: usize = 8;

/// Why a fact a sample leaves out is not known.
const HIDDEN: &str = "script.check left it out";

/// The figures below, for who reads why a lock said nothing to them.
pub const SAMPLE_FIGURES: &str = "2 contracts in steps of 1 at 100000, every bar from 50 below that to 50 above, the day at -120 at 12:00 after two closes; also a day with no close, up, down, and back up after a loss, from 00:00 to 23:59";

const PRICE: i64 = 100_000;
/// 2026-12-28 at noon, in epoch milliseconds.
const NOW_MS: i64 = 1_798_459_200_000;

/// One sample question and what the lock said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sampled {
    /// `buy entry, flat, price not known`.
    pub question: String,
    /// It was asked what stands against any entry.
    pub standing: bool,
    pub answer: Result<LockAnswer, JsError>,
    /// The fact left out, when using it unchecked is what stopped the lock.
    pub unchecked: Option<String>,
}

/// What a lock said to the samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Samples {
    pub asked: Vec<Sampled>,
    /// How many questions were left when a fault of the engine ended the check.
    pub left: usize,
}

impl LockScript {
    /// Ask every sample question, with the inputs as they are set. A fault that
    /// is not the script's answer, such as one out of time, ends it: asking on
    /// would only wait for the next.
    pub fn ask_samples(&mut self) -> Samples {
        let mut questions = samples(&self.declaration().reads);
        if self.declaration().standing {
            questions.extend(standing(&self.declaration().reads));
        }
        let mut questions = questions.into_iter();
        let mut asked = Vec::new();
        for question in questions.by_ref() {
            let Question {
                name,
                hidden,
                standing,
                ask,
            } = question;
            let answer = if standing {
                self.stands(&ask, None).answer
            } else {
                self.ask(&ask)
            };
            let ended = (answer.as_ref().err())
                .is_some_and(|fault| ![super::JS_THROWN, JS_LOCK_ANSWER].contains(&fault.code));
            let stopped = (answer.as_ref().err()).is_some_and(|fault| {
                fault.code == super::JS_THROWN && fault.message.contains(HIDDEN)
            });
            asked.push(Sampled {
                question: name,
                standing,
                answer,
                unchecked: hidden.filter(|_| stopped),
            });
            if ended {
                break;
            }
        }
        Samples {
            asked,
            left: questions.count(),
        }
    }
}

struct Question {
    name: String,
    /// The fact it leaves out.
    hidden: Option<String>,
    standing: bool,
    ask: LockAsk,
}

/// What the account holds in a sample.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    Flat,
    /// The order adds to it, or its stop is the one moved.
    SameSide,
    OtherSide,
}

/// One kind of order; asked for a buy and for a sell.
struct Case {
    name: &'static str,
    kind: AskKind,
    held: Held,
    /// How far the stop asked for is, in points. A moved stop is only asked
    /// about when it goes farther than [`STOP`], or is taken off.
    stop: Option<i64>,
    /// Also asked with each fact left out. Not every case is, to keep the
    /// check to a fraction of a second.
    hide: bool,
}

const fn case(
    name: &'static str,
    kind: AskKind,
    held: Held,
    stop: Option<i64>,
    hide: bool,
) -> Case {
    Case {
        name,
        kind,
        held,
        stop,
        hide,
    }
}

/// How far every stop that rests already is, in points.
const STOP: i64 = 100;
const FARTHER: Option<i64> = Some(2 * STOP);

#[rustfmt::skip]
const CASES: [Case; 8] = [
    case("entry, flat", AskKind::Entry, Held::Flat, None, true),
    case("entry, adding", AskKind::Entry, Held::SameSide, Some(STOP), true),
    case("entry, against the position", AskKind::Entry, Held::OtherSide, Some(STOP), false),
    case("reprice, flat", AskKind::Reprice, Held::Flat, Some(STOP), false),
    case("order_stop moved away, flat", AskKind::OrderStop, Held::Flat, FARTHER, false),
    case("order_stop taken off, flat", AskKind::OrderStop, Held::Flat, None, false),
    case("position_stop moved away", AskKind::PositionStop, Held::SameSide, FARTHER, true),
    case("position_stop taken off", AskKind::PositionStop, Held::SameSide, None, false),
];

/// A day so far: its date, the local time, and each close with its points.
struct Day {
    name: &'static str,
    date: &'static str,
    clock: &'static str,
    closes: &'static [(&'static str, i64)],
}

const fn day(
    name: &'static str,
    clock: &'static str,
    closes: &'static [(&'static str, i64)],
) -> Day {
    Day {
        name,
        date: "2026-12-28",
        clock,
        closes,
    }
}

/// The day of every other sample: down from its second close on.
const DAY: Day = day("down", "12:00", &[("09:30", 80), ("10:15", -200)]);

const DOWN: &[(&str, i64)] = &[("10:00", -120)];

/// Asked for a new buy on a flat account.
#[rustfmt::skip]
const DAYS: [Day; 7] = [
    day("no close yet, 09:05", "09:05", &[]),
    day("a day in gain, 14:00", "14:00", &[("10:00", 150)]),
    day("a day in loss, 11:59", "11:59", DOWN),
    day("a day in loss, 12:00", "12:00", DOWN),
    day("up, down past 12:00, up again, 15:00", "15:00", &[("09:30", 100), ("11:30", -300), ("14:00", 400)]),
    day("a day in loss, 23:59", "23:59", DOWN),
    Day { date: "2026-12-29", ..day("the next day, 00:00", "00:00", &[]) },
];

impl Day {
    /// The day as a question carries it: each close is a position of its own.
    fn known(&self) -> LockDay {
        let mut day = LockDay {
            date: self.date.to_owned(),
            result: Decimal::ZERO,
            lost: Decimal::ZERO,
            best: Decimal::ZERO,
            losing_streak: 0,
            closes: Err(Missing::new(HIDDEN)),
        };
        let mut closes = Vec::new();
        for (at, (time, points)) in self.closes.iter().enumerate() {
            let result = Decimal::from(*points);
            day.result += result;
            day.best = day.best.max(day.result);
            day.losing_streak = if *points < 0 {
                day.losing_streak + 1
            } else {
                0
            };
            if *points < 0 {
                day.lost -= result;
            }
            let until = self.closes.get(at + 1).map_or(self.clock, |next| next.0);
            closes.push(LockClose {
                time: (*time).to_owned(),
                until: until.to_owned(),
                result,
                day_result: day.result,
                position_result: result,
            });
        }
        day.closes = Ok(closes);
        day
    }
}

fn samples(reads: &[BarsRead]) -> Vec<Question> {
    let mut all = Vec::new();
    for hide in [false, true] {
        if hide {
            all.extend(DAYS.iter().map(|day| Question {
                name: format!("buy {}, {}", CASES[0].name, day.name),
                hidden: None,
                standing: false,
                ask: LockAsk {
                    clock: Ok(day.clock.to_owned()),
                    day: Ok(day.known()),
                    ..known(&CASES[0], Side::Buy, reads)
                },
            }));
        }
        for case in CASES.iter().filter(|case| case.hide || !hide) {
            for (side, word) in [(Side::Buy, "buy"), (Side::Sell, "sell")] {
                let ask = known(case, side, reads);
                let name = format!("{word} {}", case.name);
                if hide {
                    all.extend(hidden(&name, &ask));
                } else {
                    all.push(Question {
                        name,
                        hidden: None,
                        standing: false,
                        ask,
                    });
                }
            }
        }
    }
    all
}

/// The question without an order, on each day and holding, then with each fact
/// not known.
fn standing(reads: &[BarsRead]) -> Vec<Question> {
    let holding = known(&CASES[1], Side::Buy, reads);
    let asked = |name: String, ask| Question {
        name,
        hidden: None,
        standing: true,
        ask,
    };
    let mut all: Vec<_> = (DAYS.iter())
        .map(|day| {
            let ask = LockAsk {
                clock: Ok(day.clock.to_owned()),
                day: Ok(day.known()),
                ..known(&CASES[0], Side::Buy, reads)
            };
            asked(format!("standing, {}", day.name), ask)
        })
        .collect();
    all.push(asked("standing, holding".to_owned(), holding.clone()));
    let without = hidden("standing, holding", &holding).into_iter();
    all.extend(
        (without.filter(|question| question.hidden.as_deref() != Some("price"))).map(|question| {
            Question {
                standing: true,
                ..question
            }
        }),
    );
    all
}

/// `ask` once for each fact it has, that one not known.
fn hidden(name: &str, ask: &LockAsk) -> Vec<Question> {
    fn hide<T>(fact: &mut Fact<T>) {
        *fact = Err(Missing::new(HIDDEN));
    }
    let mut all = Vec::new();
    let mut without = |fact: &str, leave_out: &dyn Fn(&mut LockAsk)| {
        let mut ask = ask.clone();
        leave_out(&mut ask);
        all.push(Question {
            name: format!("{name}, {fact} not known"),
            hidden: Some(fact.to_owned()),
            standing: false,
            ask,
        });
    };
    without("price", &|ask| hide(&mut ask.price));
    without("step", &|ask| hide(&mut ask.step));
    without("last", &|ask| hide(&mut ask.last));
    without("time", &|ask| hide(&mut ask.time));
    without("closing", &|ask| hide(&mut ask.closing));
    without("clock", &|ask| hide(&mut ask.clock));
    without("day", &|ask| hide(&mut ask.day));
    without("day.closes", &|ask| {
        if let Ok(day) = &mut ask.day {
            hide(&mut day.closes);
        }
    });
    without("account", &|ask| hide(&mut ask.account));
    without("account.closed", &|ask| {
        if let Ok(account) = &mut ask.account {
            hide(&mut account.closed);
        }
    });
    without("position", &|ask| hide(&mut ask.position));
    if matches!(ask.position, Ok(Some(_))) {
        without("position.stops", &|ask| {
            if let Ok(Some(position)) = &mut ask.position {
                hide(&mut position.stops);
            }
        });
    }
    without("orders", &|ask| hide(&mut ask.orders));
    if ask.orders.iter().flatten().next().is_some() {
        without("orders[0].price", &|ask| {
            if let Some(order) = ask.orders.iter_mut().flatten().next() {
                hide(&mut order.price);
            }
        });
    }
    for timeframe in ask.bars.keys().take(FRAMES_HIDDEN) {
        without(&format!("bars[\"{timeframe}\"]"), &|ask| {
            if let Some(bars) = ask.bars.get_mut(timeframe) {
                hide(bars);
            }
        });
    }
    all
}

/// Two contracts at [`PRICE`], everything known. A new order on a flat account
/// has no other order beside it.
fn known(case: &Case, side: Side, reads: &[BarsRead]) -> LockAsk {
    let Case { kind, held, .. } = *case;
    let (position, held_quantity) = match held {
        Held::Flat => (None, Decimal::ZERO),
        Held::SameSide => (Some(side), Decimal::TWO),
        Held::OtherSide => (Some(side.opposite()), Decimal::ONE),
    };
    let bare = kind == AskKind::Entry && held == Held::Flat;
    let beside = LockOrder {
        side,
        quantity: Decimal::ONE,
        price: Ok(Decimal::from(PRICE - 10 * sign(side))),
        stops: vec![stop(side, Decimal::ONE, STOP)],
    };
    LockAsk {
        kind,
        symbol: "SAMPLE".to_owned(),
        asset: Ok("SAMPLE".to_owned()),
        side,
        quantity: Decimal::TWO,
        step: Ok(Decimal::ONE),
        price: Ok(Decimal::from(PRICE)),
        stops: (case.stop.iter())
            .map(|away| stop(side, Decimal::TWO, *away))
            .collect(),
        last: Ok(Decimal::from(PRICE)),
        time: Ok(NOW_MS),
        position: Ok(position.map(|side| LockPosition {
            side,
            // The order against it closes one contract and opens the other.
            quantity: held_quantity,
            entry: Decimal::from(PRICE),
            stops: Ok(vec![stop(side, held_quantity, STOP)]),
        })),
        orders: Ok(if bare { Vec::new() } else { vec![beside] }),
        closing: Ok(0),
        clock: Ok(DAY.clock.to_owned()),
        day: Ok(DAY.known()),
        account: Ok(LockAccount {
            currency: "BRL".to_owned(),
            closed: Ok(Decimal::from(-24)),
            others: Vec::new(),
        }),
        bars: (reads.iter())
            .map(|read| (read.timeframe.clone(), Ok(bars(read))))
            .collect::<BTreeMap<_, _>>(),
    }
}

const fn sign(side: Side) -> i64 {
    match side {
        Side::Buy => 1,
        Side::Sell => -1,
    }
}

/// One stop for all of `quantity`, `away` points on the losing side.
fn stop(side: Side, quantity: Decimal, away: i64) -> LockStop {
    LockStop {
        quantity,
        price: Decimal::from(PRICE - away * sign(side)),
    }
}

/// As many bars as `read` asks for around [`PRICE`], the last one forming.
fn bars(read: &BarsRead) -> Vec<LockBar> {
    let forming = NOW_MS - NOW_MS.rem_euclid(read.interval_ms);
    (0..read.bars)
        .rev()
        .map(|back| {
            let back_ms = i64::try_from(back).unwrap_or(0) * read.interval_ms;
            let open_time = forming - back_ms;
            LockBar {
                bar: Bar {
                    open_time,
                    close_time: open_time + read.interval_ms - 1,
                    open: Decimal::from(PRICE - 20),
                    high: Decimal::from(PRICE + 50),
                    low: Decimal::from(PRICE - 50),
                    close: Decimal::from(PRICE),
                    buy_volume: Decimal::from(7),
                    sell_volume: Decimal::from(5),
                    trade_count: 12,
                },
                forming: back == 0,
                gap: false,
            }
        })
        .collect()
}
