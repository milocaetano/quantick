//! A script's history replays off the frame: the slots it answers are the
//! ones the in-line replay answers, it answers nothing until its job ran,
//! and dropping the last handle stops the job before its bars. The engine
//! here holds each detached job until the test runs it, as a busy thread
//! would, and counts the calls its scripts take.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::{Cell, RefCell};

use quantick_engine::test_support::dec;
use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::fake::{FAKE_RUNTIME, POC_FLIP};
use quantick_strategy::script::{
    ArmSpec, HistoryBar, ReplayingHistory, ResolvedPlacement, Script, fired_slots,
};
use quantick_strategy::script_runtime::{
    Script as Loaded, ScriptFault, ScriptLimits, ScriptRuntime,
};
use rust_decimal::Decimal;
use serde_json::Value;

thread_local! {
    static HELD: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::new(Vec::new());
    static CALLS: Cell<usize> = const { Cell::new(0) };
}

/// The fake engine, holding each detached job until [`run_held`].
struct Held;

static HELD_RUNTIME: Held = Held;

/// A fake script that counts its calls.
struct Counted(Box<dyn Loaded>);

impl Loaded for Counted {
    fn call(&mut self, hook: &str, input: &Value, fuel: u64) -> Result<Value, ScriptFault> {
        CALLS.with(|calls| calls.set(calls.get() + 1));
        self.0.call(hook, input, fuel)
    }
}

impl ScriptRuntime for Held {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Loaded>, ScriptFault> {
        Ok(Box::new(Counted(FAKE_RUNTIME.load(source, limits)?)))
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

fn calls() -> usize {
    CALLS.with(Cell::get)
}

/// A candle at `index`, from `open` to `close`, its POC at `poc`.
fn candle(index: i64, open: &str, close: &str, poc: &str) -> HistoryBar {
    let (open, close) = (dec(open), dec(close));
    let t = 1_700_000_000_000 + index * 1_000;
    HistoryBar {
        bar: Bar {
            open_time: t,
            close_time: t + 999,
            open,
            high: open.max(close),
            low: open.min(close),
            close,
            buy_volume: Decimal::ONE,
            sell_volume: Decimal::ONE,
            trade_count: 2,
        },
        poc: Some(dec(poc)),
        placement: Some((ResolvedPlacement::Anywhere, true)),
    }
}

/// The fixture the session's desk test sweeps live: it flips twice.
fn bars() -> Vec<HistoryBar> {
    vec![
        candle(0, "101", "100", "100.5"),
        candle(1, "100", "101", "100.8"),
        candle(2, "101", "100", "100.2"),
        candle(3, "100", "101", "100.1"),
        candle(4, "101", "100", "100.6"),
        candle(5, "100", "101", "100.9"),
    ]
}

fn script(runtime: &'static dyn ScriptRuntime) -> Script {
    Script::open("flip.js", POC_FLIP.source, Some(runtime)).expect("the script opens")
}

fn spec() -> ArmSpec<u32> {
    ArmSpec::alarm(Side::Buy)
}

#[test]
fn a_replay_off_the_frame_answers_the_slots_the_in_line_one_does() {
    let in_line = fired_slots(&script(&FAKE_RUNTIME), spec(), &bars());
    assert_eq!(in_line, [1, 5], "the fixture flips twice");

    let replaying = ReplayingHistory::start(&script(&HELD_RUNTIME), spec(), bars());
    assert_eq!((replaying.done(), replaying.total()), (0, 6));
    assert!(replaying.take().is_none(), "nothing until its job ran");
    run_held();
    assert_eq!(replaying.done(), 6);
    assert_eq!(replaying.take(), Some(Ok(in_line)));
}

#[test]
fn a_clone_keeps_the_replay_and_the_last_drop_stops_it() {
    let open = script(&HELD_RUNTIME);
    let replaying = ReplayingHistory::start(&open, spec(), bars());
    let kept = replaying.clone();
    drop(replaying);
    run_held();
    assert_eq!(kept.take().map(|slots| slots.unwrap().len()), Some(2));

    let replaying = ReplayingHistory::start(&open, spec(), bars());
    drop(replaying);
    let before = calls();
    run_held();
    assert_eq!(calls(), before, "the job ran nothing after the drop");
}
