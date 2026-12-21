//! The JavaScript half of a script, on a fake engine whose hooks are Rust
//! closures: what the contract refuses at load, what a hook's result does,
//! when `onTimer` and `onFill` are called and what they read. The real engine
//! is the shell runtime's tests.

use std::sync::{Arc, Mutex};

use quantick_engine::{Bar, Side};
use quantick_trading::{
    Bracket, Command, EntryKind, Fill, FillRole, Order, OrderId, OrderRole, VenueEvent,
};
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::{DECLARATIONS, JsKind};
use crate::runner::{self, StrategyPort};
use crate::script::{ArmRefusal, Script, ScriptInstance, ScriptPlacement, ScriptState};
use crate::script_runtime::{
    Script as Loaded, ScriptFault as EngineFault, ScriptLimits, ScriptRuntime,
};
use crate::{OrderQuantity, SignalAction, SignalOrder};

type Hook = Arc<dyn Fn(&str, &Value) -> Result<Value, EngineFault> + Send + Sync>;

/// An engine whose script declares `declared` and answers each hook with
/// `hook`; a `load` fault fails every load.
struct Fake {
    declared: Value,
    hook: Hook,
    load: Option<EngineFault>,
}

struct FakeScript {
    declared: Value,
    hook: Hook,
}

impl ScriptRuntime for Fake {
    fn load(&self, _source: &str, _limits: ScriptLimits) -> Result<Box<dyn Loaded>, EngineFault> {
        if let Some(fault) = &self.load {
            return Err(fault.clone());
        }
        Ok(Box::new(FakeScript {
            declared: self.declared.clone(),
            hook: Arc::clone(&self.hook),
        }))
    }
}

impl Loaded for FakeScript {
    fn call(&mut self, hook: &str, input: &Value) -> Result<Value, EngineFault> {
        if hook == DECLARATIONS {
            return Ok(self.declared.clone());
        }
        (self.hook)(hook, input)
    }
}

/// What `__quantickDeclarations` answers: `meta`, `params`, and which of
/// `onBar`, `onTimer` and `onFill` are defined.
fn declared(meta: Value, hooks: [bool; 3]) -> Value {
    json!({ "meta": meta, "params": { "run": 3 }, "hooks": hooks })
}

const ON_BAR: [bool; 3] = [true, false, false];

fn engine(
    declared: Value,
    hook: impl Fn(&str, &Value) -> Result<Value, EngineFault> + Send + Sync + 'static,
) -> &'static Fake {
    Box::leak(Box::new(Fake {
        declared,
        hook: Arc::new(hook),
        load: None,
    }))
}

fn load(runtime: &'static Fake) -> Result<Script, ArmRefusal> {
    Script::open(
        "test.js",
        "// the fake engine ignores the source",
        Some(runtime),
    )
}

/// Every hook call, in order: its name and the facts it was handed.
type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// An engine that records each call in `calls` and answers it with `answer`.
fn recording(
    meta: Value,
    hooks: [bool; 3],
    answer: impl Fn(&str, &Value) -> Value + Send + Sync + 'static,
) -> (&'static Fake, Calls) {
    let calls = Calls::default();
    let log = Arc::clone(&calls);
    let runtime = engine(declared(meta, hooks), move |hook, facts| {
        log.lock()
            .expect("calls")
            .push((hook.to_owned(), facts.clone()));
        Ok(answer(hook, facts))
    });
    (runtime, calls)
}

fn arm(runtime: &'static Fake, action: SignalAction) -> ScriptInstance<u32> {
    let script = load(runtime).expect("the script loads");
    ScriptInstance::arm(
        1,
        &script,
        Side::Buy,
        ScriptPlacement::Anywhere,
        &[],
        action,
    )
}

fn bar(index: i64, open: i64, close: i64) -> Bar {
    let open_time = index * 1_000;
    Bar {
        open_time,
        close_time: open_time + 400,
        open: Decimal::from(open),
        high: Decimal::from(open.max(close)),
        low: Decimal::from(open.min(close)),
        close: Decimal::from(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

/// An account that places every market order it is handed, as order 1.
#[derive(Default)]
struct Account {
    applied: Vec<Command>,
}

impl StrategyPort for Account {
    fn apply(&mut self, command: Command) -> Vec<VenueEvent> {
        let placed = match &command {
            Command::PlaceMarket { side, quantity, .. } => vec![VenueEvent::Placed(Order {
                id: OrderId(1),
                side: *side,
                kind: EntryKind::Market,
                price: None,
                quantity: *quantity,
                bracket: Bracket::none(),
                cancel_at: None,
                flat_only: false,
                placed_ms: 0,
                role: OrderRole::Entry,
                oco: None,
                reduce_only: false,
                origin: None,
            })],
            _ => Vec::new(),
        };
        self.applied.push(command);
        placed
    }

    fn is_flat(&self) -> bool {
        self.applied.is_empty()
    }
}

/// Judge `bar` on `instance`; whether the alarm rang.
fn close(instance: &mut ScriptInstance<u32>, bar: &Bar, account: &mut Account) -> bool {
    let resolved = instance.placement.resolve(|_| None);
    let now = u64::try_from(bar.close_time).unwrap_or_default();
    (instance.on_closed_bar(bar, None, resolved.as_ref(), account, now)).is_some()
}

fn reason(instance: &ScriptInstance<u32>) -> String {
    match instance.state() {
        ScriptState::Disarmed { reason } => reason,
        ScriptState::Watching => "still watching".to_owned(),
    }
}

#[test]
fn a_declaration_the_contract_does_not_allow_is_refused_with_its_reason() {
    let alarm = || json!({ "kind": "alarm" });
    let with = |key: &str, value: Value| {
        let mut meta = alarm();
        meta[key] = value;
        meta
    };
    let rows = [
        ("no meta", Value::Null, ON_BAR, "declares no `meta`"),
        ("no kind", json!({}), ON_BAR, "meta.kind must be"),
        (
            "an unknown kind",
            json!({ "kind": "lock" }),
            ON_BAR,
            "meta.kind must be",
        ),
        (
            "an unknown key",
            with("sides", json!(["buy"])),
            ON_BAR,
            "meta.sides is not part",
        ),
        (
            "another timeframe",
            with("reads", json!({ "bars5m": 10 })),
            ON_BAR,
            "meta.reads.bars5m is not offered",
        ),
        (
            "too many bars",
            with("reads", json!({ "bars": 501 })),
            ON_BAR,
            "from 0 to 500",
        ),
        (
            "a zero timer",
            with("timer", json!({ "everyMs": 0 })),
            [false, true, false],
            "above zero",
        ),
        (
            "onTimer without a timer",
            alarm(),
            [true, true, false],
            "onTimer needs",
        ),
        (
            "a timer without onTimer",
            with("timer", json!({ "everyMs": 1000 })),
            ON_BAR,
            "onTimer is not defined",
        ),
        ("no hook", alarm(), [false, false, false], "defines none"),
    ];
    for (row, meta, hooks, needle) in rows {
        let runtime = engine(declared(meta, hooks), |_, _| Ok(Value::Null));
        match load(runtime) {
            Err(ArmRefusal::Declaration(why)) => assert!(why.contains(needle), "{row}: {why}"),
            other => panic!("{row}: {other:?}"),
        }
    }
    let params = json!({ "meta": alarm(), "params": [1], "hooks": ON_BAR });
    assert!(
        matches!(load(engine(params, |_, _| Ok(Value::Null))), Err(ArmRefusal::Declaration(why)) if why.contains("params")),
        "params that are not an object"
    );
}

#[test]
fn a_source_that_fails_to_load_or_has_no_engine_is_refused() {
    let broken: &'static Fake = Box::leak(Box::new(Fake {
        declared: Value::Null,
        hook: Arc::new(|_, _| Ok(Value::Null)),
        load: Some(EngineFault::Syntax {
            message: "unexpected token".to_owned(),
        }),
    }));
    match load(broken) {
        Err(ArmRefusal::Compile(fault)) => {
            assert_eq!((fault.line, fault.code), (None, "JS_SYNTAX"));
            assert_eq!(
                fault.to_string(),
                "JS_SYNTAX load: syntax error: unexpected token"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        Script::open("alarm.JS", "", None).err(),
        Some(ArmRefusal::NoRuntime),
        "the extension picks JavaScript in any case"
    );
}

#[test]
fn an_alarm_rings_its_text_and_reads_the_state_it_returned() {
    let meta = json!({ "kind": "alarm", "title": "Up closes", "reads": { "bars": 1 } });
    let (runtime, calls) = recording(meta, ON_BAR, |_, facts| {
        let seen = facts["state"]["seen"].as_u64().unwrap_or(0) + 1;
        let up = facts["bar"]["close"] == "101";
        if up {
            json!({ "state": { "seen": seen }, "ring": { "side": "buy", "text": "up close" } })
        } else {
            json!({ "state": { "seen": seen } })
        }
    });
    let script = load(runtime).expect("the script loads");
    assert_eq!(script.title(), "Up closes");
    assert_eq!(script.inputs(), vec![("run".to_owned(), "3".to_owned())]);
    assert!(script.rings_only() && script.can_fire(Side::Sell));
    let mut instance = arm(runtime, SignalAction::Alarm);
    let mut account = Account::default();
    let rang: Vec<bool> = [bar(0, 100, 99), bar(1, 101, 100), bar(2, 100, 101)]
        .iter()
        .map(|bar| close(&mut instance, bar, &mut account))
        .collect();
    assert_eq!(rang, [false, false, true]);
    let calls = calls.lock().expect("calls");
    let states: Vec<&Value> = calls.iter().map(|(_, facts)| &facts["state"]).collect();
    assert_eq!(
        states,
        [&Value::Null, &json!({ "seen": 1 }), &json!({ "seen": 2 })]
    );
    assert_eq!(
        calls[1].1["bars"],
        json!([calls[0].1["bar"]]),
        "one bar read back"
    );
    assert_eq!(
        calls[2].1["bar"]["close"], "101",
        "prices are decimal strings"
    );
    assert_eq!(calls[1].1["params"], json!({ "run": 3 }));
    assert!(calls[1].1.get("position").is_none(), "not declared");
    let status = instance.armed().trigger().status();
    assert_eq!(status, "test.js: up close", "the ring's text");
    assert!(account.applied.is_empty(), "an alarm places nothing");
}

#[test]
fn a_result_the_contract_does_not_allow_or_an_engine_fault_disarms_with_the_reason() {
    let rows: [(&str, JsKind, Result<Value, EngineFault>, &str); 8] = [
        (
            "a number",
            JsKind::Alarm,
            Ok(json!(3)),
            "JS_BAD_RESULT onBar: a hook returns an object",
        ),
        (
            "an unknown key",
            JsKind::Alarm,
            Ok(json!({ "alert": 1 })),
            "`alert` is not a result key",
        ),
        (
            "an order from an alarm",
            JsKind::Alarm,
            Ok(json!({ "order": { "side": "buy" } })),
            "an alarm returns `ring`",
        ),
        (
            "a ring from a strategy",
            JsKind::Strategy,
            Ok(json!({ "ring": { "side": "buy", "text": "x" } })),
            "a strategy returns `order`",
        ),
        (
            "a side that is no side",
            JsKind::Alarm,
            Ok(json!({ "ring": { "side": "long", "text": "x" } })),
            "side must be",
        ),
        (
            "a ring without text",
            JsKind::Alarm,
            Ok(json!({ "ring": { "side": "buy" } })),
            "text must be a string",
        ),
        (
            "spent fuel",
            JsKind::Alarm,
            Err(EngineFault::OutOfFuel),
            "JS_OUT_OF_FUEL onBar: the script ran out of fuel",
        ),
        (
            "a throw",
            JsKind::Strategy,
            Err(EngineFault::Thrown {
                message: "Error: boom".to_owned(),
            }),
            "JS_THROWN onBar: script threw: Error: boom",
        ),
    ];
    for (row, kind, answer, needle) in rows {
        let kind_word = if kind == JsKind::Alarm {
            "alarm"
        } else {
            "strategy"
        };
        let runtime = engine(
            declared(json!({ "kind": kind_word }), ON_BAR),
            move |_, _| answer.clone(),
        );
        let mut instance = arm(runtime, SignalAction::Alarm);
        assert!(
            !close(&mut instance, &bar(0, 100, 101), &mut Account::default()),
            "{row}"
        );
        assert!(!instance.watching(), "{row}: disarmed");
        assert!(
            reason(&instance).contains(needle),
            "{row}: {}",
            reason(&instance)
        );
        assert!(
            !close(&mut instance, &bar(1, 101, 102), &mut Account::default()),
            "{row}: and judges no more"
        );
    }
}

#[test]
fn on_timer_runs_on_market_time_once_per_boundary_before_on_bar() {
    let meta = json!({ "kind": "alarm", "timer": { "everyMs": 2000 } });
    let (runtime, calls) = recording(meta, [true, true, false], |hook, facts| {
        if hook == "onTimer" {
            json!({ "ring": { "side": "buy", "text": format!("timer {}", facts["time"]) } })
        } else {
            Value::Null
        }
    });
    let mut instance = arm(runtime, SignalAction::Alarm);
    let mut account = Account::default();
    // Closes at 400, 1400, 2400, 3400, 6400: boundaries 0, 0, 2000, 2000, 6000.
    let rang: Vec<bool> = [0, 1, 2, 3, 6]
        .map(|index| bar(index, 100, 101))
        .iter()
        .map(|bar| close(&mut instance, bar, &mut account))
        .collect();
    assert_eq!(
        rang,
        [false, false, true, false, true],
        "the first bar only sets the phase"
    );
    let timers: Vec<(String, Value)> = (calls.lock().expect("calls").iter())
        .map(|(hook, facts)| (hook.clone(), facts["time"].clone()))
        .collect();
    let expected = [
        ("onBar", 400),
        ("onBar", 1400),
        ("onTimer", 2000),
        ("onBar", 2400),
        ("onBar", 3400),
        ("onTimer", 6000),
        ("onBar", 6400),
    ]
    .map(|(hook, time)| (hook.to_owned(), json!(time)));
    assert_eq!(timers, expected);
}

#[test]
fn a_strategy_order_goes_out_and_its_own_fill_reaches_on_fill_and_the_position() {
    let meta = json!({ "kind": "strategy", "reads": { "position": true } });
    let (runtime, calls) = recording(meta, [true, false, true], |hook, facts| match hook {
        "onFill" => json!({ "state": { "filled": facts["fill"]["price"] } }),
        _ if facts["position"]["side"] == "flat" => json!({ "order": { "side": "buy" } }),
        _ => Value::Null,
    });
    let order = SignalOrder {
        quantity: OrderQuantity::Fixed(Decimal::ONE),
        stop: Decimal::ZERO,
        gain: Decimal::ZERO,
    };
    let mut instance = arm(runtime, SignalAction::Order(order));
    let mut account = Account::default();
    close(&mut instance, &bar(0, 100, 101), &mut account);
    assert!(
        matches!(
            account.applied[..],
            [Command::PlaceMarket {
                side: Side::Buy,
                ..
            }]
        ),
        "the order intent went out: {:?}",
        account.applied
    );
    let fill = |role, price| {
        VenueEvent::Filled(Fill {
            timestamp_ms: 1_500,
            agg_id: 9,
            side: Side::Buy,
            price: Decimal::from(price),
            quantity: Decimal::ONE,
            role,
        })
    };
    let someone_elses = fill(FillRole::Entry(OrderId(7)), 50);
    let own = fill(FillRole::Entry(OrderId(1)), 102);
    runner::deliver_print_events(
        std::slice::from_mut(&mut instance),
        &[someone_elses, own],
        &mut account,
    );
    close(&mut instance, &bar(1, 101, 103), &mut account);
    let calls = calls.lock().expect("calls");
    let fills: Vec<&Value> = (calls.iter())
        .filter(|(hook, _)| hook == "onFill")
        .map(|(_, facts)| &facts["fill"])
        .collect();
    assert_eq!(
        fills,
        [&json!({ "side": "buy", "price": "102", "quantity": "1", "time": 1500, "role": "entry" })],
        "only its own fill"
    );
    let last = &calls.last().expect("a call").1;
    assert_eq!(
        last["position"],
        json!({ "side": "buy", "quantity": "1", "entry": "102" })
    );
    assert_eq!(
        last["state"],
        json!({ "filled": "102" }),
        "onFill's state reaches onBar"
    );
}
