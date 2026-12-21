//! A JavaScript alarm or strategy: its declarations, read once when it is
//! loaded, and the run that calls its hooks on one instance's bars and fills.
//!
//! The contract a script is written against is `quantick.d.ts`, beside the
//! [`ScriptRuntime`] port. A hook returns data, never a side effect: the next
//! state, and a ring or an order intent. An intent becomes the
//! [`Signal`](crate::Signal) the kernel judges on the closed bar, so a
//! JavaScript order goes through the same gates, runner, trading lock and
//! simulator-only rule as a Pine one.
//!
//! The loaded engine script is `!Send`: a run stays on the thread that owns
//! the instance it belongs to.

use std::fmt;

use quantick_engine::{Bar, Side};
use quantick_trading::{Fill, FillRole};
use rust_decimal::Decimal;
use serde_json::{Map, Value, json};

use super::compiled::{ArmRefusal, ScriptFault};
use crate::script_runtime::{
    Script as Loaded, ScriptFault as EngineFault, ScriptLimits, ScriptRuntime,
};

/// What one load or one hook call may spend. QuickJS polls its fuel once
/// every ten thousand branches and calls, about 80,000 at fuel 8: room for a
/// hook that walks its 500 bars a few times. On a release build the slowest
/// interpreted runaway measured stops in about 20 ms, and the 4 MiB heap holds
/// the facts of 500 bars many times over. A runaway inside long builtins is
/// not bounded in time by fuel; the shell runtime's deadline stops it, and
/// ADR 0005's addenda record the numbers.
pub const HOOK_LIMITS: ScriptLimits = ScriptLimits {
    fuel: 8,
    memory_bytes: 4 * 1024 * 1024,
};

/// The most closed bars a script may read through `meta.reads.bars`: the
/// depth an instance is warmed on.
pub const MAX_BARS_READ: usize = super::WARMUP_BARS;

/// The hook the host appends to every source to read what it declared. A
/// top-level `const` is not a property of the global object, so the host asks
/// a function compiled in the same scope.
const DECLARATIONS: &str = "__quantickDeclarations";
const DECLARATIONS_SOURCE: &str = "\n;function __quantickDeclarations() {
  return {
    meta: typeof meta === 'undefined' ? null : meta,
    params: typeof params === 'undefined' ? null : params,
    hooks: [typeof onBar, typeof onTimer, typeof onFill].map((kind) => kind === 'function'),
  };
}\n";

const ON_BAR: &str = "onBar";
const ON_TIMER: &str = "onTimer";
const ON_FILL: &str = "onFill";

/// What a script is for, as its `meta.kind` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsKind {
    /// Rings with a text; never places an order.
    Alarm,
    /// Returns order intents the host places through the armed path.
    Strategy,
}

/// What a script declared, checked when it was loaded.
#[derive(Clone)]
pub(crate) struct JsScript {
    runtime: &'static dyn ScriptRuntime,
    pub(crate) kind: JsKind,
    pub(crate) title: Option<String>,
    /// How many closed bars before the judged one each `onBar` reads.
    pub(crate) bars: usize,
    position: bool,
    timer_ms: Option<i64>,
    pub(crate) params: Map<String, Value>,
    on_bar: bool,
    on_timer: bool,
    on_fill: bool,
}

impl fmt::Debug for JsScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JsScript")
            .field("kind", &self.kind)
            .field("bars", &self.bars)
            .field("timer_ms", &self.timer_ms)
            .finish_non_exhaustive()
    }
}

impl JsScript {
    /// Run `source` once on `runtime` and read its `meta`, `params` and hooks.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading, as [`ArmRefusal::Compile`], or the
    /// first declaration the contract does not allow.
    pub(crate) fn read(
        source: &str,
        runtime: &'static dyn ScriptRuntime,
    ) -> Result<Self, ArmRefusal> {
        let compile = |fault: &EngineFault| ArmRefusal::Compile(fault_of("load", fault));
        let with_declarations = format!("{source}{DECLARATIONS_SOURCE}");
        let mut loaded = runtime
            .load(&with_declarations, HOOK_LIMITS)
            .map_err(|fault| compile(&fault))?;
        let declared = loaded
            .call(DECLARATIONS, &Value::Null)
            .map_err(|fault| compile(&fault))?;
        declarations(runtime, &declared)
    }

    /// The script's params, each as its name and its JSON text: what an armed
    /// script runs with.
    pub(crate) fn inputs(&self) -> Vec<(String, String)> {
        (self.params.iter())
            .map(|(name, value)| {
                let text = match value {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                (name.clone(), text)
            })
            .collect()
    }
}

/// `meta`, `params` and the hooks a script defined, as the contract allows
/// them; the sentence the trader reads otherwise.
fn declarations(
    runtime: &'static dyn ScriptRuntime,
    declared: &Value,
) -> Result<JsScript, ArmRefusal> {
    let meta = (declared.get("meta").and_then(Value::as_object))
        .ok_or_else(|| refused("the script declares no `meta` object"))?;
    let mut script = JsScript {
        runtime,
        kind: JsKind::Alarm,
        title: None,
        bars: 0,
        position: false,
        timer_ms: None,
        params: Map::new(),
        on_bar: false,
        on_timer: false,
        on_fill: false,
    };
    let mut kind = None;
    for (key, value) in meta {
        match key.as_str() {
            "kind" => {
                kind = Some(match value.as_str() {
                    Some("alarm") => JsKind::Alarm,
                    Some("strategy") => JsKind::Strategy,
                    _ => return Err(refused("meta.kind must be \"alarm\" or \"strategy\"")),
                });
            }
            "title" => {
                let title = value
                    .as_str()
                    .ok_or_else(|| refused("meta.title must be a string"))?;
                script.title = Some(title.to_owned());
            }
            "reads" => reads(value, &mut script)?,
            "timer" => {
                let every = (value.get("everyMs").and_then(Value::as_i64))
                    .filter(|every| *every > 0)
                    .ok_or_else(|| {
                        refused(
                            "meta.timer.everyMs must be a whole number of milliseconds above zero",
                        )
                    })?;
                script.timer_ms = Some(every);
            }
            other => {
                return Err(refused(format!(
                    "meta.{other} is not part of the script contract"
                )));
            }
        }
    }
    script.kind = kind.ok_or_else(|| refused("meta.kind must be \"alarm\" or \"strategy\""))?;
    script.params = match declared.get("params") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(params)) => params.clone(),
        Some(_) => return Err(refused("params must be an object")),
    };
    let hooks = declared.get("hooks").and_then(Value::as_array);
    let defined = |at: usize| hooks.and_then(|hooks| hooks.get(at)) == Some(&Value::Bool(true));
    (script.on_bar, script.on_timer, script.on_fill) = (defined(0), defined(1), defined(2));
    if !(script.on_bar || script.on_timer || script.on_fill) {
        return Err(refused(
            "the script defines none of onBar, onTimer and onFill",
        ));
    }
    match (script.on_timer, script.timer_ms) {
        (true, None) => Err(refused("onTimer needs meta.timer.everyMs")),
        (false, Some(_)) => Err(refused("meta.timer is declared but onTimer is not defined")),
        _ => Ok(script),
    }
}

/// `meta.reads`: bars of the chart's own series, and the position. Anything
/// else, another timeframe or an indicator's value, is not offered yet.
fn reads(value: &Value, script: &mut JsScript) -> Result<(), ArmRefusal> {
    let reads = value
        .as_object()
        .ok_or_else(|| refused("meta.reads must be an object"))?;
    for (key, value) in reads {
        match key.as_str() {
            "bars" => {
                script.bars = (value.as_u64())
                    .and_then(|bars| usize::try_from(bars).ok())
                    .filter(|bars| *bars <= MAX_BARS_READ)
                    .ok_or_else(|| {
                        refused(format!(
                            "meta.reads.bars must be a whole number from 0 to {MAX_BARS_READ}"
                        ))
                    })?;
            }
            "position" => {
                script.position = value
                    .as_bool()
                    .ok_or_else(|| refused("meta.reads.position must be true or false"))?;
            }
            other => {
                return Err(refused(format!(
                    "meta.reads.{other} is not offered: a script reads `bars` of the chart's own series and `position`"
                )));
            }
        }
    }
    Ok(())
}

/// A declaration the contract does not allow, in the trader's words.
fn refused(why: impl Into<String>) -> ArmRefusal {
    ArmRefusal::Declaration(why.into())
}

/// An engine fault as the trader reads it: a stable `JS_*` code and the hook
/// it happened in.
fn fault_of(hook: &str, fault: &EngineFault) -> ScriptFault {
    let code = match fault {
        EngineFault::Syntax { .. } => "JS_SYNTAX",
        EngineFault::Thrown { .. } => "JS_THROWN",
        EngineFault::OutOfFuel => "JS_OUT_OF_FUEL",
        EngineFault::OutOfTime => "JS_OUT_OF_TIME",
        EngineFault::OutOfMemory => "JS_OUT_OF_MEMORY",
        EngineFault::MissingHook { .. } => "JS_MISSING_HOOK",
        EngineFault::BadValue { .. } => "JS_BAD_VALUE",
    };
    ScriptFault {
        line: None,
        code,
        message: format!("{hook}: {fault}"),
    }
}

fn bad_result(hook: &str, why: &str) -> ScriptFault {
    ScriptFault {
        line: None,
        code: "JS_BAD_RESULT",
        message: format!("{hook}: {why}"),
    }
}

/// One ring or order a hook returned: the side, and the text the badge shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Intent {
    pub(crate) side: Side,
    pub(crate) text: String,
}

/// The instance's own position, as the fills it heard built it.
#[derive(Debug, Clone, Default)]
struct Position {
    side: Option<Side>,
    quantity: Decimal,
    entry: Option<Decimal>,
}

/// One script running for one instance. The host keeps its state.
pub(crate) struct JsRun {
    loaded: Box<dyn Loaded>,
    declared: JsScript,
    state: Value,
    position: Position,
    /// The last timer boundary called, in market time.
    timer_at: Option<i64>,
    /// Intents `onFill` returned, judged with the next closed bar.
    pending: Vec<Intent>,
}

impl JsRun {
    /// A fresh run of `source`, whose declarations were read already.
    pub(crate) fn start(declared: &JsScript, source: &str) -> Result<Self, ScriptFault> {
        let loaded = (declared.runtime)
            .load(source, HOOK_LIMITS)
            .map_err(|fault| fault_of("load", &fault))?;
        Ok(Self {
            loaded,
            declared: declared.clone(),
            state: Value::Null,
            position: Position::default(),
            timer_at: None,
            pending: Vec::new(),
        })
    }

    /// The closed bars the kernel keeps for `onBar`.
    pub(crate) fn history_bars(&self) -> usize {
        self.declared.bars
    }

    /// Judge one closed bar: the intents `onFill` left, then `onTimer` when a
    /// period boundary of market time passed since the last call, then
    /// `onBar`. The first bar only sets the timer's phase.
    pub(crate) fn on_closed_bar(
        &mut self,
        bar: &Bar,
        history: &[Bar],
        poc: Option<Decimal>,
    ) -> Result<Vec<Intent>, ScriptFault> {
        let mut intents = std::mem::take(&mut self.pending);
        if let Some(every) = self.declared.timer_ms {
            let boundary = bar.close_time - bar.close_time.rem_euclid(every);
            let due = self.timer_at.is_some_and(|at| boundary > at);
            if self.timer_at.is_none_or(|at| boundary > at) {
                self.timer_at = Some(boundary);
            }
            if due && self.declared.on_timer {
                let facts = self.facts(boundary);
                intents.extend(self.call(ON_TIMER, facts)?);
            }
        }
        if self.declared.on_bar {
            let mut facts = self.facts(bar.close_time);
            facts.insert("bar".into(), bar_json(bar, poc));
            let bars = history.len().saturating_sub(self.declared.bars);
            let bars = history[bars..].iter().map(|bar| bar_json(bar, None));
            facts.insert("bars".into(), Value::Array(bars.collect()));
            intents.extend(self.call(ON_BAR, facts)?);
        }
        Ok(intents)
    }

    /// One of this instance's own fills: the position moves, and `onFill`'s
    /// intents wait for the next closed bar.
    pub(crate) fn on_fill(&mut self, fill: &Fill) -> Result<(), ScriptFault> {
        self.position.hear(fill);
        if !self.declared.on_fill {
            return Ok(());
        }
        let mut facts = self.facts(fill.timestamp_ms);
        facts.insert("fill".into(), fill_json(fill));
        let intents = self.call(ON_FILL, facts)?;
        self.pending.extend(intents);
        Ok(())
    }

    /// The series was rebuilt: the state, the timer's phase and any waiting
    /// intent are forgotten. The position is the account's and stays.
    pub(crate) fn reset(&mut self) {
        self.state = Value::Null;
        self.timer_at = None;
        self.pending.clear();
    }

    /// What every hook reads: the time, the params, the state, and the
    /// position when declared.
    fn facts(&self, time: i64) -> Map<String, Value> {
        let mut facts = Map::new();
        facts.insert("time".into(), json!(time));
        facts.insert("params".into(), Value::Object(self.declared.params.clone()));
        facts.insert("state".into(), self.state.clone());
        if self.declared.position {
            facts.insert("position".into(), self.position.json());
        }
        facts
    }

    fn call(&mut self, hook: &str, facts: Map<String, Value>) -> Result<Vec<Intent>, ScriptFault> {
        let result = (self.loaded)
            .call(hook, &Value::Object(facts))
            .map_err(|fault| fault_of(hook, &fault))?;
        let result = match result {
            Value::Null => return Ok(Vec::new()),
            Value::Object(result) => result,
            _ => {
                return Err(bad_result(
                    hook,
                    "a hook returns an object, null or nothing",
                ));
            }
        };
        let mut intents = Vec::new();
        for (key, value) in result {
            match (key.as_str(), self.declared.kind) {
                ("state", _) => self.state = value,
                ("ring", JsKind::Alarm) => intents.push(intent(hook, &value, true)?),
                ("order", JsKind::Strategy) => intents.push(intent(hook, &value, false)?),
                ("ring", JsKind::Strategy) => {
                    return Err(bad_result(hook, "a strategy returns `order`, not `ring`"));
                }
                ("order", JsKind::Alarm) => {
                    return Err(bad_result(hook, "an alarm returns `ring`, not `order`"));
                }
                (other, _) => {
                    return Err(bad_result(
                        hook,
                        &format!("`{other}` is not a result key: return state, ring or order"),
                    ));
                }
            }
        }
        Ok(intents)
    }
}

/// A `ring` (its `text` required) or an `order` (its `text` optional).
fn intent(hook: &str, value: &Value, text_required: bool) -> Result<Intent, ScriptFault> {
    let side = match value.get("side").and_then(Value::as_str) {
        Some("buy") => Side::Buy,
        Some("sell") => Side::Sell,
        _ => {
            return Err(bad_result(
                hook,
                "an intent's side must be \"buy\" or \"sell\"",
            ));
        }
    };
    let text = match value.get("text") {
        Some(Value::String(text)) => text.clone(),
        None if !text_required => String::new(),
        _ => return Err(bad_result(hook, "a ring's text must be a string")),
    };
    Ok(Intent { side, text })
}

impl Position {
    fn hear(&mut self, fill: &Fill) {
        if let FillRole::Entry(_) = fill.role {
            self.side = Some(fill.side);
            self.quantity += fill.quantity;
            self.entry = Some(fill.price);
            return;
        }
        self.quantity = (self.quantity - fill.quantity).max(Decimal::ZERO);
        if self.quantity.is_zero() {
            *self = Self::default();
        }
    }

    fn json(&self) -> Value {
        json!({
            "side": self.side.map_or("flat", side_word),
            "quantity": self.quantity.normalize().to_string(),
            "entry": self.entry.map(|price| price.normalize().to_string()),
        })
    }
}

fn side_word(side: Side) -> &'static str {
    match side {
        Side::Buy => "buy",
        Side::Sell => "sell",
    }
}

fn price(value: Decimal) -> Value {
    Value::String(value.normalize().to_string())
}

fn bar_json(bar: &Bar, poc: Option<Decimal>) -> Value {
    let mut fields = json!({
        "openTime": bar.open_time,
        "closeTime": bar.close_time,
        "open": price(bar.open),
        "high": price(bar.high),
        "low": price(bar.low),
        "close": price(bar.close),
        "buyVolume": price(bar.buy_volume),
        "sellVolume": price(bar.sell_volume),
        "trades": bar.trade_count,
    });
    if let (Some(poc), Some(fields)) = (poc, fields.as_object_mut()) {
        fields.insert("poc".into(), price(poc));
    }
    fields
}

fn fill_json(fill: &Fill) -> Value {
    let role = match fill.role {
        FillRole::Entry(_) => "entry",
        FillRole::StopLoss => "stop_loss",
        FillRole::TakeProfit => "take_profit",
        FillRole::Close => "close",
        FillRole::Reset => "reset",
    };
    json!({
        "side": side_word(fill.side),
        "price": price(fill.price),
        "quantity": price(fill.quantity),
        "time": fill.timestamp_ms,
        "role": role,
    })
}

#[cfg(test)]
#[path = "js_tests.rs"]
mod js_tests;
