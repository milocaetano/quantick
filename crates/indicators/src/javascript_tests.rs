//! A JavaScript indicator on a fake engine whose `onBar` is a Rust closure:
//! what the contract refuses at load, how results become rows, how history
//! is batched and what a faulting batch does. The real engine is the shell
//! runtime's tests.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::{BATCH_BARS, DECLARATIONS, JsIndicator, RUN};
use crate::bar::IndicatorBar;
use crate::indicator::{Ctx, Indicator};
use crate::input::{InputSpec, InputValue};
use crate::output::PlotId;
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

/// `onBar` as the fake runs it: the facts in, the result or a fault out.
type OnBar = dyn Fn(&Value) -> Result<Value, ScriptFault> + Send + Sync;

/// An engine whose script declares `declared` and runs `on_bar` as the host
/// hook would; it records how many bars each run call carried, and fails a
/// run call of more than `fail_batches_over` bars.
struct Fake(Arc<Engine>);

struct Engine {
    declared: Value,
    on_bar: Box<OnBar>,
    calls: Mutex<Vec<usize>>,
    loads: Mutex<usize>,
    fail_batches_over: usize,
}

impl Fake {
    fn calls(&self) -> Vec<usize> {
        self.0.calls.lock().expect("calls").clone()
    }

    fn loads(&self) -> usize {
        *self.0.loads.lock().expect("loads")
    }
}

impl ScriptRuntime for Fake {
    fn load(&self, _source: &str, _limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        *self.0.loads.lock().expect("loads") += 1;
        Ok(Box::new(Fake(Arc::clone(&self.0))))
    }
}

impl Script for Fake {
    fn call(&mut self, hook: &str, input: &Value) -> Result<Value, ScriptFault> {
        let engine = &self.0;
        if hook == DECLARATIONS {
            return Ok(engine.declared.clone());
        }
        assert_eq!(hook, RUN);
        let bars = input["bars"].as_array().expect("bars");
        engine.calls.lock().expect("calls").push(bars.len());
        if bars.len() > engine.fail_batches_over {
            return Err(ScriptFault::OutOfTime);
        }
        let mut state = match &input["state"] {
            Value::String(text) => serde_json::from_str(text).expect("state text"),
            _ => Value::Null,
        };
        let mut results = Vec::new();
        for entry in bars {
            let facts = json!({
                "index": entry["index"], "bar": entry["bar"],
                "params": input["params"], "state": state,
            });
            let result = (engine.on_bar)(&facts)?;
            let result = result.as_object().expect("an object");
            if let Some(next) = result.get("state") {
                state = next.clone();
            }
            let plots = result.get("plots").map(|plots| {
                let texts = plots
                    .as_object()
                    .expect("plots")
                    .iter()
                    .map(|(name, value)| {
                        let text = value.as_f64().map_or(Value::Null, |v| json!(v.to_string()));
                        (name.clone(), text)
                    });
                Value::Object(texts.collect())
            });
            let rest: Vec<_> = (result.keys())
                .filter(|key| *key != "state" && *key != "plots")
                .collect();
            results.push(json!({ "plots": plots, "rest": rest }));
        }
        Ok(json!({ "state": state.to_string(), "results": results }))
    }
}

fn declared(meta: Value, params: Value) -> Value {
    json!({ "meta": meta, "params": params, "onBar": true })
}

fn sum_meta() -> Value {
    json!({ "kind": "indicator", "title": "Sum", "overlay": true, "plots": ["sum"] })
}

/// Plots the running sum of closes; the sum is its state.
fn running_sum(facts: &Value) -> Result<Value, ScriptFault> {
    let close: f64 = facts["bar"]["close"]
        .as_str()
        .expect("close")
        .parse()
        .expect("price");
    let sum = facts["state"].as_f64().unwrap_or(0.0) + close;
    Ok(json!({ "state": sum, "plots": { "sum": sum } }))
}

fn engine(
    declared: Value,
    on_bar: impl Fn(&Value) -> Result<Value, ScriptFault> + Send + Sync + 'static,
) -> &'static Fake {
    engine_failing(declared, on_bar, usize::MAX)
}

fn engine_failing(
    declared: Value,
    on_bar: impl Fn(&Value) -> Result<Value, ScriptFault> + Send + Sync + 'static,
    fail_batches_over: usize,
) -> &'static Fake {
    Box::leak(Box::new(Fake(Arc::new(Engine {
        declared,
        on_bar: Box::new(on_bar),
        calls: Mutex::new(Vec::new()),
        loads: Mutex::new(0),
        fail_batches_over,
    }))))
}

fn bars(count: usize) -> Vec<IndicatorBar> {
    (0..count)
        .map(|i| {
            let price = 100.0 + (i % 7) as f64 * 0.25;
            IndicatorBar {
                open_time: 1_000 * i as i64,
                close_time: 1_000 * i as i64 + 999,
                open: price,
                high: price + 1.0,
                low: price - 1.0,
                close: price,
                buy_volume: 1.0,
                sell_volume: 2.0,
                trade_count: 3.0,
                poc: None,
            }
        })
        .collect()
}

fn replay(indicator: &mut JsIndicator, bars: &[IndicatorBar]) -> Result<(), crate::EvalError> {
    let cvd = vec![0.0; bars.len()];
    indicator.on_close_many(bars, 0, &cvd)
}

fn column(indicator: &JsIndicator) -> Vec<f64> {
    indicator.plots().column(PlotId::new(0)).to_vec()
}

fn expected_sums(bars: &[IndicatorBar]) -> Vec<f64> {
    let mut sum = 0.0;
    bars.iter()
        .map(|bar| {
            sum += bar.close;
            sum
        })
        .collect()
}

#[test]
fn a_declaration_the_contract_does_not_allow_is_refused_at_load() {
    let no_on_bar = json!({ "meta": sum_meta(), "params": null, "onBar": false });
    let rows = [
        (
            "no meta",
            json!({ "meta": null, "onBar": true }),
            "declares no `meta`",
        ),
        (
            "an alarm",
            declared(json!({ "kind": "alarm", "plots": ["a"] }), Value::Null),
            "meta.kind must be \"indicator\"",
        ),
        (
            "no plots",
            declared(json!({ "kind": "indicator", "plots": [] }), Value::Null),
            "one plot at least",
        ),
        (
            "twice the same plot",
            declared(
                json!({ "kind": "indicator", "plots": ["a", "a"] }),
                Value::Null,
            ),
            "distinct plot names",
        ),
        (
            "an unknown meta key",
            declared(
                json!({ "kind": "indicator", "plots": ["a"], "reads": {} }),
                Value::Null,
            ),
            "meta.reads is not part",
        ),
        (
            "an object param",
            declared(sum_meta(), json!([["band", "object", {}]])),
            "params.band must be a number",
        ),
        (
            "an infinite param",
            declared(sum_meta(), json!([["k", "number", "Infinity"]])),
            "params.k must be a finite number",
        ),
        (
            "params not an object",
            declared(sum_meta(), json!(3)),
            "params must be an object",
        ),
        ("no onBar", no_on_bar, "defines onBar"),
    ];
    for (row, declared, says) in rows {
        let error = JsIndicator::load(engine(declared, running_sum), "x.js", "")
            .err()
            .unwrap_or_else(|| panic!("{row}: loaded"));
        assert_eq!(error.code, "JS_DECLARATION", "{row}");
        assert!(error.message.contains(says), "{row}: {}", error.message);
    }
}

#[test]
fn params_become_inputs_in_declaration_order_and_reach_on_bar_as_set() {
    let params = json!([
        ["length", "integer", "20"],
        ["factor", "number", "0.1"],
        ["filled", "boolean", true],
        ["label", "string", "fast"],
    ]);
    let seen = Arc::new(Mutex::new(Value::Null));
    let record = Arc::clone(&seen);
    let runtime = engine(declared(sum_meta(), params), move |facts| {
        *record.lock().expect("seen") = facts["params"].clone();
        Ok(json!({}))
    });
    let indicator = JsIndicator::load(runtime, "x.js", "").expect("loads");
    let inputs = &indicator.descriptor().inputs;
    let names: Vec<_> = inputs.iter().map(InputSpec::name).collect();
    assert_eq!(names, ["length", "factor", "filled", "label"]);
    assert_eq!(
        indicator.input_values(),
        [
            InputValue::Int(20),
            InputValue::Float(0.1),
            InputValue::Bool(true),
            InputValue::Str("fast".into()),
        ]
    );
    let mut indicator = indicator.with_inputs(vec![
        InputValue::Int(5),
        InputValue::Float(0.25),
        InputValue::Bool(false),
        InputValue::Str("slow".into()),
    ]);
    replay(&mut indicator, &bars(1)).expect("runs");
    assert_eq!(
        *seen.lock().expect("seen"),
        json!({ "length": 5, "factor": 0.25, "filled": false, "label": "slow" })
    );
}

#[test]
fn history_is_committed_in_batches_with_the_state_carried_between_them() {
    let runtime = engine(declared(sum_meta(), Value::Null), running_sum);
    let mut indicator = JsIndicator::load(runtime, "sum.js", "").expect("loads");
    let history = bars(2 * BATCH_BARS + 22);
    replay(&mut indicator, &history).expect("runs");
    assert_eq!(runtime.calls(), [BATCH_BARS, BATCH_BARS, 22]);
    assert_eq!(column(&indicator), expected_sums(&history));
    assert_eq!(indicator.descriptor().title, "Sum");
    assert!(indicator.descriptor().overlay);
}

#[test]
fn a_batch_that_faults_is_run_again_one_bar_per_call_on_a_fresh_load() {
    let runtime = engine_failing(declared(sum_meta(), Value::Null), running_sum, 1);
    let mut indicator = JsIndicator::load(runtime, "sum.js", "").expect("loads");
    let history = bars(BATCH_BARS + 3);
    replay(&mut indicator, &history).expect("runs one bar per call");
    assert_eq!(column(&indicator), expected_sums(&history), "the same rows");
    assert_eq!(runtime.loads(), 2, "one fresh load");
    let calls = runtime.calls();
    assert_eq!(calls[0], BATCH_BARS);
    assert!(calls[1..].iter().all(|&bars| bars == 1), "{calls:?}");
}

#[test]
fn a_fault_names_its_bar_and_keeps_the_rows_before_it() {
    let throws_at_70 = |facts: &Value| {
        if facts["index"] == json!(70) {
            return Err(ScriptFault::Thrown {
                message: "Error: boom".into(),
            });
        }
        running_sum(facts)
    };
    let mut indicator = JsIndicator::load(
        engine(declared(sum_meta(), Value::Null), throws_at_70),
        "x.js",
        "",
    )
    .expect("loads");
    let error = replay(&mut indicator, &bars(100)).expect_err("throws");
    assert_eq!(error.bar_index, 70);
    assert_eq!(error.message, "JS_THROWN: onBar: script threw: Error: boom");
    assert_eq!(indicator.plots().len(), 70);
}

#[test]
fn a_result_the_contract_does_not_allow_names_its_bar() {
    let rows = [
        (
            "an undeclared plot",
            json!({ "plots": { "other": 1.0 } }),
            "plots.other is not a plot",
        ),
        (
            "an extra key",
            json!({ "ring": {} }),
            "ring is not a result key",
        ),
    ];
    for (row, result, says) in rows {
        let on_bar = move |_: &Value| Ok(result.clone());
        let mut indicator = JsIndicator::load(
            engine(declared(sum_meta(), Value::Null), on_bar),
            "x.js",
            "",
        )
        .expect("loads");
        let error = replay(&mut indicator, &bars(1)).expect_err(row);
        assert_eq!(error.bar_index, 0, "{row}");
        assert!(
            error.message.starts_with("JS_BAD_RESULT"),
            "{row}: {}",
            error.message
        );
        assert!(error.message.contains(says), "{row}: {}", error.message);
    }
}

#[test]
fn a_preview_discards_the_state_it_returns() {
    let runtime = engine(declared(sum_meta(), Value::Null), running_sum);
    let mut indicator = JsIndicator::load(runtime, "sum.js", "").expect("loads");
    let history = bars(3);
    replay(&mut indicator, &history[..2]).expect("runs");
    let cvd = [0.0; 3];
    let mut ctx = Ctx {
        bar_index: 2,
        cvd: &cvd,
    };
    for _ in 0..2 {
        let frame = indicator.preview(&history[2], &mut ctx).expect("previews");
        assert_eq!(frame.values, [expected_sums(&history)[2]]);
    }
    replay(&mut indicator, &[]).expect("nothing to run");
    indicator.on_close(&history[2], &mut ctx).expect("commits");
    assert_eq!(column(&indicator), expected_sums(&history));
}
