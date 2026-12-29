use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use quantick_indicators::javascript::LIMITS;
use quantick_strategy::script_runtime::{ScriptFault, ScriptLimits, ScriptRuntime as _, TimeSpent};
use serde_json::{Value, json};

use super::{
    DEADLINE, LOCKS, MAX_CALL_DEADLINE, MAX_STUCK, OWN_THREAD_STUCK, RUNNING, STOP_GRACE, Stopping,
    StoppingThread, script_runtime,
};

/// A runaway every branch of which is a long builtin: fuel alone let it run
/// 39 s.
const JOINS: &str = "const a = Array(1 << 16).fill('ab'); while (true) { a.join(''); }";

/// The time a call that ran out of time measured; panics on any other answer.
fn measured(answer: Result<Value, ScriptFault>) -> TimeSpent {
    match answer {
        Err(ScriptFault::OutOfTime {
            measured: Some(time),
        }) => time,
        other => panic!("not a measured time out: {other:?}"),
    }
}

#[test]
fn a_runaway_inside_builtins_misses_the_deadline_and_stays_out_of_time() {
    let source = format!("function ok() {{ return 1; }} function spin() {{ {JOINS} }}");
    let mut script = script_runtime()
        .load(&source, LIMITS)
        .expect("the source loads");
    let start = Instant::now();
    let time = measured(script.call("spin", &Value::Null, LIMITS.fuel));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the tab waited {:?}",
        start.elapsed()
    );
    assert_eq!(
        measured(script.call("ok", &Value::Null, LIMITS.fuel)),
        time,
        "a script that missed stays out of time"
    );
}

/// The thread goes on to the call queued behind the load: unless it is told to
/// stop, that call has nobody to end it.
#[test]
fn a_load_that_ended_too_late_and_one_dropped_early_leave_no_thread_unwatched() {
    let source = format!("function spin() {{ {JOINS} }} // this test's own");
    let before = Instant::now();
    let mut late = LOCKS.start(&source, LIMITS).expect("a thread");
    let answer = late.answers.recv_timeout(Duration::from_secs(60));
    let (outbox, answers) = std::sync::mpsc::channel();
    outbox
        .send(answer.expect("it loads"))
        .expect("this end reads");
    late.answers = answers;
    late.send("spin", Value::Null, LIMITS.fuel).expect("queued");
    let fault = late.loaded(Some(before));
    assert!(matches!(fault, Err(ScriptFault::Late)), "{fault:?}");
    let told = |state: &AtomicU8| state.load(Ordering::SeqCst) != RUNNING;
    assert!(told(&late.state), "the runaway behind the load");
    // A load that cannot end before the drop; once told to stop it exits at
    // its next interrupt poll.
    let endless = ScriptLimits {
        fuel: u64::MAX,
        ..LIMITS
    };
    let dropped = LOCKS
        .start("while (true) {} // this test's dropped", endless)
        .expect("a thread");
    let state = Arc::clone(&dropped.state);
    drop(dropped);
    assert!(told(&state), "the load nobody waits for");

    // One that is loaded only waits for calls: its text may be begun again.
    let source = "function ok() { return 1; } // this test's second";
    let mut idle = LOCKS.start(source, LIMITS).expect("a thread");
    let answer = idle.answers.recv_timeout(Duration::from_secs(60));
    let (outbox, answers) = std::sync::mpsc::channel();
    outbox
        .send(answer.expect("it loads"))
        .expect("this end reads");
    idle.answers = answers;
    drop(idle);
    // Another test's stuck texts may leave no room for any, for a moment.
    let until = Instant::now() + Duration::from_secs(60);
    while let Err(refused) = LOCKS.load_ahead(source, LIMITS) {
        assert!(!refused.to_string().contains(OWN_THREAD_STUCK), "{refused}");
        assert!(Instant::now() < until, "{refused}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A call given n loads' fuel, such as a batch of n bars, gets n deadlines
/// of CPU time, up to the cap; CPU time never outruns the wall clock.
#[test]
fn a_call_gets_one_deadline_per_loads_fuel_up_to_the_cap() {
    let rows = [(1, DEADLINE), (5, 5 * DEADLINE), (65, MAX_CALL_DEADLINE)];
    for (loads, limit) in rows {
        let mut script = script_runtime()
            .load(&format!("function spin() {{ {JOINS} }}"), LIMITS)
            .expect("the source loads");
        let start = Instant::now();
        let time = measured(script.call("spin", &Value::Null, loads * LIMITS.fuel));
        assert_eq!(time.limit, limit, "{loads} loads' fuel");
        assert!(
            start.elapsed() >= limit,
            "{loads} loads' fuel: {:?}",
            start.elapsed()
        );
    }
}

/// A thread that never ends, told to stop `ago`.
fn stuck(stopping: &Stopping, source: &str, ago: Duration) {
    stopped(stopping, source, ago, false);
}

fn stopped(stopping: &Stopping, source: &str, ago: Duration, dropped: bool) {
    stopping.threads().push(StoppingThread {
        source: source.into(),
        since: Instant::now().checked_sub(ago).expect("a recent time"),
        state: Arc::default(),
        dropped,
    });
}

#[test]
fn a_load_dropped_a_moment_ago_holds_nothing_back_until_it_does_not_end() {
    for (ago, held) in [(Duration::ZERO, false), (STOP_GRACE, true)] {
        let stopping = Stopping::new();
        for text in ["a", "b", "c", "d"] {
            stopped(&stopping, text, ago, true);
        }
        assert_eq!(stopping.refusal("a").is_some(), held, "its own text");
        assert_eq!(stopping.refusal("e").is_some(), held, "another");
    }
}

#[test]
fn a_stuck_text_is_refused_alone_until_too_many_texts_are_stuck() {
    let stopping = Stopping::new();
    let refused = |source: &str| match stopping.room_for(source) {
        Ok(()) => None,
        Err(fault) => Some((fault.code(), fault.to_string())),
    };
    // Copies of one text are one stuck script.
    for _ in 0..=MAX_STUCK {
        stuck(&stopping, "a", STOP_GRACE);
    }
    let (code, words) = refused("a").expect("its own thread is stuck");
    assert_eq!(code, "JS_HOST");
    assert!(words.contains("this script"), "{words}");
    assert_eq!(refused("other"), None);
    for text in ["b", "c"] {
        stuck(&stopping, text, STOP_GRACE);
    }
    assert_eq!(refused("other"), None);
    stuck(&stopping, "d", STOP_GRACE);
    let (code, words) = refused("other").expect("too many");
    assert_eq!(code, "JS_HOST");
    assert!(words.contains("4 scripts"), "{words}");
}

/// A thread that ends soon after it was told to is no stuck one: the load
/// that follows it, such as a batch's next bar, waits for it.
#[test]
fn a_load_waits_for_a_thread_that_is_about_to_end() {
    let stopping = Stopping::new();
    stuck(&stopping, "a", Duration::ZERO);
    std::thread::scope(|scope| {
        let load = scope.spawn(|| stopping.room_for("a"));
        std::thread::sleep(Duration::from_millis(5));
        stopping.threads().clear();
        assert_eq!(load.join().expect("no panic"), Ok(()));
    });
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
                            super::STOPPING.threads().len()
                        )
                    });
                let start = Instant::now();
                let fault = script.call("spin", &Value::Null, LIMITS.fuel).err();
                let elapsed = start.elapsed().as_micros();
                println!("{row}: {elapsed} us, {fault:?}");
                // Lets an abandoned thread reach its next poll and end before
                // the next load; one stuck inside a single builtin may not.
                let waited = Instant::now();
                while !super::STOPPING.threads().is_empty()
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
    use std::time::{Duration, Instant};

    use quantick_chart::footprint_series::FootprintSeries;
    use quantick_engine::Bar;
    use quantick_engine::Side;
    use quantick_engine::bar_registry::BUILTIN_BARS;
    use quantick_engine::civil::CivilDate;
    use quantick_indicators::javascript::{JsScript, TEMPLATES};
    use quantick_indicators::{FootprintBar, IndicatorBar};
    use quantick_paper::PaperAccount;
    use quantick_paper::trading_lock::{ClockTime, LockHandle, LockRules, TradingLock};
    use quantick_session::error::SessionError;
    use quantick_session::paper::TabPaper;
    use quantick_session::script_draft::{
        self, Checked, Diagnostic, DraftInput, HistoricalClose, Marker,
    };
    use quantick_session::script_strategies::{
        ArmSpec, OrderQuantity, RepeatPolicy, ScriptArm, ScriptPlacement, ScriptReading,
        SignalAction, SignalOrder,
    };
    use quantick_session::strategies::{LiveClose, Print, TabStrategies};
    use quantick_strategy::runner::StrategyPort;
    use quantick_trading::ExitReason;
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
            spec: ArmSpec {
                action,
                ..ArmSpec::alarm(side)
            },
        };
        strategies.arm_script(request, Vec::new)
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
        let mut slots: Vec<usize> = (rings_with_poc(strategies, port, bars).into_iter())
            .map(|(slot, _)| slot)
            .collect();
        slots.dedup();
        slots
    }

    /// Close each of `bars` in turn; each ring as its slot and its text.
    fn rings_with_poc<P: StrategyPort>(
        strategies: &mut TabStrategies<u32>,
        port: &mut P,
        bars: &[(Bar, Option<Decimal>)],
    ) -> Vec<(usize, String)> {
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
            let rings = answer.rings.into_iter();
            rang.extend(rings.map(|(_, ring)| (slot, ring.alert.title)));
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

    /// Armed live after warming on the tape's bricks up to its first mark,
    /// as `script.enable` warms on the chart's bars, the POC flip rings on
    /// the rest exactly where `script.check` marks it.
    #[test]
    fn an_alarm_armed_after_its_warmup_rings_where_its_check_marks() {
        let dir = ScratchDir::new("js-check-agrees");
        let bricks = bricks_with_poc();
        let marks = check(&history(), POC_FLIP, RepeatPolicy::OncePerBar)
            .expect("checks")
            .markers;
        let split = marks.iter().map(|mark| mark.slot).min().expect("it rings");
        assert!(split > 0, "the first flip reads a warmed brick");
        for side in [Side::Buy, Side::Sell] {
            let expected: Vec<usize> = (marks.iter())
                .filter(|mark| mark.side == side)
                .map(|mark| mark.slot - split)
                .collect();
            assert!(!expected.is_empty(), "{side:?}: the tape flips");
            let mut strategies = TabStrategies::default();
            let request = ScriptArm {
                pane_id: PANE,
                script: "renko_poc_flip.js",
                source: POC_FLIP,
                runtime: Some(script_runtime()),
                spec: ArmSpec::alarm(side),
            };
            let warmup = bricks[..split].to_vec();
            (strategies.arm_script(request, || warmup)).expect("the example arms");
            let mut account = account(&dir, LockRules::default());
            let mut port = TabPaper::new(&mut account);
            warmed_up(&mut strategies, &mut port);
            let rang = run_with_poc(&mut strategies, &mut port, &bricks[split..]);
            assert_eq!(rang, expected, "{side:?}");
        }
    }

    /// Evaluate until every armed script's warm-up, run on its own thread,
    /// is in.
    fn warmed_up<P: StrategyPort>(strategies: &mut TabStrategies<u32>, port: &mut P) {
        let started = Instant::now();
        while strategies
            .script_readings()
            .iter()
            .any(|script| script.warming_up)
        {
            assert!(started.elapsed() < Duration::from_secs(30), "warms up");
            std::thread::sleep(Duration::from_millis(2));
            let print = Print {
                events: &[],
                now_ms: 0,
            };
            let _ =
                strategies.evaluate(&[PANE], port, print, |_, _| true, |_, _, _| None, |_| None);
        }
    }

    /// The tape's bricks as a check reads the chart's closed bars.
    fn history() -> Vec<HistoricalClose> {
        (bricks_with_poc().into_iter().enumerate())
            .map(|(slot, (bar, poc))| HistoricalClose {
                close: LiveClose { bar, poc, slot },
                region: None,
            })
            .collect()
    }

    fn check(
        history: &[HistoricalClose],
        source: &str,
        repeat: RepeatPolicy,
    ) -> Result<Checked, Vec<Diagnostic>> {
        script_draft::check(DraftInput {
            id: "check.js",
            source,
            placement: ScriptPlacement::<u32>::Anywhere,
            history,
            runtime: Some(script_runtime()),
            repeat,
        })
    }

    /// The tape's bricks, repeated to the 500 bars a save reads.
    fn save_history() -> Vec<HistoricalClose> {
        let bricks = history();
        let mut bars: Vec<_> = bricks.iter().cloned().cycle().take(500).collect();
        for (slot, sample) in bars.iter_mut().enumerate() {
            sample.close.slot = slot;
        }
        bars
    }

    /// A save runs every template over all its bars, and a throw on the
    /// newest is refused with its line. A script that loops long on each bar
    /// is let through after the bars its cap covers.
    #[test]
    fn a_save_checks_a_light_script_in_full_and_stops_a_slow_one_at_its_cap() {
        let history = save_history();
        let save = |source: &str| script_draft::check_save(source, &history, script_runtime());
        for (role, source) in TEMPLATES {
            let checked = save(source).unwrap_or_else(|error| panic!("{role}: {error}"));
            assert_eq!(checked.bars, history.len(), "{role}");
        }
        let late = "indicator('late');\nstate.n = (state.n ?? 0) + 1;\nif (state.n === 500) throw new Error('late');";
        assert_eq!(save(late).expect_err("throws").line, Some(3));
        let slow = "indicator('slow');\nlet x = 0;\nfor (let i = 0; i < 20000; i++) x += Math.sqrt(i);\nplot(x, 'p');";
        let bars = save(slow).expect("a slow source saves").bars;
        assert!((4..100).contains(&bars), "{bars} bars ran");
    }

    /// Heavy work done once, on the first bar, is more than that bar's own
    /// fuel and less than the call of 64 bars a chart puts it in: it runs on
    /// a chart, so it saves.
    #[test]
    fn a_script_heavy_on_its_first_bar_alone_still_saves() {
        let source = "indicator('once');\nif (!isNaN(close[0]) && !state.sum) {\n  state.sum = 1;\n  for (let i = 0; i < 100000; i++) state.sum += Math.sqrt(i);\n}\nplot(state.sum ?? 0, 'p');";
        let history = save_history();
        let bars: Vec<IndicatorBar> = (history.iter())
            .map(|sample| IndicatorBar::from(&sample.close.bar))
            .collect();
        let mut chart = JsScript::load(script_runtime(), source).expect("loads");
        chart
            .run(&bars, &serde_json::Value::Null, |_| {})
            .expect("a chart runs it");
        script_draft::check_save(source, &history, script_runtime()).expect("saves");
    }

    /// Every template checks clean on the tape; the alarm's rings thin out
    /// under each repeat rule, side by side.
    #[test]
    fn a_check_runs_each_template_and_counts_rings_under_each_repeat_rule() {
        let history = history();
        for (role, source) in TEMPLATES {
            let checked = check(&history, source, RepeatPolicy::OncePerBar)
                .unwrap_or_else(|errors| panic!("{role}: {errors:?}"));
            assert_eq!(checked.bars, history.len(), "{role}");
        }
        let sma = check(&history, TEMPLATES[0].1, RepeatPolicy::OncePerBar).expect("checks");
        assert_eq!(sma.plots[0].title, "SMA");
        let drawn = history.len().saturating_sub(19);
        assert_eq!(
            sma.plots[0].drawn,
            drawn,
            "drawn from the 20th of {} bricks",
            history.len()
        );
        let alarm = TEMPLATES[1].1;
        let every = check(&history, alarm, RepeatPolicy::OncePerBar)
            .expect("checks")
            .markers;
        assert!(every.len() > 4, "the tape flips often: {}", every.len());
        let slots = |markers: &[Marker], side: Side| -> Vec<usize> {
            (markers.iter())
                .filter(|marker| marker.side == side)
                .map(|marker| marker.slot)
                .collect()
        };
        let once = check(&history, alarm, RepeatPolicy::Once)
            .expect("checks")
            .markers;
        let quiet = (check(&history, alarm, RepeatPolicy::QuietBars { bars: 5 }))
            .expect("checks")
            .markers;
        let mut thinned = 0;
        for side in [Side::Buy, Side::Sell] {
            let all = slots(&every, side);
            assert_eq!(slots(&once, side), all[..1], "{side:?}: only the first");
            let mut expected: Vec<usize> = Vec::new();
            for slot in &all {
                if expected.last().is_none_or(|last| slot - last > 5) {
                    expected.push(*slot);
                }
            }
            assert_eq!(
                slots(&quiet, side),
                expected,
                "{side:?}: five quiet bars after each ring"
            );
            thinned += all.len() - expected.len();
        }
        assert!(thinned > 0, "the tape rings inside five bars at least once");
    }

    /// A syntax error and a throw read `CODE line N: what. Fix: how.`
    #[test]
    fn a_check_names_the_code_the_line_and_the_fix() {
        let history = history();
        let rows = [
            ("syntax", "indicator('x');\nconst = ;", "JS_SYNTAX line 2: "),
            ("throw", "indicator('x');\nnull.f();", "JS_THROWN line 2: "),
        ];
        for (name, source, start) in rows {
            let errors = check(&history, source, RepeatPolicy::OncePerBar).expect_err(name);
            let text = errors[0].to_string();
            assert!(
                text.starts_with(start) && text.contains(". Fix: "),
                "{name}: {text}"
            );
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
                // Fuel stops it, or on a loaded machine the wall-clock deadline first (#2105).
                "JS_OUT_OF_",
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

    /// `up_close.js` trades a contiguous recorded tape on the paper account,
    /// exiting by both legs, and the same tape gives the same trades.
    #[test]
    fn the_javascript_up_close_trades_the_same_tape_the_same_way() {
        const TAPE: &str =
            include_str!("../../stores/tests/fixtures/win_2026_09_22_approved_tape.csv");
        let trades = quantick_engine::fixture::parse_trades(TAPE).expect("the tape parses");
        let order = SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: Decimal::from(15),
            gain: Decimal::from(15),
        });
        let closed_trades = |script: (&str, &str)| {
            let dir = ScratchDir::new(script.0);
            let mut account = account(&dir, LockRules::default());
            account.seed(&trades[0]);
            account.set_bot_listening(true);
            let mut strategies = TabStrategies::default();
            arm(&mut strategies, script, order).expect(script.0);
            let mut builder = BUILTIN_BARS.parse("tick:20").expect("a bar spec").build();
            let (mut closed, mut slot) = (Vec::new(), 0);
            for trade in &trades {
                account.on_trade(trade);
                closed.clear();
                builder.push_into(trade, &mut closed);
                for bar in &closed {
                    strategies.queue_closed(PANE, bar, None, slot, true);
                    slot += 1;
                }
                let events = account.drain_bot_events();
                let now_ms = u64::try_from(trade.timestamp_ms).expect("a recent time");
                let mut port = TabPaper::new(&mut account);
                let print = Print {
                    events: &events,
                    now_ms,
                };
                let _ = strategies.evaluate(
                    &[PANE],
                    &mut port,
                    print,
                    |_, _| true,
                    |_, _, _| None,
                    |_| None,
                );
            }
            account.session_trades().to_vec()
        };
        let first = closed_trades(("up_close.js", UP_CLOSE));
        for exit in [ExitReason::StopLoss, ExitReason::TakeProfit] {
            let hit = first.iter().any(|trade| trade.exit_reason == exit);
            assert!(hit, "the tape never exits by {exit:?}: {first:?}");
        }
        assert_eq!(closed_trades(("up_close_again.js", UP_CLOSE)), first);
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

#[test]
fn a_detached_job_runs_off_the_calling_thread() {
    let (sent, ran) = std::sync::mpsc::channel();
    let caller = std::thread::current().id();
    script_runtime().detach(Box::new(move || {
        let _ = sent.send(std::thread::current().id());
    }));
    let on = ran
        .recv_timeout(Duration::from_secs(10))
        .expect("the job ran");
    assert_ne!(on, caller, "the warm-up never holds the caller's frame");
}

#[test]
fn a_job_no_thread_starts_for_runs_here_but_never_for_a_watched_lock() {
    for (engine, runs) in [(&super::SCRIPTS, true), (&super::LOCKS, false)] {
        let (sent, ran) = std::sync::mpsc::channel();
        let job = Box::new(move || sent.send(()).expect("it is awaited"));
        super::detach_by(job, engine.in_line, |_| {
            Err(std::io::Error::other("no thread"))
        });
        assert_eq!(ran.try_recv().is_ok(), runs);
    }
}
