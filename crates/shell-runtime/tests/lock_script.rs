//! Lock scripts on the real engine: a fact that is not known never reads as
//! allowed, nothing is remembered from one question to the next, and only a place
//! that takes a lock loads one.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::{
    AskKind, DAY_CLOSES, ENTRY_RISK_LOCK, JS_LOCK, JsError, JsIndicator, JsScript, LOCK_TEMPLATE,
    LockAnswer, LockAsk, LockBar, LockClose, LockDay, LockOrder, LockPosition, LockScript,
    LockStop, Missing, Samples,
};
use quantick_indicators::{InputDetails, InputSpec, InputValue, Looser};
use quantick_shell_runtime::scripts::script_runtime;
use quantick_strategy::script::Script;
use rust_decimal::Decimal;

fn points(value: i64) -> Decimal {
    Decimal::from(value)
}

fn decimal(text: &str) -> Decimal {
    text.parse().expect("a decimal")
}

fn load(source: &str) -> LockScript {
    LockScript::load(script_runtime(), source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn ask(source: &str, question: &LockAsk) -> Result<LockAnswer, JsError> {
    load(source).ask(question)
}

/// A one-minute candle spanning `low` to `high`.
fn candle(minute: i64, low: i64, high: i64, forming: bool) -> LockBar {
    LockBar {
        bar: Bar {
            open_time: minute * 60_000,
            close_time: minute * 60_000 + 59_000,
            open: points(low),
            high: points(high),
            low: points(low),
            close: points(high),
            buy_volume: points(7),
            sell_volume: points(5),
            trade_count: 12,
        },
        forming,
        gap: false,
    }
}

/// `count` closes, each -60 and a position of its own, the last at 12:00.
fn closes(count: usize) -> Vec<LockClose> {
    let close = |at: usize| LockClose {
        time: format!("{:02}:30", at * 11 / count),
        until: "12:00".to_owned(),
        result: points(-60),
        day_result: (0..=at).map(|_| points(-60)).sum(),
        position_result: points(-60),
    };
    (0..count).map(close).collect()
}

/// `quantity` bought at 100,000 with an account that is flat, and five candles
/// whose lows are `away` points or less below the price. The farthest low is
/// the oldest one's; the one before it, which no lock asked for, is far lower.
fn buy(quantity: i64, away: i64) -> LockAsk {
    let near = 100_000 - away.min(10);
    let candles = vec![
        candle(0, 1, 200_000, false),
        candle(1, 100_000 - away, 100_000 + away, false),
        candle(2, near, 100_001, false),
        candle(3, near, 100_001, false),
        candle(4, near, 100_001, false),
        candle(5, near, 100_001, true),
    ];
    LockAsk {
        kind: AskKind::Entry,
        symbol: "WINZ26".to_owned(),
        asset: Ok("WIN".to_owned()),
        side: Side::Buy,
        quantity: points(quantity),
        step: Ok(Decimal::ONE),
        price: Ok(points(100_000)),
        stops: Vec::new(),
        last: Ok(points(100_000)),
        time: Ok(5 * 60_000 + 30_000),
        clock: Ok("12:00".to_owned()),
        position: Ok(None),
        orders: Ok(Vec::new()),
        closing: Ok(0),
        day: Ok(LockDay {
            date: "2026-12-28".to_owned(),
            result: points(-120),
            lost: points(200),
            best: points(80),
            losing_streak: 1,
            closes: Ok(closes(2)),
        }),
        bars: BTreeMap::from([("1m".to_owned(), Ok(candles))]),
    }
}

/// `question` with `quantity` already held from 100,000, their stop `risk`
/// points away on the losing side.
fn holding(question: LockAsk, quantity: i64, risk: i64) -> LockAsk {
    let stop = match question.side {
        Side::Buy => 100_000 - risk,
        Side::Sell => 100_000 + risk,
    };
    let position = LockPosition {
        side: question.side,
        quantity: points(quantity),
        entry: points(100_000),
        stops: Ok(vec![LockStop {
            quantity: points(quantity),
            price: points(stop),
        }]),
    };
    LockAsk {
        position: Ok(Some(position)),
        ..question
    }
}

fn with_candles(question: LockAsk, candles: Vec<LockBar>) -> LockAsk {
    LockAsk {
        bars: BTreeMap::from([("1m".to_owned(), Ok(candles))]),
        ..question
    }
}

/// The answer as one line: the kind, the quantity of a trim, and the words.
fn told(answer: Result<LockAnswer, JsError>) -> String {
    match answer {
        Ok(LockAnswer::Nothing) => "nothing".to_owned(),
        Ok(LockAnswer::Warn(why, _)) => format!("warn: {why}"),
        Ok(LockAnswer::Trim { quantity, reason }) => format!("trim {quantity}: {reason}"),
        Ok(LockAnswer::Refuse(why, _)) => format!("refuse: {why}"),
        Err(error) => format!("fault {error}"),
    }
}

/// `question` with ten one-minute candles, the lowest and the highest of the
/// last five `away` points from 100,000.
fn ten_candles(question: LockAsk, away: i64) -> LockAsk {
    let candles = (0..10).map(|at| {
        let away = if at == 6 { away } else { 1 };
        candle(at, 100_000 - away, 100_000 + away, at == 9)
    });
    with_candles(question, candles.collect())
}

/// What the simulator always knows and a broker may not, and the sizes of a
/// market traded in parts; the rules themselves are asked about real orders in
/// `workspace_runtime_tests/entry_risk_script_tests.rs`.
#[test]
fn the_entry_risk_lock_lets_nothing_unknown_grow_the_risk() {
    let why = || Missing::new("no link");
    let near = |quantity| ten_candles(buy(quantity, 1), 100);
    let held = |stops| {
        let mut question = holding(near(1), 1, 100);
        if let Ok(Some(position)) = &mut question.position {
            position.stops = stops;
        }
        question
    };
    // A sell of one over one held, 450 points under the high.
    let closing = |closing, orders| LockAsk {
        side: Side::Sell,
        closing,
        orders,
        ..ten_candles(holding(buy(1, 1), 1, 100), 450)
    };
    let sell_resting = |price| LockOrder {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price,
        stops: Vec::new(),
    };
    let gapped = |at: usize| {
        let mut question = near(1);
        if let Some(Ok(candles)) = question.bars.get_mut("1m") {
            candles[at].gap = true;
        }
        question
    };
    // Two held; the stops they have, nearest last.
    let two_held = |stops: &[(i64, i64)]| {
        let mut question = holding(near(2), 2, 100);
        if let Ok(Some(position)) = &mut question.position {
            let stop = |&(quantity, away): &(i64, i64)| LockStop {
                quantity: points(quantity),
                price: points(100_000 - away),
            };
            position.stops = Ok(stops.iter().map(stop).collect());
        }
        question
    };
    let parts = |quantity: &str, step| LockAsk {
        quantity: decimal(quantity),
        step,
        ..ten_candles(buy(1, 1), 300)
    };
    let far = "refuse: risk too high: the high of the last 5 candles is 450 points away, over 400";
    let rows = [
        (
            "position not known",
            LockAsk {
                position: Err(why()),
                ..near(1)
            },
            "refuse: the position is not known: no link",
        ),
        (
            "the position's stops not known",
            held(Err(why())),
            "refuse: the stop of the position is not known: no link",
        ),
        (
            "a part of the position without a stop",
            held(Ok(Vec::new())),
            "refuse: the position has contracts without a stop, so its risk is not known",
        ),
        (
            "one of two held has a stop",
            two_held(&[(1, 100)]),
            "refuse: the position has contracts without a stop, so its risk is not known",
        ),
        (
            "a whole stop behind a nearer one for each contract",
            two_held(&[(2, 200), (2, 100)]),
            "trim 1: risk too high: the stop already set is 200 points away, with 300 of 500 points left to risk",
        ),
        (
            "adding 2 with a stop for one takes the ladder's stops away",
            LockAsk {
                stops: vec![LockStop {
                    quantity: Decimal::ONE,
                    price: points(99_990),
                }],
                ..ten_candles(two_held(&[(1, 10), (1, 10)]), 240)
            },
            "refuse: risk too high: the low of the last 5 candles is 240 points away, with 20 of 500 points left to risk",
        ),
        (
            "resting orders not known",
            LockAsk {
                orders: Err(why()),
                ..near(1)
            },
            "refuse: the resting orders are not known: no link",
        ),
        (
            "an order on its way without a price",
            LockAsk {
                side: Side::Sell,
                orders: Ok(vec![sell_resting(Err(why()))]),
                ..near(1)
            },
            "refuse: the price of an order on its way is not known: no link",
        ),
        (
            "price not known",
            LockAsk {
                price: Err(why()),
                ..near(1)
            },
            "refuse: the price is not known: no link",
        ),
        (
            "candles not known",
            LockAsk {
                bars: BTreeMap::from([("1m".to_owned(), Err(why()))]),
                ..near(1)
            },
            "refuse: the last candles are not known: no link",
        ),
        (
            "data lost in one of the last five",
            gapped(5),
            "refuse: the low of the last 5 candles is not known: the feed lost data in them",
        ),
        ("data lost before them", gapped(4), "nothing"),
        ("it only closes", closing(Ok(0), Ok(Vec::new())), "nothing"),
        (
            "it only closes, past the candles",
            LockAsk {
                price: Ok(points(101_000)),
                ..closing(Ok(0), Ok(Vec::new()))
            },
            "nothing",
        ),
        (
            "past the candles, its own stop for one of two",
            LockAsk {
                price: Ok(points(99_800)),
                stops: vec![LockStop {
                    quantity: Decimal::ONE,
                    price: points(99_700),
                }],
                ..near(2)
            },
            "refuse: its price is already past 99900, the low of the last 5 candles: give it a stop of its own",
        ),
        (
            "a close already on its way",
            closing(Ok(1), Ok(Vec::new())),
            far,
        ),
        (
            "closes on their way not known",
            closing(Err(why()), Ok(Vec::new())),
            far,
        ),
        (
            "it only closes, beside another order that may",
            closing(Ok(0), Ok(vec![sell_resting(Ok(points(100_600)))])),
            "nothing",
        ),
        (
            "it only closes, the resting orders not known",
            closing(Ok(0), Err(why())),
            "nothing",
        ),
        (
            "a market traded in tenths",
            parts("1.5", Ok(decimal("0.1"))),
            "trim 1: risk too high: the low of the last 5 candles is 300 points away, over 250",
        ),
        (
            "a step not known counts as one",
            parts("1.5", Err(why())),
            "trim 1: risk too high: the low of the last 5 candles is 300 points away, over 250",
        ),
        ("less than one", parts("0.5", Err(why())), "nothing"),
    ];
    let mut lock = load(ENTRY_RISK_LOCK);
    let inputs = lock.declaration().inputs.iter();
    let defaults: Vec<_> = inputs
        .map(|input| (input.name(), input.default_value()))
        .collect();
    assert_eq!(
        defaults,
        [
            ("candles", InputValue::Int(5)),
            ("minutes", InputValue::Int(1)),
            ("full", InputValue::Float(2.0)),
            ("most", InputValue::Float(250.0)),
            ("alone", InputValue::Float(1.0)),
            ("mostAlone", InputValue::Float(400.0)),
            ("pause", InputValue::Int(15)),
            ("seconds", InputValue::Int(10)),
        ]
    );
    for (row, question, expected) in rows {
        assert_eq!(told(lock.ask(&question)), expected, "{row}");
    }
}

/// Each way of using a fact without checking it is a fault that names it and
/// says why, never an order let go.
#[test]
fn a_fact_that_is_not_known_stops_a_lock_that_uses_it() {
    let why = || Missing::new("the reason");
    let question = LockAsk {
        step: Err(why()),
        price: Err(why()),
        last: Err(why()),
        time: Err(why()),
        clock: Err(why()),
        position: Err(why()),
        orders: Err(why()),
        closing: Err(why()),
        day: Err(why()),
        bars: BTreeMap::from([("1m".to_owned(), Err(why()))]),
        ..buy(1, 100)
    };
    let rows = [
        ("ask.price - 5 > 0", "ask.price"),
        ("ask.price < 5", "ask.price"),
        ("Number(ask.price) > 5", "ask.price"),
        ("`${ask.price}` === ''", "ask.price"),
        ("Number(ask.price.toString()) > 5", "ask.price"),
        ("ask.price.length > 5", "ask.price"),
        ("ask.price[0] === '9'", "ask.price"),
        ("ask.position.toString() === ''", "ask.position"),
        ("ask.orders[499]", "ask.orders"),
        ("ask.orders[700]", "ask.orders"),
        ("Object.values(ask.orders).length > 1", "ask.orders"),
        (
            "[ask.orders].flat().some((order) => order.quantity > 1)",
            "ask.orders",
        ),
        (
            "Object.values(ask.bars).flat().filter((bar) => bar.gap).length > 5",
            "ask.bars[\"1m\"]",
        ),
        (
            "(() => { for (const at in ask.orders) if (ask.orders[at].quantity > 0) return true; })()",
            "ask.orders",
        ),
        ("ask.last == 5", "ask.last"),
        ("ask.step * 2 > 1", "ask.step"),
        ("ask.time + 1 > 1", "ask.time"),
        ("ask.clock >= '12:00'", "ask.clock"),
        ("ask.closing > 0", "ask.closing"),
        ("ask.position.side === 'buy'", "ask.position"),
        ("Number(ask.position?.quantity ?? 0) > 1", "ask.position"),
        ("ask.position.stops.length === 0", "ask.position"),
        ("({ ...ask.position }).quantity > 1", "ask.position"),
        ("ask.day.lost > 100", "ask.day"),
        ("ask.day.losingStreak === 3", "ask.day"),
        ("ask.day.closes.length > 0", "ask.day"),
        ("ask.orders.length > 0", "ask.orders"),
        ("(ask.orders[0]?.quantity ?? 0) > 0", "ask.orders"),
        ("[...ask.orders].length > 0", "ask.orders"),
        ("[].concat(ask.orders)[0].quantity > 0", "ask.orders"),
        ("Array.from(ask.orders).length > 0", "ask.orders"),
        (
            "ask.orders.some((order) => order.quantity > 1)",
            "ask.orders",
        ),
        (
            "Math.min(...ask.bars['1m'].map((bar) => Number(bar.low))) < 5",
            "ask.bars[\"1m\"]",
        ),
        ("(ask.bars['1m'][4]?.low ?? 0) > 5", "ask.bars[\"1m\"]"),
    ];
    for (used, fact) in rows {
        let source = format!(
            "lock('unchecked', {{ bars: {{ '1m': 5 }} }}, (ask) => {{\n  if ({used}) return {{ refuse: 'over' }};\n}});"
        );
        let error = ask(&source, &question).expect_err(used);
        assert_eq!(
            (error.code, error.line),
            ("JS_THROWN", Some(2)),
            "{used}: {error}"
        );
        let expected = format!("{fact} is not known: the reason. Check {fact}.unknown");
        assert!(error.message.contains(&expected), "{used}: {error}");
    }
    // Checked, each says its reason; one nothing was given for says so.
    let given = "lock('t', { bars: { '1m': 1, '5m': 1 } }, (ask) => ({ warn: [ask.price, ask.position, ask.orders, ask.day, ask.bars['1m'], ask.bars['5m']].map((fact) => fact.unknown).join('; ') }));";
    assert_eq!(
        told(ask(given, &question)),
        "warn: the reason; the reason; the reason; the reason; the reason; this account has no bars of that timeframe"
    );
    // The closes alone, of a day that is known.
    let mut partial = buy(1, 100);
    if let Ok(day) = &mut partial.day {
        day.closes = Err(why());
    }
    for used in [
        "ask.day.closes.length > 0",
        "ask.day.closes.some((one) => one.dayResult < 0)",
        "ask.day.closes[0].until > '1'",
    ] {
        let source =
            format!("lock('t', {{}}, (ask) => {{ if ({used}) return {{ refuse: 'no' }}; }});");
        let error = ask(&source, &partial).expect_err(used);
        let expected = "ask.day.closes is not known: the reason";
        assert!(error.message.contains(expected), "{used}: {error}");
    }
    let result = "lock('t', {}, (ask) => ({ warn: 'at ' + ask.day.result }));";
    assert_eq!(told(ask(result, &partial)), "warn: at -120");
    // A stop or a price that is not known inside a fact that is.
    let mut inner = holding(buy(1, 100), 1, 100);
    if let Ok(Some(position)) = &mut inner.position {
        position.stops = Err(why());
    }
    let stops = "lock('t', {}, (ask) => { if (ask.position.stops.length === 0) return { refuse: 'none' }; });";
    let error = ask(stops, &inner).expect_err("the stops are not known");
    assert!(
        error.message.contains("ask.position.stops is not known"),
        "{error}"
    );
}

/// What the script reads, exactly: decimal text, the newest bar first, a flat
/// account as a strategy reads its own.
#[test]
fn a_question_reads_as_exact_decimals_newest_bar_first() {
    let say = |expression: &str, question: &LockAsk| {
        let source = format!(
            "lock('say', {{ bars: {{ '1m': 2 }} }}, (ask) => ({{ warn: String({expression}) }}));"
        );
        told(ask(&source, question))
    };
    let exact = LockAsk {
        price: Ok(decimal("125430.10")),
        quantity: decimal("0.00000001"),
        ..holding(buy(1, 100), 1, 30)
    };
    let rows = [
        ("typeof ask.price + ask.price", "string125430.1"),
        ("ask.quantity", "0.00000001"),
        (
            "[ask.kind, ask.symbol, ask.side, ask.time]",
            "entry,WINZ26,buy,330000",
        ),
        (
            "[ask.position.side, ask.position.quantity, ask.position.entry]",
            "buy,1,100000",
        ),
        (
            "[ask.position.stops[0].price, ask.position.stops[0].quantity]",
            "99970,1",
        ),
        (
            "ask.bars['1m'].map((bar) => [bar.time, bar.forming, bar.volume])",
            "300000,true,12,240000,false,12",
        ),
        (
            "[ask.day.date, ask.day.result, ask.day.lost, ask.day.losingStreak]",
            "2026-12-28,-120,200,1",
        ),
        (
            "ask.clock + ' ' + ask.day.closes.map((one) => [one.time, one.until, one.result, one.dayResult, one.positionResult])",
            "12:00 00:30,12:00,-60,-60,-60,05:30,12:00,-60,-120,-60",
        ),
        (
            "ta.lowest(ask.bars['1m'].map((bar) => Number(bar.low)), 2)",
            "99990",
        ),
        (
            "Object.isFrozen(ask.bars['1m'][0]) && Object.isFrozen(ask.position.stops)",
            "true",
        ),
    ];
    for (expression, expected) in rows {
        assert_eq!(
            say(expression, &exact),
            format!("warn: {expected}"),
            "{expression}"
        );
    }
    let flat = "[ask.position.side, ask.position.quantity, ask.position.entry, ask.position.stops.length, ask.stops.length]";
    assert_eq!(say(flat, &buy(1, 100)), "warn: flat,0,,0,0");
}

/// Everything but the four answers is a fault that says what was wrong.
#[test]
fn an_answer_that_is_none_of_the_four_is_a_fault() {
    let two = buy(2, 100);
    let stop = LockAsk {
        kind: AskKind::PositionStop,
        ..two.clone()
    };
    let coins = LockAsk {
        quantity: decimal("0.5"),
        step: Ok(decimal("0.001")),
        ..two.clone()
    };
    let no_step = LockAsk {
        step: Err(Missing::new("not declared")),
        ..two.clone()
    };
    let rows = [
        ("undefined", &two, "nothing"),
        ("{ warn: ' careful ' }", &two, "warn: careful"),
        ("{ refuse: 'no' }", &two, "refuse: no"),
        ("{ trim: 1, reason: 'half' }", &two, "trim 1: half"),
        ("{ trim: '1', reason: 'half' }", &two, "trim 1: half"),
        ("{ trim: 2, reason: 'all' }", &two, "trim 2: all"),
        ("{ trim: 0.25, reason: 'half' }", &coins, "trim 0.25: half"),
        ("{ trim: 1.5, reason: 'x' }", &no_step, "trim 1.5: x"),
        ("{ trim: '1_0', reason: 'x' }", &two, "is not a quantity"),
        ("{ trim: '+1', reason: 'x' }", &two, "is not a quantity"),
        (
            "{ trim: '2.0000000000000000000000000000000000001e0', reason: 'x' }",
            &two,
            "is not a quantity",
        ),
        (
            "{ trim: 1, reason: '\\u200b' }",
            &two,
            "`reason` has no words",
        ),
        ("{ trim: 0.0005, reason: 'x' }", &coins, "steps of 0.001"),
        (
            "{ trim: 1e-7, reason: 'x' }",
            &coins,
            "0.0000001, and this market",
        ),
        ("{ trim: 1.5, reason: 'x' }", &two, "steps of 1"),
        (
            "{ trim: 0, reason: 'x' }",
            &two,
            "trims to 0; answer { refuse }",
        ),
        ("{ trim: -1, reason: 'x' }", &two, "trims to -1"),
        (
            "{ trim: 3, reason: 'x' }",
            &two,
            "trims to 3, more than the 2 asked",
        ),
        (
            "{ trim: NaN, reason: 'x' }",
            &two,
            "NaN, which is not a quantity",
        ),
        (
            "{ trim: Infinity, reason: 'x' }",
            &two,
            "Infinity, which is not a quantity",
        ),
        (
            "{ trim: 'one', reason: 'x' }",
            &two,
            "one, which is not a quantity",
        ),
        ("{ trim: '', reason: 'x' }", &two, "is not a quantity"),
        (
            "{ trim: null, reason: 'x' }",
            &two,
            "`trim` must be the quantity to send",
        ),
        (
            "{ trim: 1, reason: 'x' }",
            &stop,
            "a stop has no quantity to trim",
        ),
        ("{ trim: 1, reason: '' }", &two, "`reason` has no words"),
        ("{ trim: 1 }", &two, "answered { trim }"),
        ("{ refuse: '  ' }", &two, "`refuse` has no words"),
        (
            "{ refuse: undefined }",
            &two,
            "`refuse` must be a sentence, not undefined",
        ),
        (
            "{ refuse: true }",
            &two,
            "`refuse` must be a sentence, not boolean",
        ),
        (
            "{ warn: 'a', refuse: 'b' }",
            &two,
            "answered { refuse, warn }",
        ),
        ("{ deny: 'a' }", &two, "answered { deny };"),
        (
            "{ trim: 1, reasn: 'a' }",
            &two,
            "line 1: the lock answered { reasn, trim }: the nearest name to `reasn` is `reason`;",
        ),
        ("ask.day", &two, "answered { best, closes, date"),
        ("{}", &two, "answered {  }"),
        ("null", &two, "answered null"),
        ("false", &two, "answered a boolean"),
        ("'refuse'", &two, "answered a string"),
        ("['refuse', 'x']", &two, "answered a list"),
        ("{ then() {} }", &two, "answered a promise"),
        ("(function* () {})()", &two, "answered {  }"),
    ];
    for (answer, question, expected) in rows {
        let source = format!("lock('t', {{}}, (ask) => ({answer}));");
        let told = told(ask(&source, question));
        assert!(told.contains(expected), "{answer}: {told}");
        let good = ["nothing", "warn", "refuse:", "trim "];
        let fault = !good.iter().any(|kind| expected.starts_with(kind));
        assert_eq!(
            told.starts_with("fault JS_LOCK_ANSWER"),
            fault,
            "{answer}: {told}"
        );
    }
    let long = ask("lock('t', {}, () => ({ refuse: 'é'.repeat(5000) }));", &two);
    assert_eq!(told(long), format!("refuse: {}…", "é".repeat(200)));
}

/// A name the question does not have stops the lock at its line, wherever it is
/// read, and says the nearest one it has.
#[test]
fn a_misspelt_field_stops_a_lock_and_names_the_nearest() {
    let known = holding(buy(1, 100), 1, 100);
    let known = LockAsk {
        orders: Ok(vec![LockOrder {
            side: Side::Buy,
            quantity: Decimal::ONE,
            price: Ok(points(99_900)),
            stops: Vec::new(),
        }]),
        ..known
    };
    let lost = LockAsk {
        price: Err(Missing::new("the reason")),
        position: Err(Missing::new("the reason")),
        orders: Err(Missing::new("the reason")),
        ..known.clone()
    };
    let rows = [
        (
            "ask.quantiy > 5",
            &known,
            "ask has no `quantiy`: the nearest name is `quantity`; it has answers, bars, clock, closing",
        ),
        ("ask.Side === 'buy'", &known, "nearest name is `side`"),
        (
            "ask.colour",
            &known,
            "ask has no `colour`; it has answers, bars",
        ),
        (
            "ask.position?.qantity > 5",
            &known,
            "ask.position has no `qantity`: the nearest name is `quantity`",
        ),
        (
            "(({ quantiy = 0 }) => quantiy > 5)(ask)",
            &known,
            "`quantity`",
        ),
        (
            "ask.position.stops[0].prize > 5",
            &known,
            "ask.position.stops[0] has no `prize`: the nearest name is `price`",
        ),
        (
            "ask.orders.some((order) => order.quantiy > 5)",
            &known,
            "ask.orders[0] has no `quantiy`",
        ),
        (
            "ask.orders.lenght > 5",
            &known,
            "ask.orders has no `lenght`: the nearest name is `length`",
        ),
        (
            "ask.orders.price > 5",
            &known,
            "ask.orders has no `price`: it is a list, so read an item of it, such as ask.orders[0].price",
        ),
        (
            "ask.day.loosingStreak > 5",
            &known,
            "nearest name is `losingStreak`",
        ),
        (
            "ask.day.closes.some((one) => one.dayresult < 0)",
            &known,
            "ask.day.closes[0] has no `dayresult`: the nearest name is `dayResult`",
        ),
        (
            "ask.bars['1m'].map((bar) => bar.hihg)[0] > 5",
            &known,
            "ask.bars[\"1m\"][0] has no `hihg`: the nearest name is `high`",
        ),
        (
            "ask.bars['5m']?.length > 5",
            &known,
            "ask.bars has no `5m`: it has only the timeframes lock() names in `bars`: 1m",
        ),
        (
            "ask.price.value > 5",
            &known,
            "a string (100000) has no `value`",
        ),
        (
            "ask.time.valeu > 5",
            &known,
            "a number (330000) has no `valeu`",
        ),
        (
            "ask.price.unknwon",
            &lost,
            "ask.price has no `unknwon`: the nearest name is `unknown`",
        ),
        (
            "ask.position.qantity > 5",
            &lost,
            "ask.position has no `qantity`: the nearest name is `quantity`",
        ),
        ("ask.orders.lenght > 5", &lost, "ask.orders has no `lenght`"),
    ];
    for (used, question, expected) in rows {
        let source = format!(
            "lock('misspelt', {{ bars: {{ '1m': 5 }} }}, (ask) => {{\n  if ({used}) return {{ refuse: 'over' }};\n}});"
        );
        let error = ask(&source, question).expect_err(used);
        assert_eq!(
            (error.code, error.line),
            ("JS_THROWN", Some(2)),
            "{used}: {error}"
        );
        assert!(error.message.contains(expected), "{used}: {error}");
    }

    // A short word with another letter is another word, and a start goes first.
    for (field, said) in [("size", "no `size`; it has"), ("stop", "is `stops`")] {
        let source = format!("lock('t', {{}}, (ask) => {{ ask.{field}; }});");
        let error = ask(&source, &known).expect_err(field);
        assert!(error.message.contains(said), "{field}: {error}");
    }

    // Asked on purpose, or a script's own: nothing stops.
    let fine = [
        "'quantiy' in ask || Object.hasOwn(ask, 'quantiy')",
        "ask.position.unknown || ask.stops.unknown || ask.price.unknown",
        "ask.orders[7]?.quantity || ask.price[40] || ask.orders[-1]",
        "({ ...ask }).quantiy",
        "ask.bars['1m'].filter((bar) => bar.gap).quantiy",
        "!JSON.stringify(ask).includes('WINZ26')",
        "!ask.hasOwnProperty('kind') || !(ask.orders instanceof Array) || !Array.isArray(ask.orders)",
        "ask.orders.concat([1]).length !== 2 || ask.orders.slice().flat().length !== 1",
        "(() => { for (const key in ask.orders) if (key !== '0') return true; })()",
        "Number(ask.price.replace('100000', '1').trim()) !== 1 || ask.time.toFixed(0) !== '330000'",
        "Array.from(ask.price).length !== 6 || `${ask.orders}` === ''",
    ];
    for used in fine {
        let source = format!(
            "lock('fine', {{ bars: {{ '1m': 5 }} }}, (ask) => {{ if ({used}) return {{ refuse: 'over' }}; }});"
        );
        assert_eq!(told(ask(&source, &known)), "nothing", "{used}");
    }
    let answer = "lock('t', {}, (ask) => {\n  // refues: is misspelt\n  if (ask.quantity > 5) return { warn: 'x' };\n  return { refues: 'no' };\n});";
    assert_eq!(
        told(ask(answer, &known)),
        "fault JS_LOCK_ANSWER line 4: the lock answered { refues }: the nearest name to `refues` is `refuse`; answer nothing, { warn }, { trim, reason } or { refuse }"
    );
}

/// The template an agent starts from faults at no sample, checks every fact it
/// uses, and shows the sending of fewer contracts and a refusal.
#[test]
fn the_lock_template_answers_every_sample() {
    let samples = load(LOCK_TEMPLATE).ask_samples();
    assert_eq!(samples.left, 0);
    let said: BTreeSet<String> = (samples.asked.into_iter())
        .map(|one| told(one.answer))
        .collect();
    assert_eq!(
        said.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "nothing",
            "refuse: the last candles are not known: script.check left it out",
            "refuse: the price is not known: script.check left it out",
            "trim 1: the stop is 50 points away, over 40: only 1 goes",
        ]
    );
    let far = told(ask(LOCK_TEMPLATE, &buy(1, 81)));
    assert_eq!(
        far,
        "refuse: risk too high: the stop is 81 points away, over 80"
    );
}

/// What `script.check` asks: every kind of order on both sides, then each fact
/// left out; a fact used unchecked is told apart from a fault of the script.
#[test]
fn the_samples_reach_each_branch_and_tell_what_stops_a_lock() {
    let asked = |source: &str| load(source).ask_samples();
    let faults = |samples: &Samples| -> Vec<String> {
        let faults = samples.asked.iter().filter(|one| one.unchecked.is_none());
        let faults = faults.filter_map(|one| Some(one.answer.as_ref().err()?.to_string()));
        faults.collect()
    };
    let candle = asked(ENTRY_RISK_LOCK);
    assert_eq!((faults(&candle).len(), candle.left), (0, 0), "{candle:?}");
    assert!(candle.asked.iter().all(|one| one.unchecked.is_none()));
    let known: Vec<_> = (candle.asked.iter())
        .map(|one| one.question.as_str())
        .filter(|question| !question.contains("not known"))
        .collect();
    assert_eq!(
        known,
        [
            "buy entry, flat",
            "sell entry, flat",
            "buy entry, adding",
            "sell entry, adding",
            "buy entry, against the position",
            "sell entry, against the position",
            "buy reprice, flat",
            "sell reprice, flat",
            "buy order_stop moved away, flat",
            "sell order_stop moved away, flat",
            "buy order_stop taken off, flat",
            "sell order_stop taken off, flat",
            "buy position_stop moved away",
            "sell position_stop moved away",
            "buy position_stop taken off",
            "sell position_stop taken off",
            "buy entry, flat, no close yet, 09:05",
            "buy entry, flat, a day in gain, 14:00",
            "buy entry, flat, a day in loss, 11:59",
            "buy entry, flat, a day in loss, 12:00",
            "buy entry, flat, up, down past 12:00, up again, 15:00",
            "buy entry, flat, a day in loss, 23:59",
            "buy entry, flat, the next day, 00:00",
        ]
    );
    // Misspelt where only one kind, side or position leads.
    for branch in [
        "ask.kind === 'position_stop' && ask.side === 'sell'",
        "ask.kind === 'order_stop' && ask.stops.length === 0",
        "ask.kind === 'position_stop' && ask.stops.length === 0",
        "ask.kind === 'position_stop' && ask.side === 'buy' && ask.stops[0]?.price - ask.position.stops[0].price < 0",
        "ask.kind === 'position_stop' && ask.side === 'sell' && ask.stops[0]?.price - ask.position.stops[0].price > 0",
        "ask.kind === 'reprice'",
        "ask.position.side === 'buy' && ask.side === 'sell'",
        "ask.position.side === 'flat'",
        "ask.day.unknown",
        "ask.day.closes.length === 0 && ask.clock === '00:00'",
        "ask.day.result > 0 && ask.day.closes.some((one) => one.dayResult < 0 && one.until >= '12:00')",
        "ask.day.result < 0 && ask.clock < '12:00'",
        "ask.day.result < 0 && ask.clock === '23:59'",
        "ask.day.result > 0 && ask.day.closes.every((one) => one.result > 0)",
        "!ask.day.unknown && ask.day.closes.unknown",
        "ask.orders.some((order) => order.price.unknown)",
        "ask.bars['1m'].unknown && ask.position.side === 'sell'",
    ] {
        let source = format!(
            "lock('t', {{ bars: {{ '1m': 5 }} }}, (ask) => {{\n  if ({branch} && ask.quantiy > 5) return {{ refuse: 'no' }};\n}});"
        );
        let found = faults(&asked(&source));
        assert!(!found.is_empty(), "{branch}");
        assert!(
            (found.iter()).all(|fault| fault.starts_with("JS_THROWN line 2: ")
                && fault.contains("the nearest name is `quantity`")),
            "{branch}: {found:?}"
        );
    }
    let unchecked = |source: &str| {
        let samples = asked(source);
        assert_eq!(faults(&samples), [""; 0], "{source}");
        let facts = samples.asked.into_iter().filter_map(|one| one.unchecked);
        facts
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    };
    let every = "lock('t', { bars: { '1m': 5, '5m': 2 } }, (ask) => { [ask.price, ask.step, ask.last, ask.time, ask.clock, ask.closing, ask.day.date, ask.day.closes.length, ask.position.side, ask.orders.length, ask.bars['1m'][0].low, ask.bars['5m'][0].low].map(String); ask.position.stops.length; ask.orders.map((order) => order.price - 1); });";
    assert_eq!(
        unchecked(every),
        [
            "bars[\"1m\"]",
            "bars[\"5m\"]",
            "clock",
            "closing",
            "day",
            "day.closes",
            "last",
            "orders",
            "orders[0].price",
            "position",
            "position.stops",
            "price",
            "step",
            "time"
        ]
    );
    let own = "lock('t', {}, (ask) => { if (ask.last.unknown) throw new Error('no last: ' + ask.last.unknown); });";
    assert_eq!(unchecked(own), ["last"], "stopped by its own hand");
    let runaway = asked("lock('t', {}, (ask) => { while (ask.kind === 'entry') {} });");
    assert_eq!(runaway.asked.len(), 1, "one that hangs is asked no more");
    assert!(runaway.left > 0);
    // Of many timeframes only the first eight are left out, one at a time.
    let count = |frames: u32| {
        let frames: String = (1..=frames).map(|at| format!("'{at}s': 1, ")).collect();
        let source = format!("lock('t', {{ bars: {{ {frames} }} }}, () => {{}});");
        asked(&source).asked.len()
    };
    assert_eq!(count(59), count(8));
}

/// Nothing a script keeps, by any road, reaches the next question.
#[test]
fn a_lock_remembers_nothing() {
    let question = buy(1, 100);
    let keeps = [
        "let n = 0;\nlock('t', {}, () => ({ warn: String(++n) }));",
        "lock('t', {}, () => ({ warn: String(globalThis.n = (globalThis.n ?? 0) + 1) }));",
        "globalThis.n = (globalThis.n ?? 0) + 1;\nlock('t', {}, () => ({ warn: String(n) }));",
        "lock('t', {}, () => ({ warn: String(Array.prototype.n = (Array.prototype.n ?? 0) + 1) }));",
        "lock('t', {}, () => ({ warn: String(lock.n = (lock.n ?? 0) + 1) }));",
        "}\nvar n = 0;\nfunction __quantickMore() {\nlock('t', {}, () => ({ warn: String(++n) }));\n}\nfunction __quantickBody() { __quantickMore();",
    ];
    for source in keeps {
        let mut lock = load(source);
        for at in 0..3 {
            assert_eq!(told(lock.ask(&question)), "warn: 1", "{source} #{at}");
        }
    }
    // A fault does not reach it either, nor does a load made ahead.
    let mut lock = load("lock('t', {}, (ask) => { while (ask.quantity === '9') {} });");
    let runaway = lock.ask(&buy(9, 100)).expect_err("a runaway");
    assert!(
        matches!(runaway.code, "JS_OUT_OF_FUEL" | "JS_OUT_OF_TIME"),
        "{runaway}"
    );
    lock.prepare().expect("loads again");
    assert_eq!(told(lock.ask(&question)), "nothing");
}

#[test]
fn a_lock_that_does_not_load_says_why() {
    let rows = [
        (
            "indicator('x');",
            "JS_DECLARATION",
            "takes a lock(); the script opens with indicator()",
        ),
        ("strategy('x');", "JS_DECLARATION", "opens with strategy()"),
        ("const a = 1;", "JS_DECLARATION", "does not open with lock("),
        ("lock('', {}, () => {});", "JS_THROWN", "the title must be"),
        (
            "lock('x', {});",
            "JS_THROWN",
            "the answer must be a function",
        ),
        (
            "lock('x', () => {});",
            "JS_THROWN",
            "options must be an object",
        ),
        (
            "lock('x', { candles: 5 }, () => {});",
            "JS_THROWN",
            "`candles` is not an option; use bars",
        ),
        (
            "lock('x', { data: ['events'] }, () => {});",
            "JS_THROWN",
            "`data` is not an option; use bars",
        ),
        (
            "lock('x', {}, () => {}); book.events;",
            "JS_THROWN",
            "book is not for a lock",
        ),
        (
            "lock('x', { bars: 5 }, () => {});",
            "JS_THROWN",
            "bars must be an object",
        ),
        (
            "lock('x', { bars: { '1 minute': 5 } }, () => {});",
            "JS_LOCK_READS",
            "is not a timeframe",
        ),
        (
            "lock('x', { bars: { '60s': 5 } }, () => {});",
            "JS_LOCK_READS",
            "is not a timeframe",
        ),
        (
            "lock('x', { bars: { '1m': 0 } }, () => {});",
            "JS_LOCK_READS",
            "1 to 500 bars",
        ),
        (
            "lock('x', { bars: { '1m': 2.5 } }, () => {});",
            "JS_LOCK_READS",
            "1 to 500 bars",
        ),
        (
            "lock('x', { bars: { '1m': 400, '5m': 101 } }, () => {});",
            "JS_LOCK_READS",
            "all timeframes together",
        ),
        (
            "lock('x', {}, () => {}); lock('y', {}, () => {});",
            "JS_THROWN",
            "declares itself once",
        ),
        (
            "indicator('x'); lock('y', {}, () => {});",
            "JS_THROWN",
            "declares itself once",
        ),
        (
            "lock('x', {}, () => {}); strategy('y');",
            "JS_THROWN",
            "declares itself once",
        ),
        (
            "input.int('n', 1); lock('x', {}, () => {});",
            "JS_THROWN",
            "comes after indicator(), strategy() or lock()",
        ),
        (
            "lock('x', {}, () => {}); plot(1, 'p');",
            "JS_THROWN",
            "plot() is not for a lock",
        ),
        (
            "lock('x', {}, () => {}); alert('a', { side: 'buy' });",
            "JS_THROWN",
            "alert() is not for a lock",
        ),
        (
            "lock('x', {}, () => {}); input.time('From', '9:30');",
            "JS_THROWN",
            "the default must be a time of day from \"00:00\" to \"23:59\"",
        ),
        (
            "lock('x', {}, () => {}); input.source('s', 'close');",
            "JS_THROWN",
            "input.source() is not for a lock",
        ),
        (
            "lock('x', {}, () => {}); close[0];",
            "JS_THROWN",
            "a lock has no `close` of its own",
        ),
        (
            "lock('x', {}, () => {}); input.int('n', 1, { key: 'a b' });",
            "JS_THROWN",
            "key must be 1 to 40 letters",
        ),
        (
            "lock('x', {}, () => {}); input.int('n', 1, { key: null });",
            "JS_THROWN",
            "key must be 1 to 40 letters",
        ),
        (
            "lock('x', {}, () => {}); input.int('a', 1); input.color('c', '#ff0000', { key: 'a' });",
            "JS_THROWN",
            "two inputs share the key a",
        ),
        (
            "indicator('x'); input.bool('b', true, { key: 'a' });",
            "JS_THROWN",
            "`key` is not an option; it takes none here",
        ),
        (
            "lock('x', {}, () => {}); input.int('n', 1, { key: 'a' }); input.int('m', 1, { key: 'a' });",
            "JS_THROWN",
            "two inputs share the key a",
        ),
        (
            "lock('x', {}, () => {}); input.int('n', 1, { looser: 'higher' });",
            "JS_THROWN",
            "looser must be \"up\" or \"down\"",
        ),
        (
            "lock('x', {}, () => {}); input.string('s', 'a', { looser: 'up' });",
            "JS_THROWN",
            "`looser` is not an option; use key, hint, perAsset",
        ),
        (
            "lock('x', {}, () => {}); input.bool('b', true, { unit: 'pts' });",
            "JS_THROWN",
            "`unit` is not an option",
        ),
        (
            "lock('x', {}, () => {}); input.float('f', 1, { unit: '' });",
            "JS_THROWN",
            "unit must be a text of 1 to 12 characters",
        ),
        (
            "lock('x', {}, () => {}); input.float('f', 1, { hint: 5 });",
            "JS_THROWN",
            "hint must be a text of 1 to 200",
        ),
        (
            "lock('x', {}, () => {}); input.float('f', 1, { perAsset: 'yes' });",
            "JS_THROWN",
            "perAsset must be true or false",
        ),
        ("lock('x', {}, async () => {});", "JS_SYNTAX", "`async`"),
    ];
    for (source, code, words) in rows {
        let error = LockScript::load(script_runtime(), source)
            .err()
            .unwrap_or_else(|| panic!("{source} loads"));
        assert_eq!(error.code, code, "{source}: {error}");
        assert!(error.message.contains(words), "{source}: {error}");
        assert_eq!(
            error.line.is_some(),
            code == "JS_THROWN" || code == "JS_SYNTAX",
            "{source}: {error}"
        );
    }
    // What only an answer reaches stops at the question, not before it.
    let late = [
        (
            "lock('x', {}, (ask) => { if (ask.price > high) return; });",
            "a lock has no `high` of its own",
        ),
        ("lock('x', {}, () => { footprint; });", "footprint is not"),
        ("lock('x', {}, () => { book.events; });", "book is not"),
        ("lock('x', {}, () => { events; });", "events is not"),
        ("lock('x', {}, () => { throw new Error('no'); });", "no"),
        (
            "lock('x', {}, () => { if (position?.quantity > 0) return; });",
            "a lock has no `position` of its own",
        ),
        ("lock('x', {}, () => { state.n = 1; });", "of undefined"),
        (
            "lock('x', {}, () => { alert('a', { side: 'buy' }); });",
            "alert() is not for a lock",
        ),
        (
            "lock('x', {}, () => { input.int('n', 1); });",
            "was not declared on the first run",
        ),
        (
            "lock('x', {}, (ask) => { ask.quantity = 1; });",
            "read-only",
        ),
        (
            "lock('x', {}, (ask) => { ta.crossover([ask.quantity, 1], 2); });",
            "is not a number; turn decimal text",
        ),
        (
            "lock('x', {}, () => { ta.atr(5); });",
            "ta.atr() is not for a lock",
        ),
        (
            "lock('x', {}, () => { if (barstate.isconfirmed) return; });",
            "barstate is not for a lock",
        ),
        (
            "lock('x', {}, (ask) => { ta.lowest([ask.quantity], 1); });",
            "is not a number; turn decimal text",
        ),
    ];
    for (source, words) in late {
        let error = ask(source, &buy(1, 100)).expect_err(source);
        assert_eq!(
            (error.code, error.line),
            ("JS_THROWN", Some(1)),
            "{source}: {error}"
        );
        assert!(error.message.contains(words), "{source}: {error}");
    }
}

/// What a script writes at length is cut, and an input that is no number stops
/// it instead of reading as 0.
#[test]
fn long_faults_are_cut_and_an_input_that_is_no_number_stops_a_lock() {
    let error = ask(
        "lock('x', {}, () => { throw new Error('e'.repeat(100000)); });",
        &buy(1, 100),
    )
    .expect_err("throws");
    assert_eq!(error.message.chars().count(), 501, "500 and an ellipsis");
    let mut lock = load(
        "lock('x', {}, (ask) => { if (ask.price < most) return { refuse: 'no' }; });\nconst most = input.float('Most', 5);",
    );
    lock.set_inputs(&[InputValue::Float(f64::NAN)]);
    let error = lock.ask(&buy(1, 100)).expect_err("no number");
    assert!(error.message.contains("not a finite number"), "{error}");
}

/// What an input says of itself is read, and its value goes by its key.
#[test]
fn an_input_is_read_by_its_key_and_says_what_it_is() {
    let mut lock = load(
        r#"lock("x", {}, () => ({ refuse: `${most} ${from} ${on} ${plain}` }));
const most = input.float("Most points", 5, { key: "most", unit: "pts", hint: "From the candle.", looser: "up", perAsset: true });
const from = input.time("From", "09:00", { key: "from", looser: "down" });
const on = input.bool("On", true, { looser: "down" });
const plain = input.string("Plain", "a");"#,
    );
    let declared = lock.declaration();
    let names: Vec<_> = declared.inputs.iter().map(InputSpec::name).collect();
    assert_eq!(names, ["most", "from", "On", "Plain"]);
    assert_eq!(declared.inputs[0].title(), "Most points");
    let said = |unit: Option<&str>, hint: Option<&str>, looser, per_asset| InputDetails {
        unit: unit.map(str::to_owned),
        hint: hint.map(str::to_owned),
        looser,
        per_asset,
    };
    assert_eq!(
        declared.details,
        [
            said(
                Some("pts"),
                Some("From the candle."),
                Some(Looser::Up),
                true
            ),
            said(None, None, Some(Looser::Down), false),
            said(None, None, Some(Looser::Down), false),
            said(None, None, None, false),
        ]
    );
    lock.set_inputs(&[
        InputValue::Float(7.5),
        InputValue::Str("10:00".to_owned()),
        InputValue::Bool(false),
        InputValue::Str("b".to_owned()),
    ]);
    assert_eq!(told(lock.ask(&buy(1, 100))), "refuse: 7.5 10:00 false b");
    // Their values go by position, so a key would promise what it does not do.
    let chart = "indicator('x'); plot(input.int('n', 1, { key: 'n' }), 'p');";
    let error = JsScript::load(script_runtime(), chart).err().expect("none");
    assert!(error.message.contains("`key` is not an option"), "{error}");
}

/// Charts, alarms, strategies and the editor's check load through these, and
/// none takes a lock.
#[test]
fn a_lock_is_refused_wherever_a_script_over_bars_is_loaded() {
    let runtime = script_runtime();
    let words = "JS_LOCK: a lock() answers about one order; this place takes an indicator() or a strategy()";
    let refused = JsScript::load(runtime, LOCK_TEMPLATE)
        .err()
        .expect("no lock");
    assert_eq!(
        (refused.code, refused.to_string().as_str()),
        (JS_LOCK, words)
    );
    let chart = JsIndicator::load(runtime, LOCK_TEMPLATE)
        .err()
        .expect("no lock");
    assert_eq!(chart.to_string(), words);
    let armed = Script::open("lock.js", LOCK_TEMPLATE, Some(runtime)).expect_err("no lock");
    assert!(armed.to_string().contains(words), "{armed}");
}

/// What `used` comes to in a lock asked what stands.
fn stands(used: &str) -> String {
    let source = format!("lock('t', {{ standing: true }}, (ask) => {{ {used} }});");
    told(load(&source).stands(&buy(1, 40), None).answer)
}

#[test]
fn what_stands_is_asked_without_an_order() {
    assert!(
        load("lock('t', { standing: true }, () => {});")
            .declaration()
            .standing
    );
    assert!(!load("lock('t', {}, () => {});").declaration().standing);
    let refused = LockScript::load(script_runtime(), "lock('t', { standing: 1 }, () => {});");
    let refused = refused.err().expect("no flag").to_string();
    assert!(
        refused.contains("standing must be true or false"),
        "{refused}"
    );
    for (used, said) in [
        ("return { warn: ask.kind };", "warn: standing"),
        (
            "return { refuse: `${ask.day.lost} lost` };",
            "refuse: 200 lost",
        ),
        (
            "if (ask.kind === 'position_stop' || ask.kind === 'order_stop') return; return { refuse: 'x' };",
            "refuse: x",
        ),
        ("", "nothing"),
    ] {
        assert_eq!(stands(used), said, "{used}");
    }
    // An order's field stops it, however it is used, and so does a trim.
    for field in ["side", "quantity", "price", "stops"] {
        for used in ["> 5", ".unknown", ".length === 0"] {
            let said = stands(&format!("if (ask.{field}{used}) return {{ refuse: 'x' }};"));
            assert!(
                said.contains(&format!("ask.{field} was read, and there is no order yet")),
                "{said}"
            );
        }
    }
    let said = stands("return { trim: 1, reason: 'less' };");
    assert!(said.contains("no order to trim yet"), "{said}");
    let said = stands("return ask.dya;");
    assert!(said.contains("`day`"), "a misspelt field: {said}");
}

/// The answer given back is `last`, made here by another text, so nothing ran.
#[test]
fn what_stands_is_asked_again_only_when_a_field_it_read_changed() {
    let lock = |says: &str| {
        let text = "lock('t', { standing: true }, (ask) => ({ warn: `NAME ${ask.day.lost}` }));";
        load(&text.replace("NAME", says))
    };
    let before = buy(1, 40);
    let last = lock("old").stands(&before, None);
    let mut other = before.clone();
    (other.clock, other.quantity, other.last) = (Ok("12:01".to_owned()), points(9), Ok(points(7)));
    let mut changed = before.clone();
    changed.day.as_mut().expect("a day").lost = points(300);
    for (ask, said) in [
        (&before, "warn: old 200"),
        (&other, "warn: old 200"),
        (&changed, "warn: new 300"),
    ] {
        assert_eq!(
            told(lock("new").stands(ask, Some(last.clone())).answer),
            said
        );
    }
}

/// What one question costs, for the record. Run on a release build:
/// `cargo test --release -p quantick-shell-runtime --test lock_script -- --ignored --nocapture`
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_one_question() {
    let started = std::time::Instant::now();
    let asked = load(LOCK_TEMPLATE).ask_samples().asked.len();
    println!("{asked} samples: {} ms", started.elapsed().as_millis());
    let known = holding(buy(1, 100), 1, 400);
    let lost = LockAsk {
        position: Err(Missing::new("the broker cannot say")),
        ..buy(2, 250)
    };
    let bars = (0..500).map(|at| candle(at, 99_900, 100_001, at == 499));
    let long = with_candles(known.clone(), bars.collect());
    let most = LOCK_TEMPLATE.replace("\"1m\": 5", "\"1m\": 500");
    let mut whole = known.clone();
    if let Ok(day) = &mut whole.day {
        day.closes = Ok(closes(DAY_CLOSES));
    }
    for (row, source, question) in [
        ("known", LOCK_TEMPLATE, &known),
        ("position not known", LOCK_TEMPLATE, &lost),
        ("500 bars", &most, &long),
        ("a day of the most closes", LOCK_TEMPLATE, &whole),
    ] {
        let mut lock = load(source);
        let (mut asks, mut loads) = (Vec::new(), Vec::new());
        for _ in 0..5_000 {
            let start = std::time::Instant::now();
            lock.ask(question).expect("answers");
            asks.push(start.elapsed().as_micros());
            let start = std::time::Instant::now();
            lock.prepare().expect("loads");
            loads.push(start.elapsed().as_micros());
        }
        for (what, mut times) in [("question", asks), ("load ahead", loads)] {
            times.sort_unstable();
            let at = |share: usize| times[(times.len() - 1) * share / 1000];
            println!(
                "{row}, {what}: median {} us, p99 {} us, worst {} us",
                at(500),
                at(990),
                at(1000)
            );
        }
    }
}

/// The question of a lock as the contract writes one, `with` in place of a field.
fn asks(beside: &str, with: &str) -> String {
    format!(
        "lock(\"Pause\", {{}}, (ask) => ({{ {beside}, question: Object.assign({{ \
         id: \"pause\", text: \"Pause for 15 minutes?\", seconds: 10, yes: \"Pause\", \
         no: \"Not now\", onYes: {{ pause: 15 }} }}, {with}) }}));"
    )
}

#[test]
fn a_lock_asks_beside_its_warning_or_its_refusal() {
    for (beside, refuses) in [("refuse: \"three\"", true), ("warn: \"three\"", false)] {
        let question = match ask(&asks(beside, "{}"), &buy(1, 5)) {
            Ok(LockAnswer::Refuse(why, question)) if refuses => (why, question),
            Ok(LockAnswer::Warn(why, question)) if !refuses => (why, question),
            other => panic!("{beside}: {other:?}"),
        };
        assert_eq!(question.0, "three");
        let question = question.1.expect("it asks");
        assert_eq!(question.on_yes.to_string(), "no new entries for 15 min");
    }
}

#[test]
fn a_wrong_question_is_a_fault_that_says_what_it_takes() {
    let refuse = "refuse: \"no\"";
    let rows = [
        (asks(refuse, "{ second: 5 }"), "nearest name is `seconds`"),
        (asks(refuse, "{ seconds: 2 }"), "3 to 30"),
        (asks(refuse, "{ seconds: \"5\" }"), "must be a number"),
        (asks(refuse, "{ no: undefined }"), "it is missing"),
        (asks(refuse, "{ onYes: {} }"), "{ pause: minutes }"),
        (
            asks(refuse, "{ onYes: { pause: 5, lockDay: true } }"),
            "{ pause: minutes }",
        ),
        (
            asks(refuse, "{ onYes: { pauze: 5 } }"),
            "nearest name is `pause`",
        ),
        (
            asks("trim: 1, reason: \"x\"", "{}"),
            "beside `warn` or `refuse`",
        ),
        (
            "lock(\"Q\", {}, () => ({ refuse: \"no\", question: \"Pause?\" }));".to_owned(),
            "`question` is string",
        ),
    ];
    for (source, says) in rows {
        let fault = told(ask(&source, &buy(2, 5)));
        assert!(fault.starts_with("fault"), "{source}: {fault}");
        assert!(fault.contains(says), "{source}: {fault}");
    }
}

#[test]
fn a_lock_reads_what_the_trader_answered_before() {
    use quantick_indicators::javascript::LockReply;
    use quantick_paper::plugin_api::notices::Reply;
    let source = "lock(\"Asked\", {}, (ask) => ({ \
                  warn: \"told \" + ask.answers.map((a) => a.id + a.answer + a.time).join() }));";
    let mut lock = load(source);
    assert_eq!(told(lock.ask(&buy(1, 5))), "warn: told");
    lock.tell_replies(&[LockReply {
        id: "pause".to_owned(),
        reply: Reply::No,
        time: "10:15".to_owned(),
    }]);
    assert_eq!(told(lock.ask(&buy(1, 5))), "warn: told pauseno10:15");
}
