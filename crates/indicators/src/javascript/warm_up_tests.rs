#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;

use quantick_engine::Bar;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::{WarmingUp, Warmth};
use crate::bar::IndicatorBar;
use crate::footprint_bar::FootprintBar;
use crate::javascript::JsScript;
use crate::javascript::fake::{BREAKS, FAKE_RUNTIME, POC_FLIP};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

fn bar(index: i64, open: i64, close: i64, poc: Option<&str>) -> FootprintBar {
    let t = 1_700_000_000_000 + index * 1_000;
    FootprintBar {
        bar: Bar {
            open_time: t,
            close_time: t + 999,
            open: Decimal::from(open),
            high: Decimal::from(open.max(close)),
            low: Decimal::from(open.min(close)),
            close: Decimal::from(close),
            buy_volume: Decimal::from(1 + index % 3),
            sell_volume: Decimal::ONE,
            trade_count: 2,
        },
        poc: poc.map(|text| text.parse().unwrap()),
    }
}

/// Enough bars for several calls of the host's batch.
fn many() -> Vec<FootprintBar> {
    (0..200)
        .map(|i| bar(i, 100 + i % 7, 100 + (i + 3) % 7, Some("100.5")))
        .collect()
}

fn flat() -> Value {
    json!({ "position": { "side": "flat", "quantity": "0", "entry": null } })
}

fn rows(bars: &[FootprintBar]) -> Vec<IndicatorBar> {
    bars.iter().map(IndicatorBar::from).collect()
}

#[test]
fn a_warm_up_leaves_what_one_long_run_leaves() {
    let bars = many();
    let mut long = JsScript::load(&FAKE_RUNTIME, POC_FLIP.source).unwrap();
    long.run(&rows(&bars), &flat(), |_| {}).unwrap();

    let warming = WarmingUp::start(&FAKE_RUNTIME, POC_FLIP.source, bars.clone(), flat());
    assert_eq!(warming.done(), bars.len());
    assert_eq!(warming.total(), bars.len());
    let warmth = warming.take().expect("done").expect("no fault");
    assert_eq!(
        warmth,
        Warmth {
            window: long.window.clone(),
            state: long.state.clone(),
            batch: long.batch,
            cvd: long.cvd,
        }
    );
    assert!(warming.take().is_none(), "answered once");
}

#[test]
fn an_adopted_warm_up_carries_the_state_into_the_next_bar() {
    // A down brick, then an up brick whose POC sits above it: the flip
    // rings only when the first brick was carried over.
    let history = vec![bar(0, 101, 100, Some("100.5"))];
    let live = rows(&[bar(1, 100, 101, Some("100.8"))]);
    let warming = WarmingUp::start(&FAKE_RUNTIME, POC_FLIP.source, history, flat());
    let mut script = JsScript::load(&FAKE_RUNTIME, POC_FLIP.source).unwrap();
    script.adopt(warming.take().unwrap().unwrap());
    let mut alerts = Vec::new();
    script
        .run(&live, &Value::Null, |output| alerts.extend(output.alerts))
        .unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].message, "Bull flip");

    // `breaks` throws on its third bar: two warmed bars make the next one
    // its third.
    let history = vec![bar(0, 100, 101, None), bar(1, 100, 101, None)];
    let warming = WarmingUp::start(&FAKE_RUNTIME, BREAKS.source, history, flat());
    let mut script = JsScript::load(&FAKE_RUNTIME, BREAKS.source).unwrap();
    script.adopt(warming.take().unwrap().unwrap());
    let third = rows(&[bar(2, 100, 101, None)]);
    let (_, error) = script.run(&third, &Value::Null, |_| {}).unwrap_err();
    assert_eq!(error.line, Some(4));
}

#[test]
fn a_fault_while_warming_is_the_answer() {
    let history: Vec<_> = (0..3).map(|i| bar(i, 100, 101, None)).collect();
    let warming = WarmingUp::start(&FAKE_RUNTIME, BREAKS.source, history, flat());
    let error = warming.take().unwrap().unwrap_err();
    assert_eq!((error.code, error.line), ("JS_THROWN", Some(4)));
}

thread_local! {
    static HELD: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::new(Vec::new());
}

/// The fake engine, holding each detached job until the test runs it.
struct Held;

static HELD_RUNTIME: Held = Held;

impl ScriptRuntime for Held {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        FAKE_RUNTIME.load(source, limits)
    }

    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        HELD.with(|held| held.borrow_mut().push(job));
    }
}

fn run_held() {
    for job in HELD.with(|held| std::mem::take(&mut *held.borrow_mut())) {
        job();
    }
}

#[test]
fn a_detached_warm_up_answers_only_once_its_job_ran() {
    let warming = WarmingUp::start(&HELD_RUNTIME, POC_FLIP.source, many(), flat());
    assert_eq!(warming.done(), 0);
    assert!(warming.take().is_none());
    run_held();
    assert_eq!(warming.done(), 200);
    assert!(warming.take().unwrap().is_ok());
}

#[test]
fn a_dropped_handle_stops_the_job() {
    let warming = WarmingUp::start(&HELD_RUNTIME, POC_FLIP.source, many(), flat());
    let slot = std::sync::Arc::clone(&warming.slot);
    drop(warming);
    run_held();
    assert_eq!(slot.done.load(std::sync::atomic::Ordering::Acquire), 0);
    assert!(slot.result.lock().unwrap().is_none());
}

/// An engine whose detached jobs panic, as a broken host might.
struct Panicking;

static PANICKING: Panicking = Panicking;

impl ScriptRuntime for Panicking {
    fn load(&self, _: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        panic!("the host broke")
    }

    fn detach(&self, job: Box<dyn FnOnce() + Send>) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
    }
}

#[test]
fn a_job_that_ends_without_an_answer_answers_a_host_fault() {
    let warming = WarmingUp::start(&PANICKING, POC_FLIP.source, many(), flat());
    let error = warming.take().expect("answered").unwrap_err();
    assert_eq!(error.code, "JS_HOST");
}
