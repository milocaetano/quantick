//! JavaScript scripts on the real engine and the real worker, as the shell
//! lends it: the model's SMA example and the `ta` helpers give the built-in
//! values, every run and every reload gives the same rows, and a fault names
//! its line, when the engine knows it, and stays on its own pane.

use std::time::{Duration, Instant};

use quantick_chart::indicator_session::{IndicatorCommand, IndicatorSource, SlotId};
use quantick_chart::indicator_views::{IndicatorView, IndicatorViews};
use quantick_engine::golden::replay;
use quantick_indicators::javascript::{JsIndicator, JsScript};
use quantick_indicators::ta::{Ema, Sma};
use quantick_indicators::{IndicatorBar, IndicatorHost, PlotId};
use serde_json::Value;

use super::{spawn, trade};
use crate::scripts::script_runtime;

/// The model's first example, as written.
const SMA: &str = r#"indicator("SMA", { overlay: true });
const length = input.int("Length", 20, { min: 1, max: 500 });
plot(ta.sma(close, length), "SMA");
"#;

/// 300 two-tick bars of the wiggle tape: several batches of history.
fn bars() -> Vec<quantick_engine::Bar> {
    let trades: Vec<_> = (1..=600).map(trade).collect();
    replay(&mut quantick_engine::TickBarBuilder::new(2), &trades)
}

/// The views after `scripts` are added beside `native.ema` and the bars
/// backfilled through one worker, in the order they were added.
fn run(scripts: &[(&str, &str)]) -> (IndicatorViews, Vec<SlotId>) {
    let worker = spawn();
    let mut views = IndicatorViews::new();
    let native = views.allocate_slot("native.ema");
    let mut slots = vec![native];
    worker.send(IndicatorCommand::Add {
        slot: native,
        source: IndicatorSource::Native {
            id: "native.ema".to_owned(),
            values: Vec::new(),
        },
    });
    for (name, text) in scripts {
        let slot = views.allocate_slot(name);
        slots.push(slot);
        worker.send(IndicatorCommand::Add {
            slot,
            source: IndicatorSource::Script {
                name: (*name).to_owned(),
                text: (*text).to_owned(),
            },
        });
    }
    worker.send(IndicatorCommand::Backfilled(
        bars().into_iter().map(Into::into).collect(),
    ));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    (views, slots)
}

fn ordered((views, slots): &(IndicatorViews, Vec<SlotId>)) -> Vec<&IndicatorView> {
    let view = |slot: &SlotId| views.all().iter().find(|view| view.slot == *slot);
    slots.iter().filter_map(view).collect()
}

/// Bits, with every NaN alike.
fn bits(column: &[f64]) -> Vec<u64> {
    let bits = |value: &f64| if value.is_nan() { f64::NAN } else { *value }.to_bits();
    column.iter().map(bits).collect()
}

fn closes() -> Vec<f64> {
    let bars = bars();
    bars.iter()
        .map(|bar| IndicatorBar::from(bar).close)
        .collect()
}

#[test]
fn the_sma_example_draws_the_built_in_sma_bit_for_bit_on_every_run() {
    let views = run(&[("sma.js", SMA)]);
    let js = ordered(&views)[1];
    assert!(js.error.is_none(), "{:?}", js.error);
    assert_eq!(js.descriptor.title, "SMA");
    assert!(js.descriptor.overlay);
    let inputs = &js.descriptor.inputs;
    assert_eq!(inputs.len(), 1, "one input, the form's one field");
    assert_eq!(inputs[0].title(), "Length");
    let mut sma = Sma::new(20);
    let expected: Vec<f64> = closes().into_iter().map(|close| sma.push(close)).collect();
    assert_eq!(bits(&js.columns[0]), bits(&expected));
    assert!(js.columns[0][19].is_finite(), "the twentieth bar fills it");
    let again = run(&[("sma.js", SMA)]);
    assert_eq!(bits(&ordered(&again)[1].columns[0]), bits(&js.columns[0]));
}

/// Each `ta` helper against a reference written out in Rust over the same
/// closes, one row per helper.
#[test]
fn each_ta_helper_matches_its_reference_table() {
    let script = r#"indicator("ta");
plot(ta.sma(close, 5), "sma");
plot(ta.ema(close, 9), "ema");
plot(ta.highest(close, 5), "highest");
plot(ta.lowest(close, 5), "lowest");
plot(ta.crossover(close, 100) ? 1 : 0, "crossover");
plot(ta.crossunder(close, 100) ? 1 : 0, "crossunder");
plot(ta.change(close, 3), "change");
"#;
    let closes = closes();
    let at = 0..closes.len();
    let window =
        |at: usize, length: usize| (at + 1 >= length).then(|| &closes[at + 1 - length..=at]);
    let over_window = |length: usize, fold: fn(&[f64]) -> f64| -> Vec<f64> {
        (0..closes.len())
            .map(|at| window(at, length).map_or(f64::NAN, fold))
            .collect()
    };
    let crossed = |at: usize, over: bool| {
        let (now, before) = (closes[at], if at == 0 { f64::NAN } else { closes[at - 1] });
        let crossed = if over {
            now > 100.0 && before <= 100.0
        } else {
            now < 100.0 && before >= 100.0
        };
        f64::from(u8::from(crossed))
    };
    let mut ema = Ema::new(9);
    let rows: [(&str, Vec<f64>); 7] = [
        ("sma", over_window(5, |w| w.iter().sum::<f64>() / 5.0)),
        ("ema", closes.iter().map(|close| ema.push(*close)).collect()),
        (
            "highest",
            over_window(5, |w| w.iter().copied().fold(f64::MIN, f64::max)),
        ),
        (
            "lowest",
            over_window(5, |w| w.iter().copied().fold(f64::MAX, f64::min)),
        ),
        (
            "crossover",
            at.clone().map(|at| crossed(at, true)).collect(),
        ),
        (
            "crossunder",
            at.clone().map(|at| crossed(at, false)).collect(),
        ),
        (
            "change",
            at.map(|at| {
                if at < 3 {
                    f64::NAN
                } else {
                    closes[at] - closes[at - 3]
                }
            })
            .collect(),
        ),
    ];
    let views = run(&[("ta.js", script)]);
    let js = ordered(&views)[1];
    assert!(js.error.is_none(), "{:?}", js.error);
    for (column, (title, expected)) in rows.iter().enumerate() {
        assert_eq!(js.descriptor.plots[column].title, *title);
        assert_eq!(bits(&js.columns[column]), bits(expected), "{title}");
    }
    assert!(
        rows[4].1.contains(&1.0) && rows[5].1.contains(&1.0),
        "the tape crosses both ways"
    );
}

/// A fresh load after a fault resends the window and the state, so the rows
/// after it are the rows an uninterrupted run gives.
#[test]
fn a_reload_mid_run_gives_the_rows_an_uninterrupted_run_gives() {
    let script = r#"indicator("reload");
if (close[0] < 0) throw new Error("a bar the test made up");
state.bars = (state.bars ?? 0) + 1;
plot(state.bars, "bars");
plot(ta.sma(close, 20), "sma");
plot(close[499], "oldest");
"#;
    let bars: Vec<IndicatorBar> = {
        let trades: Vec<_> = (1..=1_400).map(trade).collect();
        let bars = replay(&mut quantick_engine::TickBarBuilder::new(2), &trades);
        bars.iter().map(IndicatorBar::from).collect()
    };
    let rows = |script: &mut JsScript, bars: &[IndicatorBar]| {
        let mut rows = Vec::new();
        script
            .run(bars, &Value::Null, |output| rows.push(bits(&output.plots)))
            .expect("runs");
        rows
    };
    let load = || JsScript::load(script_runtime(), script).expect("loads");
    let whole = rows(&mut load(), &bars);
    let mut interrupted = load();
    let mut split = rows(&mut interrupted, &bars[..600]);
    let mut made_up = bars[600].clone();
    made_up.close = -1.0;
    let fault = interrupted
        .preview(&made_up)
        .expect_err("the made-up bar throws");
    assert_eq!(
        fault.to_string(),
        "JS_THROWN line 2: script threw: Error: a bar the test made up"
    );
    split.extend(rows(&mut interrupted, &bars[600..]));
    assert_eq!(split, whole);
    assert_ne!(
        whole[599][2],
        bits(&[f64::NAN])[0],
        "the window reaches 500 bars back"
    );
}

#[test]
fn a_fault_names_its_line_and_the_chart_keeps_plotting() {
    let builtin = "indicator('joins');\nconst a = Array(1 << 16).fill('ab');\nwhile (!isNaN(close[0])) { a.join(''); }";
    let rows = [
        (
            "syntax.js",
            "indicator('x');\nconst a = {;",
            "JS_SYNTAX line 2: syntax error",
        ),
        (
            "unclosed.js",
            "indicator('x');\nif (true) {",
            "JS_SYNTAX line 2: syntax error",
        ),
        (
            "undeclared.js",
            "plot(1, 'x');",
            "JS_THROWN line 1: script threw: TypeError: plot() comes after",
        ),
        (
            "empty.js",
            "",
            "JS_DECLARATION: the script opens with neither",
        ),
        (
            "throws.js",
            "indicator('x');\nstate.n = (state.n ?? 0) + 1;\nif (state.n === 100) throw new Error('boom');\nplot(state.n, 'n');",
            "JS_THROWN line 3: script threw: Error: boom",
        ),
        (
            "plots-text.js",
            "indicator('x');\nplot('a', 'x');",
            "JS_THROWN line 2: script threw: TypeError: plot(value, \"x\"): the value must be a number",
        ),
        (
            "runaway.js",
            "indicator('x');\nlet n = 0;\nwhile (!isNaN(close[0])) {\n  n += 1;\n}",
            "JS_OUT_OF_FUEL: the script ran out of fuel",
        ),
        (
            "builtin.js",
            builtin,
            "JS_OUT_OF_TIME: the script ran out of time",
        ),
        (
            "function-state.js",
            "indicator('x');\nstate = () => 1;",
            "TypeError: state must stay JSON",
        ),
        (
            "unnamed.js",
            "indicator('x');\nplot(book.events === null ? 0 : 1, 'x');",
            "{ data: [\"book\"] }), or [\"events\"] for book.events",
        ),
    ];
    let started = Instant::now();
    let views = run(&rows.map(|(name, text, _)| (name, text)));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the worker waited {:?}",
        started.elapsed()
    );
    let views = ordered(&views);
    let [native, faulted @ ..] = views.as_slice() else {
        panic!("slots");
    };
    assert!(native.error.is_none(), "{:?}", native.error);
    assert_eq!(native.rows, bars().len(), "the built-in still plots");
    for ((name, _, says), view) in rows.iter().zip(faulted) {
        let error = (view.error.as_ref()).unwrap_or_else(|| panic!("{name}: no error"));
        assert!(error.message.contains(says), "{name}: {}", error.message);
    }
    let thrown = faulted[4].error.as_ref().expect("thrown");
    assert_eq!(thrown.bar_index, 99, "the fault names its bar");
}

/// A state JSON cannot hold (`NaN` becomes `null`) reads the same whether the
/// bars were replayed in batches or closed one by one.
#[test]
fn history_replayed_in_batches_plots_what_bars_closed_one_by_one_plot() {
    let text = "indicator('x');\n\
                state.count = (state.count ?? 0) + 1;\n\
                if (!('n' in state)) state.n = NaN;\n\
                plot(Number.isNaN(state.n) ? state.count : -state.count, 'x');";
    let bars = bars();
    let column =
        |host: &IndicatorHost, id| bits(host.plots(id).expect("plots").column(PlotId::new(0)));
    let load = || Box::new(JsIndicator::load(script_runtime(), text).expect("loads"));
    let mut live = IndicatorHost::new();
    let one_by_one = live.add(load());
    for bar in &bars {
        live.push_closed_bar(bar);
    }
    let mut replayed = IndicatorHost::new();
    let batched = replayed.add(load());
    replayed.rebuild(&bars, None);
    assert!(live.error(one_by_one).is_none() && replayed.error(batched).is_none());
    assert_eq!(column(&replayed, batched), column(&live, one_by_one));
}

/// The warmup's cost on the real engine, for the PR's record. Timing, not
/// behaviour: run on a release build with
/// `cargo test --release -p quantick-shell-runtime -- --ignored --nocapture measure_the_javascript`.
#[test]
#[ignore = "a measurement; prints its numbers"]
fn measure_the_javascript_indicator_warmup() {
    let trades: Vec<_> = (1..=20_000).map(trade).collect();
    let bars = replay(&mut quantick_engine::TickBarBuilder::new(2), &trades);
    for count in [1_000, 10_000] {
        let history = &bars[..count];
        let mut host = IndicatorHost::new();
        let indicator = JsIndicator::load(script_runtime(), SMA).expect("loads");
        let started = Instant::now();
        let id = host.add(Box::new(indicator));
        for bar in history {
            host.push_closed_bar(bar);
        }
        let live = started.elapsed();
        let warm = {
            let mut host = IndicatorHost::new();
            for bar in history {
                host.push_closed_bar(bar);
            }
            let indicator = JsIndicator::load(script_runtime(), SMA).expect("loads");
            let started = Instant::now();
            let id = host.add(Box::new(indicator));
            let warm = started.elapsed();
            assert!(host.error(id).is_none());
            warm
        };
        assert!(host.error(id).is_none());
        println!(
            "{count} bars: warmup in batches {warm:?} ({:.1} us a bar); one call a bar {live:?} ({:.1} us a bar)",
            warm.as_secs_f64() * 1e6 / count as f64,
            live.as_secs_f64() * 1e6 / count as f64,
        );
    }
}

/// A 500-bar average per bar fits each bar's fuel, so the warmup stays
/// batched on the load it began with: a fallback would reload and restart
/// the count a global keeps. On the engine without the deadline, so only
/// fuel decides.
#[test]
fn a_long_average_warms_up_batched_on_one_load() {
    let sma = "indicator('long');\n\
               globalThis.calls = (globalThis.calls ?? 0) + 1;\n\
               plot(ta.sma(close, 500), 'sma');\n\
               plot(globalThis.calls, 'calls');";
    let trades: Vec<_> = (1..=2_400).map(trade).collect();
    let bars = replay(&mut quantick_engine::TickBarBuilder::new(2), &trades);
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(
        JsIndicator::load(&quantick_script_js::QuickJs, sma).expect("loads"),
    ));
    host.rebuild(&bars, None);
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let calls = host.plots(id).expect("plots").column(PlotId::new(1));
    // The declaring run is the first call.
    let expected: Vec<f64> = (2..=bars.len() + 1).map(|n| n as f64).collect();
    assert_eq!(
        calls,
        expected.as_slice(),
        "one load from the first bar to the last"
    );
}

/// The editor validates a `.js` document on the engine the shell lends, so
/// its inputs become editable and a load fault reaches the editor.
#[test]
fn the_editor_reads_a_javascript_scripts_inputs_or_its_load_fault() {
    let rows = [
        ("sma.js", SMA, None),
        (
            "syntax.js",
            "indicator('x');\nconst a = {",
            Some("JS_SYNTAX line 2"),
        ),
    ];
    for (id, source, fault) in rows {
        let document = quantick_stores::script_library::ScriptDocument {
            id: id.into(),
            title: id.into(),
            source: source.into(),
            read_only: false,
        };
        let (_, receiver) =
            crate::indicator_ops::spawn_script_validator(1, document).expect("spawns");
        let checked = receiver.recv().expect("validates");
        let (error, declared) = (checked.error, checked.declared);
        match fault {
            None => assert_eq!((error, declared.inputs.len()), (None, 1), "{id}"),
            Some(code) => assert!(
                error.as_deref().is_some_and(|error| error.contains(code))
                    && declared.inputs.is_empty(),
                "{id}: {error:?}"
            ),
        }
    }
}
