//! An armed script's warm-up runs off the frame: the arm returns warming up,
//! judges nothing until the warm-up is in, keeps the bars that close
//! meanwhile and runs each once, and a disarm drops it. The engine here holds
//! each detached job until the test runs it, as a busy thread would.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::RefCell;

use quantick_engine::test_support::dec;
use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::fake::{BREAKS, FAKE_RUNTIME, FakeScript, POC_FLIP, STEADY};
use quantick_strategy::runner::StrategyPort;
use quantick_strategy::script::{ArmSpec, Script, ScriptInstance, ScriptState};
use quantick_strategy::script_runtime::{
    Script as Loaded, ScriptFault, ScriptLimits, ScriptRuntime,
};
use quantick_strategy::{DisarmReason, OrderQuantity, SignalAction, SignalOrder};
use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

thread_local! {
    static HELD: RefCell<Vec<Box<dyn FnOnce() + Send>>> = RefCell::new(Vec::new());
}

/// The fake engine, holding each detached job until [`run_held`].
struct Held;

static HELD_RUNTIME: Held = Held;

impl ScriptRuntime for Held {
    fn load(&self, source: &str, limits: ScriptLimits) -> Result<Box<dyn Loaded>, ScriptFault> {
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

fn brick(index: i64, open: &str, close: &str) -> Bar {
    let (open, close) = (dec(open), dec(close));
    let t = 1_700_000_000_000 + index * 1_000;
    Bar {
        open_time: t,
        close_time: t + 999,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn up(index: i64) -> Bar {
    brick(index, "100", "101")
}

/// A flat account that keeps every command it is handed.
#[derive(Default)]
struct Account {
    applied: Vec<Command>,
}

impl StrategyPort for Account {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        self.applied.push(command);
        Vec::new()
    }

    fn is_flat(&self) -> bool {
        true
    }
}

fn order() -> ArmSpec<u32> {
    ArmSpec {
        action: SignalAction::Order(SignalOrder {
            quantity: OrderQuantity::Fixed(Decimal::ONE),
            stop: Decimal::ZERO,
            gain: Decimal::ZERO,
        }),
        ..ArmSpec::alarm(Side::Buy)
    }
}

fn arm(
    fake: &FakeScript,
    runtime: &'static dyn ScriptRuntime,
    spec: ArmSpec<u32>,
    history: Vec<(Bar, Option<Decimal>)>,
) -> ScriptInstance<u32> {
    let script = Script::open("test.js", fake.source, Some(runtime)).expect("the script arms");
    ScriptInstance::arm(1, &script, spec, history)
}

/// Whether the closed `bar` rang.
fn close(
    instance: &mut ScriptInstance<u32>,
    bar: &Bar,
    poc: Option<&str>,
    account: &mut Account,
) -> bool {
    let poc = poc.map(dec);
    let resolved = instance.spec().placement.resolve(|_| None);
    (instance.on_closed_bar(bar, poc, resolved.as_ref(), account, 0)).is_some()
}

#[test]
fn an_arm_returns_warming_up_and_places_nothing_until_it_is_in() {
    let history = (0..3).map(|i| (up(i), None)).collect();
    let mut instance = arm(&STEADY, &HELD_RUNTIME, order(), history);
    assert_eq!(
        instance.state(),
        ScriptState::WarmingUp { done: 0, total: 3 }
    );
    assert!(instance.watching(), "a warming instance still hears bars");
    let status = instance.armed().status_line();
    assert!(status.contains("warming up, 0 of 3 bars"), "{status}");

    // `steady` rings on every up bar: this one closes mid-warm-up.
    let mut account = Account::default();
    assert!(!close(&mut instance, &up(3), None, &mut account));
    assert!(account.applied.is_empty(), "no order while warming up");

    run_held();
    instance.catch_up();
    assert_eq!(instance.state(), ScriptState::Watching);
    let status = instance.armed().status_line();
    assert!(
        status.contains("1 bar that closed meanwhile was run"),
        "{status}"
    );
    assert!(close(&mut instance, &up(4), None, &mut account));
    assert!(!account.applied.is_empty(), "the first bar after it trades");
}

#[test]
fn a_bar_that_closes_mid_warm_up_runs_once() {
    // `breaks` throws on its third bar. One bar warms, one closes mid-warm-up,
    // and one arrives again that the warm-up holds: only the next live bar is
    // the third.
    let mut instance = arm(
        &BREAKS,
        &HELD_RUNTIME,
        ArmSpec::alarm(Side::Buy),
        vec![(up(0), None)],
    );
    let mut account = Account::default();
    assert!(
        !close(&mut instance, &up(0), None, &mut account),
        "held by the warm-up"
    );
    assert!(
        !close(&mut instance, &up(1), None, &mut account),
        "kept for after it"
    );
    run_held();
    instance.catch_up();
    assert_eq!(
        instance.state(),
        ScriptState::Watching,
        "two bars run so far"
    );
    assert!(
        !close(&mut instance, &up(1), None, &mut account),
        "run already"
    );
    assert_eq!(instance.state(), ScriptState::Watching);
    assert!(!close(&mut instance, &up(2), None, &mut account));
    let ScriptState::Disarmed { reason } = instance.state() else {
        panic!("the third bar throws: {:?}", instance.state());
    };
    assert!(reason.starts_with("JS_THROWN line 4:"), "{reason}");
}

#[test]
fn a_fault_while_warming_up_disarms_with_its_line() {
    let history = (0..4).map(|i| (up(i), None)).collect();
    let mut instance = arm(&BREAKS, &HELD_RUNTIME, ArmSpec::alarm(Side::Buy), history);
    run_held();
    instance.catch_up();
    let ScriptState::Disarmed { reason } = instance.state() else {
        panic!("{:?}", instance.state());
    };
    assert!(reason.starts_with("JS_THROWN line 4:"), "{reason}");
}

#[test]
fn a_disarm_mid_warm_up_drops_it() {
    let history = (0..3).map(|i| (up(i), None)).collect();
    let mut instance = arm(&STEADY, &HELD_RUNTIME, order(), history);
    assert!(instance.disarm(DisarmReason::User).is_empty());
    run_held();
    instance.catch_up();
    assert!(matches!(instance.state(), ScriptState::Disarmed { .. }));
    let mut account = Account::default();
    assert!(!close(&mut instance, &up(3), None, &mut account));
    assert!(account.applied.is_empty());

    let history = (0..3).map(|i| (up(i), None)).collect();
    let mut halted = arm(&STEADY, &HELD_RUNTIME, order(), history);
    assert!(halted.halt("its drawing was removed").is_empty());
    run_held();
    halted.catch_up();
    let ScriptState::Disarmed { reason } = halted.state() else {
        panic!("{:?}", halted.state());
    };
    assert_eq!(reason, "its drawing was removed");
}

#[test]
fn a_warm_up_off_the_frame_carries_what_one_in_line_carries() {
    // The flip needs the warmed brick's POC: both instances ring on it.
    let down = (brick(0, "101", "100"), Some(dec("100.5")));
    let flip = brick(1, "100", "101");
    let mut in_line = arm(
        &POC_FLIP,
        &FAKE_RUNTIME,
        ArmSpec::alarm(Side::Buy),
        vec![down.clone()],
    );
    assert_eq!(
        in_line.state(),
        ScriptState::Watching,
        "the default engine runs it at once"
    );
    let mut detached = arm(
        &POC_FLIP,
        &HELD_RUNTIME,
        ArmSpec::alarm(Side::Buy),
        vec![down],
    );
    run_held();
    let mut account = Account::default();
    assert!(close(&mut in_line, &flip, Some("100.8"), &mut account));
    assert!(close(&mut detached, &flip, Some("100.8"), &mut account));
    assert_eq!(
        in_line.ring(&flip).map(|ring| ring.alert),
        detached.ring(&flip).map(|ring| ring.alert)
    );
}
