//! One script stuck inside a builtin beside healthy ones, and the one time
//! limit of all the locks asked about an order. Alone in its binary: a stuck
//! script keeps a core until its builtin is done.

#![allow(clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::{
    AskKind, DAY_CLOSES, JsError, JsScript, LOCK_TEMPLATE, LockAnswer, LockAsk, LockBar, LockClose,
    LockDay, LockScript, Missing, QUESTION_LIMIT, TEMPLATES, ask_together,
};
use quantick_shell_runtime::scripts::{lock_script_runtime, script_runtime};
use quantick_strategy::script::Script;
use rust_decimal::Decimal;

/// Runs for many seconds inside one search, which nothing ends.
const SEARCH: &str = "'a'.repeat(1.5e6).indexOf('a'.repeat(5e5) + 'b')";
const REFUSES: &str = "lock('Refuses', {}, () => ({ refuse: 'no' }));";
/// No test waits this long: a slow machine is no failure.
const AMPLE: Duration = Duration::from_secs(4);

fn lock(source: &str) -> LockScript {
    LockScript::load(lock_script_runtime(), source).unwrap_or_else(|error| panic!("{error}"))
}

/// Two bought at 100,000 while flat, with `count` one-minute bars.
fn question(count: i64) -> LockAsk {
    let known = Decimal::from(100_000);
    let bar = |at: i64| LockBar {
        bar: Bar {
            open_time: at * 60_000,
            close_time: at * 60_000 + 59_999,
            open: known,
            high: known,
            low: known - Decimal::TEN,
            close: known,
            buy_volume: Decimal::TEN,
            sell_volume: Decimal::ONE,
            trade_count: 11,
        },
        forming: at + 1 == count,
        gap: false,
    };
    LockAsk {
        kind: AskKind::Entry,
        symbol: "LOCKX".to_owned(),
        asset: Ok("LOCKX".to_owned()),
        side: Side::Buy,
        quantity: Decimal::TWO,
        step: Ok(Decimal::ONE),
        price: Ok(known),
        stops: Vec::new(),
        last: Ok(known),
        time: Ok(count * 60_000),
        clock: Err(Missing::new("not part of this test")),
        position: Ok(None),
        orders: Ok(Vec::new()),
        closing: Ok(0),
        day: Err(Missing::new("not part of this test")),
        account: Err(Missing::new("not part of this test")),
        bars: BTreeMap::from([("1m".to_owned(), Ok((0..count).map(bar).collect()))]),
    }
}

/// A day of `count` closes, down at noon and up since.
fn day(count: usize) -> LockDay {
    let one = |at: usize| LockClose {
        time: format!("{:02}:{:02}", 9 + at / 60, at % 60),
        until: format!("{:02}:{:02}", 9 + (at + 1) / 60, (at + 1) % 60),
        result: Decimal::new(125_375, 2),
        day_result: Decimal::new(-125_375, 2),
        position_result: Decimal::new(-250_625, 2),
    };
    LockDay {
        date: "2026-12-28".to_owned(),
        result: Decimal::ONE,
        lost: Decimal::ONE,
        best: Decimal::ONE,
        losing_streak: 1,
        closes: Ok((0..count).map(one).collect()),
    }
}

/// What `locks` answer together: the refusal, or the fault's code.
fn asked(locks: &mut [LockScript], limit: Duration) -> Vec<String> {
    let ask = question(5);
    let asked = locks.iter_mut().map(|lock| (lock, &ask)).collect();
    (ask_together(asked, limit, Instant::now).into_iter())
        .map(|(answer, _)| match answer {
            Ok(LockAnswer::Refuse(why, _)) => why,
            other => other.map_or_else(|fault| fault.code.to_owned(), |told| format!("{told:?}")),
        })
        .collect()
}

#[test]
fn a_stuck_script_stops_no_indicator_alarm_or_strategy() {
    let stuck = format!("indicator('Stuck');\nplot({SEARCH}, 'at');");
    let load = |source: &str| -> Result<(), JsError> {
        JsScript::load(script_runtime(), source).map(|_| ())
    };
    let codes: Vec<_> = (0..6)
        .map(|_| load(&stuck).expect_err("it never ends").code)
        .collect();
    assert_eq!(codes[0], "JS_OUT_OF_TIME");
    assert_eq!(codes[1..], ["JS_HOST"; 5], "its thread is still inside");
    for (name, source) in TEMPLATES {
        load(source).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    let strategy = "strategy('Healthy');\nalert('Long', { side: 'buy' });";
    Script::open("healthy.js", strategy, Some(script_runtime())).expect("it arms");
}

#[test]
fn a_stuck_lock_leaves_the_other_locks_their_answers() {
    let stuck = format!("lock('Stuck', {{}}, () => {{ if ({SEARCH} > 0) return; }});");
    let mut locks = [lock(REFUSES), lock(&stuck), lock(REFUSES)];
    assert_eq!(asked(&mut locks, AMPLE), ["no", "JS_OUT_OF_TIME", "no"]);
    for _ in 0..5 {
        for (at, lock) in locks.iter_mut().enumerate() {
            let code = lock.prepare().err().map(|fault| fault.code);
            assert_eq!(code, (at == 1).then_some("JS_HOST"), "lock {at}");
        }
        assert_eq!(asked(&mut locks, AMPLE), ["no", "JS_HOST", "no"]);
    }
}

#[test]
fn a_late_answer_is_dropped_and_the_next_question_is_answered() {
    let mut locks = [lock(REFUSES), lock("lock('Silent', {}, () => {});")];
    // Every answer is given after the question began.
    assert_eq!(asked(&mut locks, Duration::ZERO), ["JS_LATE"; 2]);
    let unprepared = asked(&mut locks, AMPLE);
    assert_eq!(unprepared, ["JS_HOST"; 2], "never loaded inside a question");
    for lock in &mut locks {
        lock.prepare().expect("the text is healthy");
    }
    assert_eq!(asked(&mut locks, AMPLE), ["no", "Nothing"]);
}

/// How long the locks of one order take together, and to be ready again. Run
/// on a release build, with as many busy threads beside it as `BUSY` says:
/// `BUSY=6 cargo test --release -p quantick-shell-runtime --test stuck_script -- --ignored --nocapture`
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_a_whole_question() {
    const FOR: Duration = Duration::from_secs(7);
    let busy: usize = std::env::var("BUSY").map_or(0, |busy| busy.parse().expect("a number"));
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..busy {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            });
        }
        let sizes = [
            (1, 5, 0),
            (16, 5, 0),
            (1, 5, DAY_CLOSES),
            (16, 5, DAY_CLOSES),
        ];
        for (count, bars, closes) in sizes.into_iter().chain([(4, 500, 0), (16, 100, 0)]) {
            let candle = LOCK_TEMPLATE;
            let candle = candle.replace("\"1m\": 5", &format!("\"1m\": {bars}"));
            // Every close is read, as a cutoff does.
            let reads = "if (!ask.day.unknown && ask.day.closes.some((one) => one.until >= '24' && Number(one.dayResult) < 0)) return;\n  ";
            let candle = candle.replacen("(ask) => {\n  ", &format!("(ask) => {{\n  {reads}"), 1);
            assert!(candle.contains(reads));
            let mut locks: Vec<_> = (0..count).map(|_| lock(&candle)).collect();
            let mut ask = question(bars);
            ask.day = Ok(day(closes));
            let (mut asks, mut loads) = (Vec::new(), Vec::new());
            let from = Instant::now();
            while from.elapsed() < FOR {
                let start = Instant::now();
                let together = locks.iter_mut().map(|lock| (lock, &ask)).collect();
                let answers = ask_together(together, AMPLE, Instant::now);
                asks.push(start.elapsed());
                for (answer, _) in answers {
                    answer.expect("a healthy lock answers");
                }
                let start = Instant::now();
                for lock in &mut locks {
                    let _ = lock.prepare();
                }
                loads.push(start.elapsed());
            }
            let late = asks.iter().filter(|took| **took > QUESTION_LIMIT).count();
            println!(
                "{count} locks, {bars} bars, {closes} closes, {busy} busy: {late} of {} past the limit",
                asks.len()
            );
            for (what, mut times) in [("question", asks), ("ready again", loads)] {
                times.sort_unstable();
                let at = |share: usize| times[(times.len() - 1) * share / 1000];
                let (median, p99, p999, worst) = (at(500), at(990), at(999), at(1000));
                println!(
                    "  {what}: median {median:?}, p99 {p99:?}, p99.9 {p999:?}, worst {worst:?}"
                );
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
}

/// A second order right after a first finds each lock's next engine begun, not
/// ready: it waits for the load within the one limit, and is answered.
#[test]
fn a_question_waits_for_the_load_begun_for_it_within_the_limit() {
    let throws = "lock('Throws', {}, () => { throw new Error('no'); });";
    // A text of its own: another test's late thread would refuse the load.
    let refuses = REFUSES.replace("Refuses", "Refuses ahead");
    let mut locks = [lock(&refuses), lock(throws)];
    for _ in 0..5 {
        for lock in &mut locks {
            lock.prepare_ahead().expect("a load is begun");
        }
        assert_eq!(asked(&mut locks, AMPLE), ["no", "JS_THROWN"]);
    }
    for lock in &mut locks {
        lock.prepare_ahead().expect("a load is begun");
    }
    assert_eq!(asked(&mut locks, Duration::ZERO), ["JS_LATE"; 2]);
    let stuck = format!("lock('Stuck ahead', {{}}, () => {{ if ({SEARCH} > 0) return; }});");
    let mut locks = [lock(&refuses), lock(&stuck)];
    assert_eq!(asked(&mut locks, AMPLE), ["no", "JS_OUT_OF_TIME"]);
    let begun = Instant::now();
    let refused = locks[1].prepare_ahead().expect_err("its thread is inside");
    assert_eq!(refused.code, "JS_HOST");
    locks[0].prepare_ahead().expect("a load is begun");
    assert!(begun.elapsed() < AMPLE, "it waits for nothing");
    assert_eq!(asked(&mut locks, AMPLE), ["no", "JS_HOST"]);

    // Known to be a lock, and no longer loading: the question says why.
    let declaration = locks[0].declaration().clone();
    let broken = "throw new Error('at the top');";
    let mut broken = [LockScript::declared(
        lock_script_runtime(),
        broken,
        declaration,
    )];
    broken[0].prepare_ahead().expect("a load is begun");
    assert_eq!(asked(&mut broken, AMPLE), ["JS_THROWN"]);
}
