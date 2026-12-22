use std::time::{Duration, Instant};

use quantick_indicators::javascript::LIMITS;
use quantick_strategy::script_runtime::{ScriptFault, ScriptLimits, TimeSpent};
use serde_json::{Value, json};

use super::{DEADLINE, MAX_CALL_DEADLINE, script_runtime};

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
        assert!(time.spent >= limit, "{loads} loads' fuel: {time}");
        assert!(
            start.elapsed() >= limit,
            "{loads} loads' fuel: {:?}",
            start.elapsed()
        );
    }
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
    use quantick_indicators::javascript::TEMPLATES;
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
            (strategies.arm_script(request, |_| warmup)).expect("the example arms");
            let mut account = account(&dir, LockRules::default());
            let mut port = TabPaper::new(&mut account);
            let rang = run_with_poc(&mut strategies, &mut port, &bricks[split..]);
            assert_eq!(rang, expected, "{side:?}");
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

    /// The Pine alarm the shipped `renko_poc_flip.js` replaces.
    const PINE_POC_FLIP: &str =
        include_str!("../../pine/tests/fixtures/alarms/renko_poc_flip.pine");
    const JS_POC_FLIP: &str = include_str!("../../ui-egui/scripts/renko_poc_flip.js");
    /// The Pine strategy `up_close.js` replaces: buys an up close while flat.
    const PINE_UP_CLOSE: &str = "//@version=5\n\
        indicator(\"Up close\")\n\
        alertcondition(close > open, title=\"Buy up\")\n\
        plot(close)\n";

    /// The shipped JavaScript flip rings on the bricks, sides and text the
    /// Pine flip did, on the same tape.
    #[test]
    fn the_javascript_poc_flip_rings_where_the_pine_one_did() {
        let dir = ScratchDir::new("poc-flip-parity");
        let bricks = bricks_with_poc();
        for side in [Side::Buy, Side::Sell] {
            let rings = |script: (&str, &str)| {
                let mut strategies = TabStrategies::default();
                arm_side(&mut strategies, script, SignalAction::Alarm, side).expect(script.0);
                let mut account = account(&dir, LockRules::default());
                let mut port = TabPaper::new(&mut account);
                rings_with_poc(&mut strategies, &mut port, &bricks)
            };
            let pine = rings(("renko_poc_flip.pine", PINE_POC_FLIP));
            assert!(!pine.is_empty(), "{side:?}: the tape flips");
            assert_eq!(rings(("renko_poc_flip.js", JS_POC_FLIP)), pine, "{side:?}");
        }
    }

    /// The one difference: a Pine alarm could be armed to trade, a
    /// JavaScript `indicator()` only rings; trading takes a `strategy()`.
    #[test]
    fn the_pine_flip_could_trade_and_the_javascript_flip_only_rings() {
        let order = SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: Decimal::ZERO,
            gain: Decimal::ZERO,
        });
        let mut strategies = TabStrategies::default();
        arm(
            &mut strategies,
            ("renko_poc_flip.pine", PINE_POC_FLIP),
            order,
        )
        .expect("Pine arms");
        let refused = arm(&mut strategies, ("renko_poc_flip.js", JS_POC_FLIP), order)
            .expect_err("an alarm places no orders")
            .to_string();
        assert!(
            refused.contains("it rings and places no orders"),
            "{refused}"
        );
    }

    /// `up_close.js` places the orders the Pine strategy did: the same
    /// closed trades on the paper account over a contiguous recorded tape.
    #[test]
    fn the_javascript_up_close_trades_as_the_pine_one_did() {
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
        let pine = closed_trades(("up_close.pine", PINE_UP_CLOSE));
        for exit in [ExitReason::StopLoss, ExitReason::TakeProfit] {
            let hit = pine.iter().any(|trade| trade.exit_reason == exit);
            assert!(hit, "the tape never exits by {exit:?}: {pine:?}");
        }
        assert_eq!(closed_trades(("up_close.js", UP_CLOSE)), pine);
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
