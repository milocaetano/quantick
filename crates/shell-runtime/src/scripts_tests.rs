use std::num::NonZero;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use quantick_indicators::javascript::LIMITS;
use quantick_strategy::script_runtime::{ScriptFault, ScriptLimits};
use serde_json::{Value, json};

use super::script_runtime;

/// A runaway every branch of which is a long builtin: fuel alone let it run
/// 39 s.
const JOINS: &str = "const a = Array(1 << 16).fill('ab'); while (true) { a.join(''); }";

#[test]
fn a_runaway_inside_builtins_misses_the_deadline_and_stays_out_of_time() {
    let source = format!("function ok() {{ return 1; }} function spin() {{ {JOINS} }}");
    let mut script = script_runtime()
        .load(&source, LIMITS)
        .expect("the source loads");
    let start = Instant::now();
    assert_eq!(
        script.call("spin", &Value::Null, LIMITS.fuel),
        Err(ScriptFault::OutOfTime)
    );
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the tab waited {:?}",
        start.elapsed()
    );
    assert_eq!(
        script.call("ok", &Value::Null, LIMITS.fuel),
        Err(ScriptFault::OutOfTime),
        "a script that missed stays out of time"
    );
}

/// Busy threads take the script's core, not its deadline: a call that waits
/// for a core is no runaway.
#[test]
fn a_call_on_a_loaded_machine_is_not_out_of_time() {
    let stop = Arc::new(AtomicBool::new(false));
    let cores = thread::available_parallelism().map_or(4, NonZero::get);
    let busy: Vec<_> = (0..cores)
        .map(|_| {
            let stop = Arc::clone(&stop);
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    let source = "function work() { let n = 0; for (let i = 0; i < 2000; i++) n += i; return n; }";
    let answers: Vec<_> = (0..10)
        .map(|_| {
            let mut script = script_runtime().load(source, LIMITS)?;
            script.call("work", &Value::Null, LIMITS.fuel)
        })
        .collect();
    stop.store(true, Ordering::Relaxed);
    for thread in busy {
        thread.join().expect("the busy thread ends");
    }
    assert!(answers.iter().all(Result::is_ok), "{answers:?}");
}

/// The worst stop of a runaway under the hook limits, as the tab sees it,
/// for ADR 0005's record. Timing, not behaviour: run on a release build with
/// `cargo test --release -p quantick-shell-runtime -- --ignored --nocapture measure`.
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_the_worst_runaway_stop_under_the_hook_limits() {
    let bodies = [
        ("empty loop", "while (true) {}"),
        ("counter", "let n = 0; while (true) { n += 1; }"),
        (
            "function calls",
            "const f = (x) => x + 1; let n = 0; while (true) { n = f(n); }",
        ),
        (
            "string growth",
            "let s = ''; while (true) { s += 'x'; if (s.length > 4096) s = ''; }",
        ),
        (
            "array growth",
            "const a = []; while (true) { a.push({ n: a.length }); }",
        ),
        (
            "sort",
            "const a = []; for (let i = 0; i < 20000; i++) a.push((i * 7919) % 10007); while (true) { a.slice().sort((x, y) => x - y); }",
        ),
        (
            "regexp",
            "const r = /(a+)+b/; while (true) { r.test('aaaaaaaaaaaaaaaaaaaaaaaaaaaa'); }",
        ),
        (
            "one megabyte copies",
            "const s = 'x'.repeat(1 << 20); let n = 0; while (true) { n += (s + n).length; }",
        ),
        ("joins of 65,536 items", JOINS),
        (
            "deep regexp",
            "const r = /(a|a)*b/; const s = 'a'.repeat(28); while (true) { r.test(s); }",
        ),
        (
            "one long search",
            "const s = 'a'.repeat(1 << 20); s.indexOf('a'.repeat(1 << 19) + 'b');",
        ),
    ];
    for (row, body) in bodies {
        let source = format!("function spin() {{ {body} }}");
        let mut times: Vec<u128> = (0..3)
            .map(|_| {
                let mut script = script_runtime()
                    .load(&source, LIMITS)
                    .unwrap_or_else(|fault| {
                        panic!(
                            "{row}: {fault:?}, {} abandoned",
                            super::ABANDONED.load(std::sync::atomic::Ordering::SeqCst)
                        )
                    });
                let start = Instant::now();
                let fault = script.call("spin", &Value::Null, LIMITS.fuel).err();
                let elapsed = start.elapsed().as_micros();
                println!("{row}: {elapsed} us, {fault:?}");
                // Lets an abandoned thread reach its next poll and end before
                // the next load; one stuck inside a single builtin may not.
                let waited = Instant::now();
                while super::ABANDONED.load(std::sync::atomic::Ordering::SeqCst) > 0
                    && waited.elapsed() < Duration::from_secs(2)
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                elapsed
            })
            .collect();
        times.sort_unstable();
        println!(
            "{row}: p50 {} us, max {} us",
            times[times.len() / 2],
            times[times.len() - 1]
        );
    }
}

#[test]
fn the_shell_runtime_injects_a_working_engine() {
    let limits = ScriptLimits {
        fuel: 100,
        memory_bytes: 1024 * 1024,
    };
    let mut script = script_runtime()
        .load("function onBar(input) { return input.close; }", limits)
        .expect("the source loads");
    assert_eq!(
        script.call("onBar", &json!({ "close": "125430.5" }), LIMITS.fuel),
        Ok(json!("125430.5"))
    );
}

/// A real tape, its renko bricks, and JavaScript alarms and strategies armed
/// on them through the session's own path on the engine this crate injects.
mod on_a_tape {
    use quantick_chart::footprint_series::FootprintSeries;
    use quantick_engine::Bar;
    use quantick_engine::Side;
    use quantick_engine::bar_registry::BUILTIN_BARS;
    use quantick_engine::civil::CivilDate;
    use quantick_indicators::FootprintBar;
    use quantick_paper::PaperAccount;
    use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
    use quantick_session::error::SessionError;
    use quantick_session::paper::TabPaper;
    use quantick_session::script_strategies::{
        OrderQuantity, ScriptArm, ScriptPlacement, ScriptReading, SignalAction, SignalOrder,
    };
    use quantick_session::strategies::{Print, TabStrategies};
    use quantick_strategy::runner::StrategyPort;
    use rust_decimal::Decimal;

    use super::super::script_runtime;

    quantick_test_support::scratch!();

    const WIN_TAPE: &str = include_str!("../../engine/tests/fixtures/renko_win_50r_trades.csv");
    const THREE_UP: &str = include_str!("../tests/fixtures/three_up.js");
    const UP_CLOSE: &str = include_str!("../tests/fixtures/up_close.js");
    /// The model's second example, as written.
    const POC_FLIP: &str = include_str!("../tests/fixtures/renko_poc_flip.js");
    /// The bricks `three_up.js` rings on, one index a line.
    const THREE_UP_RINGS: &str = include_str!("../tests/fixtures/three_up_rings.txt");
    const PANE: u64 = 1;

    fn bricks() -> Vec<Bar> {
        bricks_with_poc().into_iter().map(|(bar, _)| bar).collect()
    }

    /// The tape's bricks, each with the point of control of its own trades.
    fn bricks_with_poc() -> Vec<(Bar, Option<Decimal>)> {
        let trades = quantick_engine::fixture::parse_trades(WIN_TAPE).expect("the tape parses");
        let mut builder = BUILTIN_BARS.parse("renko:50").expect("a bar spec").build();
        let mut footprints = FootprintSeries::new(Decimal::from(5));
        let (mut bricks, mut closed) = (Vec::new(), Vec::new());
        for (index, trade) in trades.iter().enumerate() {
            closed.clear();
            builder.push_into(trade, &mut closed);
            footprints.observe(trades.as_slice(), index, &closed);
            bricks.extend(closed.iter().cloned());
        }
        (bricks.into_iter().zip(footprints.closed()))
            .map(|(bar, footprint)| {
                let poc = FootprintBar::new(bar.clone(), Some(footprint)).poc;
                (bar, poc)
            })
            .collect()
    }

    fn arm(
        strategies: &mut TabStrategies<u32>,
        (script, source): (&str, &str),
        action: SignalAction,
    ) -> Result<ScriptReading<u32>, SessionError> {
        arm_side(strategies, (script, source), action, Side::Buy)
    }

    fn arm_side(
        strategies: &mut TabStrategies<u32>,
        (script, source): (&str, &str),
        action: SignalAction,
        side: Side,
    ) -> Result<ScriptReading<u32>, SessionError> {
        let request = ScriptArm {
            pane_id: PANE,
            script,
            source,
            runtime: Some(script_runtime()),
            side,
            place: ScriptPlacement::Anywhere,
            action,
        };
        strategies.arm_script(request, |_| Vec::new())
    }

    /// Close each of `bars` on the pane in turn; the indexes that rang.
    fn run<P: StrategyPort>(
        strategies: &mut TabStrategies<u32>,
        port: &mut P,
        bars: &[Bar],
    ) -> Vec<usize> {
        let bars: Vec<_> = bars.iter().map(|bar| (bar.clone(), None)).collect();
        run_with_poc(strategies, port, &bars)
    }

    fn run_with_poc<P: StrategyPort>(
        strategies: &mut TabStrategies<u32>,
        port: &mut P,
        bars: &[(Bar, Option<Decimal>)],
    ) -> Vec<usize> {
        let mut rang = Vec::new();
        for (slot, (bar, poc)) in bars.iter().enumerate() {
            strategies.queue_closed(PANE, bar, *poc, slot, true);
            let now_ms = u64::try_from(bar.close_time).expect("a recent time");
            let answer = strategies.evaluate(
                &[PANE],
                port,
                Print {
                    events: &[],
                    now_ms,
                },
                |_, _| true,
                |_, _, _| None,
                |_| None,
            );
            if !answer.alarms.is_empty() {
                rang.push(slot);
            }
        }
        rang
    }

    fn account(dir: &ScratchDir, rules: LockRules) -> PaperAccount {
        let lock = LockHandle::new(TradingLock::new(rules, None));
        lock.tell(0, CivilDate::from_ymd(2026, 10, 1), ClockTime::hm(10, 0));
        let mut account = PaperAccount::with_trades_dir(dir.join("paper"));
        account.set_symbol("WINV26");
        account.set_trading_lock(lock);
        account
    }

    fn reading(strategies: &TabStrategies<u32>, id: u64) -> ScriptReading<u32> {
        let readings = strategies.script_readings();
        let found = readings.into_iter().find(|reading| reading.id == id);
        found.expect("the instance is listed")
    }

    #[test]
    fn a_javascript_alarm_rings_on_the_same_bricks_every_run_beside_a_faulting_one() {
        let dir = ScratchDir::new("js-alarm");
        let bars = bricks();
        let golden: Vec<usize> = (THREE_UP_RINGS.lines())
            .map(|line| line.parse().expect("an index"))
            .collect();
        assert!(!golden.is_empty(), "the fixture rings");
        let runaway = "indicator('Stuck');\nif (!isNaN(close[0])) while (true) {}";
        for run_number in 1..=2 {
            let mut strategies = TabStrategies::default();
            let alarm = arm(
                &mut strategies,
                ("three_up.js", THREE_UP),
                SignalAction::Alarm,
            )
            .expect("the alarm arms");
            let stuck = arm(&mut strategies, ("stuck.js", runaway), SignalAction::Alarm)
                .expect("a runaway on bars still loads");
            let mut account = account(&dir, LockRules::default());
            let mut port = TabPaper::new(&mut account);
            let rang = run(&mut strategies, &mut port, &bars);
            assert_eq!(rang, golden, "run {run_number}");
            let stuck = reading(&strategies, stuck.id).disarm_reason;
            assert_eq!(
                stuck.as_deref(),
                Some("JS_OUT_OF_FUEL: the script ran out of fuel"),
                "run {run_number}"
            );
            let alarm = reading(&strategies, alarm.id);
            assert_eq!(alarm.disarm_reason, None, "run {run_number}");
        }
    }

    /// The model's POC flip alarm rings on the bricks a reference reading of
    /// the same rule names, for the side each instance hunts.
    #[test]
    fn the_poc_flip_example_rings_on_the_bricks_its_rule_names() {
        let dir = ScratchDir::new("js-poc-flip");
        let bricks = bricks_with_poc();
        let flips = |side: Side| -> Vec<usize> {
            (1..bricks.len())
                .filter(|&at| {
                    let ((bar, now), (_, before)) = (&bricks[at], &bricks[at - 1]);
                    let (Some(now), Some(before)) = (now, before) else {
                        return false;
                    };
                    let up = bar.close > bar.open;
                    match side {
                        Side::Sell => up && now < before,
                        Side::Buy => !up && now > before,
                    }
                })
                .collect()
        };
        for side in [Side::Buy, Side::Sell] {
            let expected = flips(side);
            assert!(!expected.is_empty(), "{side:?}: the tape flips");
            let mut strategies = TabStrategies::default();
            let armed = arm_side(
                &mut strategies,
                ("renko_poc_flip.js", POC_FLIP),
                SignalAction::Alarm,
                side,
            )
            .expect("the example arms");
            let mut account = account(&dir, LockRules::default());
            let mut port = TabPaper::new(&mut account);
            let rang = run_with_poc(&mut strategies, &mut port, &bricks);
            assert_eq!(rang, expected, "{side:?}");
            assert_eq!(reading(&strategies, armed.id).disarm_reason, None);
        }
    }

    #[test]
    fn a_javascript_strategy_order_reaches_the_paper_account_through_the_lock() {
        let dir = ScratchDir::new("js-strategy");
        let bars = bricks();
        let order = SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: Decimal::ZERO,
            gain: Decimal::ZERO,
        });
        let mut stop_rule = LockRules::default();
        stop_rule.stop.enabled = true;
        stop_rule.stop.max_points_per_contract = Decimal::from(100);
        // (row, lock rules, whether the entry reaches the account, the
        // instance's disarm reason)
        let rows = [
            ("no rule stands", LockRules::default(), true, None),
            (
                "the stop rule refuses an entry with no stop",
                stop_rule,
                false,
                Some("entry rejected"),
            ),
        ];
        for (row, rules, enters, reason) in rows {
            let mut strategies = TabStrategies::default();
            let armed = arm(&mut strategies, ("up_close.js", UP_CLOSE), order).expect(row);
            let mut account = account(&dir, rules);
            let trades = quantick_engine::fixture::parse_trades(WIN_TAPE).expect("the tape");
            account.seed(&trades[0]);
            let first_up = bars
                .iter()
                .position(|bar| bar.close > bar.open)
                .expect("an up brick");
            let mut port = TabPaper::new(&mut account);
            let _ = run(&mut strategies, &mut port, &bars[..=first_up]);
            assert_eq!(!account.is_flat(), enters, "{row}");
            let reading = reading(&strategies, armed.id);
            assert_eq!(reading.disarm_reason.as_deref(), reason, "{row}");
        }
    }

    #[test]
    fn a_script_that_does_not_load_is_refused_with_the_engines_reason() {
        let rows = [
            (
                "a syntax error",
                "indicator('x');\nconst a = {;",
                "JS_SYNTAX line 2",
            ),
            (
                "a runaway on the declaring run",
                "strategy('x');\nlet n = 0;\nwhile (true) {\n  n += 1;\n}",
                "JS_OUT_OF_FUEL: the script ran out of fuel",
            ),
            (
                "a throw before the declaration",
                "throw new Error('no declaration yet');",
                "JS_THROWN line 1",
            ),
            ("no declaration", "", "JS_DECLARATION"),
            (
                "an indicator asked to trade",
                "indicator('x');",
                "an alarm script: it rings and places no orders",
            ),
        ];
        let order = SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: Decimal::ZERO,
            gain: Decimal::ZERO,
        });
        for (row, source, needle) in rows {
            let mut strategies = TabStrategies::default();
            let refused = arm(&mut strategies, ("broken.js", source), order)
                .expect_err(row)
                .to_string();
            assert!(refused.contains(needle), "{row}: {refused}");
            assert!(strategies.script_readings().is_empty(), "{row}");
        }
    }
}

/// What a small hook call costs through the script's thread, for ADR 0005's
/// record. Run as the measurement above.
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_a_small_hook_call_through_its_thread() {
    let source = "function onBar(input) { return { state: { n: input.state.n + 1 }, up: input.close > input.open }; }";
    let mut script = script_runtime().load(source, LIMITS).expect("loads");
    let input = json!({ "state": { "n": 1 }, "open": "125430.5", "close": "125431.0" });
    let mut times: Vec<u128> = (0..100_000)
        .map(|_| {
            let start = Instant::now();
            script.call("onBar", &input, LIMITS.fuel).expect("answers");
            start.elapsed().as_nanos()
        })
        .collect();
    times.sort_unstable();
    println!(
        "a small hook call: p50 {} ns, p99 {} ns, max {} ns",
        times[times.len() / 2],
        times[times.len() * 99 / 100],
        times[times.len() - 1]
    );
}
