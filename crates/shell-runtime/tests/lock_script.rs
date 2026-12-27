//! Lock scripts on the real engine: the "Candle risk" lock answers its table,
//! a fact that is not known never reads as allowed, nothing is remembered from
//! one question to the next, and only a place that takes a lock loads one.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use quantick_engine::{Bar, Side};
use quantick_indicators::InputValue;
use quantick_indicators::javascript::{
    AskKind, BarsRead, JS_LOCK, JsError, JsIndicator, JsScript, LockAnswer, LockAsk, LockBar,
    LockDay, LockOrder, LockPosition, LockScript, LockStop, Missing,
};
use quantick_shell_runtime::scripts::script_runtime;
use quantick_strategy::script::Script;
use rust_decimal::Decimal;

const CANDLE_RISK: &str = include_str!("fixtures/candle_risk.js");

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
        side: Side::Buy,
        quantity: points(quantity),
        step: Ok(Decimal::ONE),
        price: Ok(points(100_000)),
        stops: Vec::new(),
        last: Ok(points(100_000)),
        time: Ok(5 * 60_000 + 30_000),
        position: Ok(None),
        orders: Ok(Vec::new()),
        closing: Ok(0),
        day: Ok(LockDay {
            date: "2026-12-28".to_owned(),
            result: points(-120),
            lost: points(200),
            best: points(80),
            losing_streak: 1,
        }),
        bars: BTreeMap::from([("1m".to_owned(), Ok(candles))]),
    }
}

fn sell(quantity: i64, away: i64) -> LockAsk {
    LockAsk {
        side: Side::Sell,
        ..buy(quantity, away)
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
        Ok(LockAnswer::Warn(why)) => format!("warn: {why}"),
        Ok(LockAnswer::Trim { quantity, reason }) => format!("trim {quantity}: {reason}"),
        Ok(LockAnswer::Refuse(why)) => format!("refuse: {why}"),
        Err(error) => format!("fault {error}"),
    }
}

#[test]
fn the_candle_risk_lock_answers_its_table() {
    let mut lock = load(CANDLE_RISK);
    let declared = lock.declaration();
    assert_eq!(declared.title, "Candle risk");
    assert_eq!(
        declared.reads,
        [BarsRead {
            timeframe: "1m".to_owned(),
            interval_ms: 60_000,
            bars: 5
        }]
    );
    let inputs: Vec<_> = (declared.inputs.iter())
        .map(|input| (input.name(), input.default_value()))
        .collect();
    assert_eq!(
        inputs,
        [
            ("Contracts in the total", InputValue::Int(2)),
            ("Most points, each contract", InputValue::Float(250.0)),
            ("Most points, a single contract", InputValue::Float(400.0)),
        ]
    );

    let mut formed = buy(2, 200);
    if let Some(Ok(candles)) = formed.bars.get_mut("1m") {
        candles[5].bar.low = points(99_700);
    }
    let unknown_stop = {
        let mut question = holding(buy(1, 100), 1, 100);
        if let Ok(Some(position)) = &mut question.position {
            position.stops = Err(Missing::new("an order is in doubt"));
        }
        question
    };
    let bare = {
        let mut question = holding(buy(1, 100), 2, 100);
        if let Ok(Some(position)) = &mut question.position {
            position.stops = Ok(vec![LockStop {
                quantity: Decimal::ONE,
                price: points(99_900),
            }]);
        }
        question
    };
    let resting = LockAsk {
        orders: Ok(vec![LockOrder {
            side: Side::Buy,
            quantity: Decimal::ONE,
            price: Ok(points(99_900)),
            stops: vec![LockStop {
                quantity: Decimal::ONE,
                price: points(99_500),
            }],
        }]),
        ..buy(1, 100)
    };
    let crowded = LockAsk {
        price: Ok(points(100_001)),
        ..resting.clone()
    };
    let reversing = |quantity| LockAsk {
        side: Side::Sell,
        ..holding(buy(quantity, 300), 1, 100)
    };
    let sell_resting = |question: LockAsk| LockAsk {
        orders: Ok(vec![LockOrder {
            side: Side::Sell,
            quantity: Decimal::ONE,
            price: Ok(points(100_600)),
            stops: vec![LockStop {
                quantity: Decimal::ONE,
                price: points(100_700),
            }],
        }]),
        ..question
    };
    let closing = |closing| LockAsk {
        closing,
        ..LockAsk {
            side: Side::Sell,
            ..holding(buy(1, 450), 1, 100)
        }
    };
    let far = "refuse: risk too high: the stop is 450 points away, over 400 for a single contract";
    let four: Vec<_> = (2..6)
        .map(|at| candle(at, 99_900, 100_001, at == 5))
        .collect();
    let mut lost = sell(1, 100);
    lost.position = Err(Missing::new(
        "the broker cannot say now, as it is not connected",
    ));

    let rows = [
        ("2 contracts at the limit", buy(2, 250), "nothing"),
        (
            "2 contracts over it",
            buy(2, 251),
            "trim 1: the stop is 251 points away: sending 1 of 2",
        ),
        ("1 contract at its limit", buy(1, 400), "nothing"),
        (
            "1 contract over it",
            buy(1, 401),
            "refuse: risk too high: the stop is 401 points away, over 400 for a single contract",
        ),
        (
            "2 contracts, neither fits",
            buy(2, 401),
            "refuse: risk too high: the stop is 401 points away, over 400 for a single contract",
        ),
        (
            "adding what is left of the total",
            holding(buy(1, 100), 1, 400),
            "nothing",
        ),
        (
            "adding more than is left",
            holding(buy(1, 101), 1, 400),
            "refuse: risk too high: the stop is 101 points away and only 100 points are left of 500",
        ),
        (
            "adding 2, one fits",
            holding(buy(2, 60), 1, 400),
            "trim 1: the stop is 60 points away: sending 1 of 2",
        ),
        ("the resting order counts, within", resting, "nothing"),
        (
            "the resting order counts, beyond",
            crowded,
            "refuse: risk too high: the stop is 101 points away and only 100 points are left of 500",
        ),
        ("a sell at the limit", sell(2, 250), "nothing"),
        (
            "a sell over it",
            sell(2, 251),
            "trim 1: the stop is 251 points away: sending 1 of 2",
        ),
        (
            "a sell that adds beyond",
            holding(sell(1, 101), 1, 400),
            "refuse: risk too high: the stop is 101 points away and only 100 points are left of 500",
        ),
        (
            "the forming candle holds the low",
            formed,
            "trim 1: the stop is 300 points away: sending 1 of 2",
        ),
        (
            "four candles",
            with_candles(buy(1, 100), four),
            "refuse: cannot measure the risk, candles not known: only 4 of the 5 bars it reads are there yet",
        ),
        (
            "position not known",
            lost,
            "refuse: cannot measure the risk, position not known: the broker cannot say now, as it is not connected",
        ),
        (
            "stop of the held position not known",
            unknown_stop,
            "refuse: the stop of the open position is not known: an order is in doubt",
        ),
        (
            "a held contract without a stop",
            bare,
            "refuse: the open position has contracts without a stop",
        ),
        ("only closing", reversing(1), "nothing"),
        (
            "only closing, past the candles",
            LockAsk {
                price: Ok(points(101_000)),
                ..reversing(1)
            },
            "nothing",
        ),
        ("a close already on its way", closing(Ok(1)), far),
        (
            "closes on their way not known",
            closing(Err(Missing::new("no link"))),
            far,
        ),
        (
            "another order may close it first",
            sell_resting(closing(Ok(0))),
            "refuse: risk too high: the stop is 450 points away and only 400 points are left of 500",
        ),
        (
            "an order of the other side changes nothing",
            sell_resting(buy(1, 450)),
            far,
        ),
        (
            "nor for two",
            sell_resting(buy(2, 251)),
            "trim 1: the stop is 251 points away: sending 1 of 2",
        ),
        (
            "closing 1 and opening 2",
            reversing(3),
            "trim 2: the stop is 300 points away: sending 2 of 3",
        ),
    ];
    // Twice over one script, the second time backwards: the same answers.
    for (row, question, expected) in rows.iter().chain(rows.iter().rev()) {
        assert_eq!(told(lock.ask(question)), *expected, "{row}");
    }

    lock.set_inputs(&[
        InputValue::Int(1),
        InputValue::Float(50.0),
        InputValue::Float(60.0),
    ]);
    assert_eq!(told(lock.ask(&buy(1, 60))), "nothing", "the inputs set");
    assert!(
        matches!(lock.ask(&buy(1, 61)), Ok(LockAnswer::Refuse(_))),
        "past the inputs set"
    );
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
        ("ask.closing > 0", "ask.closing"),
        ("ask.position.side === 'buy'", "ask.position"),
        ("Number(ask.position?.quantity ?? 0) > 1", "ask.position"),
        ("ask.position.stops.length === 0", "ask.position"),
        ("({ ...ask.position }).quantity > 1", "ask.position"),
        ("ask.day.lost > 100", "ask.day"),
        ("ask.day.losingStreak === 3", "ask.day"),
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
        ("{ deny: 'a' }", &two, "answered { deny }"),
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
            "lock('x', {}, () => {}); input.source('s', 'close');",
            "JS_THROWN",
            "input.source() is not for a lock",
        ),
        (
            "lock('x', {}, () => {}); close[0];",
            "JS_THROWN",
            "a lock has no `close` of its own",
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

/// Charts, alarms, strategies and the editor's check load through these, and
/// none takes a lock.
#[test]
fn a_lock_is_refused_wherever_a_script_over_bars_is_loaded() {
    let runtime = script_runtime();
    let words = "JS_LOCK: a lock() answers about one order; this place takes an indicator() or a strategy()";
    let refused = JsScript::load(runtime, CANDLE_RISK).err().expect("no lock");
    assert_eq!(
        (refused.code, refused.to_string().as_str()),
        (JS_LOCK, words)
    );
    let chart = JsIndicator::load(runtime, CANDLE_RISK)
        .err()
        .expect("no lock");
    assert_eq!(chart.to_string(), words);
    let armed = Script::open("candle_risk.js", CANDLE_RISK, Some(runtime)).expect_err("no lock");
    assert!(armed.to_string().contains(words), "{armed}");
}

/// What one question costs, for the record. Run on a release build:
/// `cargo test --release -p quantick-shell-runtime --test lock_script -- --ignored --nocapture`
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_one_question() {
    let mut lock = load(CANDLE_RISK);
    let known = holding(buy(1, 100), 1, 400);
    let lost = LockAsk {
        position: Err(Missing::new("the broker cannot say")),
        ..buy(2, 250)
    };
    for (row, question) in [("known", &known), ("position not known", &lost)] {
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
