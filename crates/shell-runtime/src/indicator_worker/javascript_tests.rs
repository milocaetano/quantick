//! JavaScript indicators on the real engine and the real worker, as the
//! shell lends it: the same values as a built-in, the same values on every
//! run, and a fault that stays on its own pane.

use std::time::{Duration, Instant};

use quantick_chart::indicator_session::{IndicatorCommand, IndicatorSource, SlotId};
use quantick_chart::indicator_views::{IndicatorView, IndicatorViews};
use quantick_engine::golden::replay;
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::{IndicatorHost, PlotId};

use super::{spawn, trade};
use crate::scripts::script_runtime;

/// `native.ema` written in JavaScript, step for step.
const EMA: &str = r#"
const meta = { kind: "indicator", title: "JS EMA", overlay: true, plots: ["ema"] };
const params = { len: 9 };
function onBar({ bar, params, state }) {
  const x = Number(bar.close);
  const s = state ?? { sum: 0, count: 0, value: null };
  if (s.value === null) {
    s.sum += x;
    s.count += 1;
    if (s.count === params.len) s.value = s.sum / params.len;
  } else {
    const alpha = 2 / (params.len + 1);
    s.value = alpha * x + (1 - alpha) * s.value;
  }
  return { state: s, plots: { ema: s.value } };
}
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
    let bars = bars();
    worker.send(IndicatorCommand::Backfilled(
        bars.into_iter().map(Into::into).collect(),
    ));
    worker.flush();
    for event in worker.drain_events() {
        views.apply(event);
    }
    (views, slots)
}

fn ordered<'a>((views, slots): &'a (IndicatorViews, Vec<SlotId>)) -> Vec<&'a IndicatorView> {
    let view = |slot: &SlotId| views.all().iter().find(|view| view.slot == *slot);
    slots.iter().filter_map(view).collect()
}

fn bits(column: &[f64]) -> Vec<u64> {
    column.iter().map(|value| value.to_bits()).collect()
}

#[test]
fn a_javascript_ema_draws_the_built_in_ema_bit_for_bit_on_every_run() {
    let views = run(&[("ema.js", EMA)]);
    let views = ordered(&views);
    let [native, js] = views.as_slice() else {
        panic!("two slots");
    };
    assert!(js.error.is_none(), "{:?}", js.error);
    assert_eq!(js.descriptor.title, "JS EMA");
    assert!(js.descriptor.overlay);
    assert_eq!(js.rows, bars().len());
    assert!(js.columns[0][8].is_finite(), "the ninth bar seeds it");
    assert_eq!(bits(&js.columns[0]), bits(&native.columns[0]));
    let again = run(&[("ema.js", EMA)]);
    assert_eq!(bits(&ordered(&again)[1].columns[0]), bits(&js.columns[0]));
}

#[test]
fn a_faulting_script_shows_its_reason_on_its_pane_and_the_chart_keeps_plotting() {
    let throws = "const meta = { kind: 'indicator', plots: ['x'] };\n\
                  function onBar({ index }) { if (index === 100) throw new Error('boom'); return { plots: { x: index } }; }";
    let runaway = "const meta = { kind: 'indicator', plots: ['x'] };\n\
                   function onBar() { const a = Array(1 << 16).fill('ab'); while (true) { a.join(''); } }";
    let rows = [
        (
            "syntax.js",
            "const meta = {",
            "JS_SYNTAX: load: syntax error",
        ),
        (
            "alarm.js",
            "const meta = { kind: 'alarm' }; function onBar() {}",
            "JS_DECLARATION",
        ),
        (
            "throws.js",
            throws,
            "JS_THROWN: onBar: script threw: Error: boom",
        ),
        ("runaway.js", runaway, "JS_OUT_OF_TIME: onBar"),
        (
            "function-state.js",
            "const meta = { kind: 'indicator', plots: ['x'] };\n\
             function onBar() { return { state: () => 1, plots: { x: 1 } }; }",
            "TypeError: the state is not JSON",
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
        let error = view
            .error
            .as_ref()
            .unwrap_or_else(|| panic!("{name}: no error"));
        assert!(error.message.contains(says), "{name}: {}", error.message);
    }
    let thrown = faulted[2].error.as_ref().expect("thrown");
    assert_eq!(thrown.bar_index, 100, "the fault names its bar");
}

/// A state JSON cannot hold (`NaN` becomes `null`) reads the same whether the
/// bars were replayed in batches or closed one by one, returned or only
/// mutated in place.
#[test]
fn history_replayed_in_batches_plots_what_bars_closed_one_by_one_plot() {
    let rows = [
        (
            "returned",
            "const s = state ?? { n: NaN, count: 0 }; s.count += 1; return { state: s,",
        ),
        (
            "mutated",
            "if (state === null) return { state: { count: 1 }, plots: { x: 0 } };\n\
             const s = state; if (!('n' in s)) s.n = NaN; s.count += 1; return {",
        ),
    ];
    let bars = bars();
    let column =
        |host: &IndicatorHost, id| bits(host.plots(id).expect("plots").column(PlotId::new(0)));
    for (name, body) in rows {
        let text = format!(
            "const meta = {{ kind: 'indicator', plots: ['x'] }};\n\
             function onBar({{ state }}) {{ {body} plots: {{ x: Number.isNaN(s.n) ? s.count : -s.count }} }}; }}"
        );
        let load = || Box::new(JsIndicator::load(script_runtime(), "x.js", &text).expect(name));
        let mut live = IndicatorHost::new();
        let one_by_one = live.add(load());
        for bar in &bars {
            live.push_closed_bar(bar);
        }
        let mut replayed = IndicatorHost::new();
        let batched = replayed.add(load());
        replayed.rebuild(&bars, None);
        assert!(
            live.error(one_by_one).is_none() && replayed.error(batched).is_none(),
            "{name}"
        );
        assert_eq!(
            column(&replayed, batched),
            column(&live, one_by_one),
            "{name}"
        );
    }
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
        let indicator = JsIndicator::load(script_runtime(), "ema.js", EMA).expect("loads");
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
            let indicator = JsIndicator::load(script_runtime(), "ema.js", EMA).expect("loads");
            let started = Instant::now();
            let id = host.add(Box::new(indicator));
            let warm = started.elapsed();
            assert!(host.error(id).is_none());
            warm
        };
        assert!(host.error(id).is_none());
        assert_eq!(
            host.plots(id).map(|p| p.column(PlotId::new(0)).len()),
            Some(count)
        );
        println!(
            "{count} bars: warmup in batches {warm:?} ({:.1} us a bar); one call a bar {live:?} ({:.1} us a bar)",
            warm.as_secs_f64() * 1e6 / count as f64,
            live.as_secs_f64() * 1e6 / count as f64,
        );
    }
}

/// A 1000-bar average spends many times one hook's fuel per batch, so the
/// batch is given one hook's fuel for each of its bars: the warmup stays
/// batched on the load it began with (a fallback would reload and reset
/// `calls`). On the engine without the deadline, so only fuel decides.
#[test]
fn a_long_average_warms_up_batched_on_one_load() {
    let sma = "const meta = { kind: 'indicator', plots: ['sma', 'calls'] };\n\
               let calls = 0;\n\
               function onBar({ bar, state }) {\n\
                 calls += 1; const ring = state ?? []; ring.push(Number(bar.close));\n\
                 if (ring.length > 1000) ring.shift();\n\
                 let sum = 0; for (const x of ring) sum += Number(x);\n\
                 return { state: ring, plots: { sma: sum / ring.length, calls } }; }";
    let trades: Vec<_> = (1..=2_400).map(trade).collect();
    let bars = replay(&mut quantick_engine::TickBarBuilder::new(2), &trades);
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(
        JsIndicator::load(&quantick_script_js::QuickJs, "sma.js", sma).expect("loads"),
    ));
    host.rebuild(&bars, None);
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let calls = host.plots(id).expect("plots").column(PlotId::new(1));
    let expected: Vec<f64> = (1..=bars.len()).map(|n| n as f64).collect();
    assert_eq!(
        calls,
        expected.as_slice(),
        "one load from the first bar to the last"
    );
}

/// The editor validates a `.js` document on the engine the shell lends, so
/// its params become editable and a load fault reaches the editor.
#[test]
fn the_editor_reads_a_javascript_indicators_params_or_its_load_fault() {
    let rows = [
        ("ema.js", EMA, None),
        ("syntax.js", "const meta = {", Some("JS_SYNTAX")),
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
        let (_, _, error, inputs) = receiver.recv().expect("validates");
        match fault {
            None => assert_eq!((error, inputs.len()), (None, 1), "{id}"),
            Some(code) => assert!(
                error.as_deref().is_some_and(|error| error.contains(code)) && inputs.is_empty(),
                "{id}: {error:?}"
            ),
        }
    }
}
