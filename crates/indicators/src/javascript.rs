//! The one host for JavaScript indicators, alarms and strategies: Pine's
//! model, written in plain JavaScript, run on the engine the shell lends
//! through [`ScriptRuntime`].
//!
//! # Contract
//!
//! The script is `quantick.d.ts`, beside the port. The host wraps its source
//! in one function and loads it before `javascript/prelude.js`, which gives it
//! Pine's names: `indicator()` or `strategy()`, `input.*`, the series, `state`,
//! `plot`, `alert` and `ta.*`. The body runs once with an empty window to read
//! the declaration, the inputs and the plots, then once per closed bar.
//!
//! - **The series live in the JS heap.** Each call pushes only its new bars
//!   onto a 500-bar window; the host keeps a copy and resends it after a fresh
//!   load, so a reload gives the same rows.
//! - **The host owns the state.** `state` crosses as JSON text on every bar.
//! - **Bounded work.** Each bar of a call gets [`BAR_FUEL`]; history commits
//!   in batches of [`BATCH_BARS`], and a batch that faults is run again one
//!   bar per call on a fresh load, so a heavy script still gets each bar's
//!   whole budget and the shell's deadline.
//! - **Faults name the trader's line** when the engine knows it: [`JsError`]
//!   reads `CODE line N: ...`. A runaway names none.
//!
//! [`JsScript`] is the run every consumer shares; [`JsIndicator`] draws it on
//! the chart, and `strategy` arms it as an alarm or a strategy.

use std::collections::VecDeque;
use std::fmt;
use std::str::FromStr;

use quantick_engine::Side;
use serde_json::{Map, Value, json};

use crate::bar::IndicatorBar;
use crate::indicator::{Ctx, EvalError, Indicator, IndicatorDescriptor};
use crate::input::{InputSpec, InputValue};
use crate::native::{AVWAP_COLOR, CVD_COLOR, EMA_COLOR, PLOT_WIDTH_PT};
use crate::output::{PlotBuffer, PlotId, PlotSpec, PlotStyle, PreviewFrame, Rgba8};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

/// The work one bar may spend. QuickJS polls its fuel once every ten
/// thousand branches and calls, so this is about 80,000: room for a body that
/// walks its 500 bars a few times. On a release build the slowest interpreted
/// runaway measured spends it in about 20 ms; ADR 0005's addenda record the
/// numbers.
pub const BAR_FUEL: u64 = 8;

/// What a load may spend, and the heap every script gets, which holds a
/// 500-bar window many times over.
pub const LIMITS: ScriptLimits = ScriptLimits {
    fuel: BAR_FUEL,
    memory_bytes: 4 * 1024 * 1024,
};

/// The most bars one call commits. A plain moving average spends a few
/// microseconds a bar, so a batch stays far inside the 20 ms deadline.
pub const BATCH_BARS: usize = 64;

/// How many bars back a series reaches: `close[499]` is the oldest.
pub const WINDOW_BARS: usize = 500;

const PRELUDE: &str = include_str!("javascript/prelude.js");

/// The wrapper's first line, so the trader's line `N` is loaded line `N + 1`.
const BODY_OPEN: &str = "function __quantickBody() { \"use strict\";\n";

const DECLARE: &str = "__quantickDeclare";
const RUN: &str = "__quantickRun";

/// The plot colours, in declaration order, repeating.
const PLOT_COLORS: [Rgba8; 3] = [EMA_COLOR, CVD_COLOR, AVWAP_COLOR];

/// What a script declares itself as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    /// `indicator()`: draws, and its alerts only ring.
    Indicator,
    /// `strategy()`: an alert's side is an entry intent.
    Strategy,
}

/// What the body declared on its first run.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    pub kind: ScriptKind,
    pub title: String,
    pub overlay: bool,
    /// Each `input.*`, in call order: the edit form.
    pub inputs: Vec<InputSpec>,
    /// Each `plot` title, in call order.
    pub plots: Vec<String>,
}

/// One `alert(message, { side })`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub message: String,
    pub side: Side,
}

/// What the body left for one committed bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BarOutput {
    /// One value per declared plot; NaN draws nothing.
    pub plots: Vec<f64>,
    pub alerts: Vec<Alert>,
}

/// Why a script does not load or a bar does not run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct JsError {
    /// The stable code: the engine's `JS_*`, or `JS_DECLARATION`.
    pub code: &'static str,
    /// The trader's line, when the engine names one inside the body.
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{} line {line}: {}", self.code, self.message),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

impl JsError {
    /// How to fix it, as one sentence an author acts on.
    #[must_use]
    pub fn fix(&self) -> &'static str {
        fix(self.code)
    }
}

/// How to fix an error of stable `code`, as one sentence.
#[must_use]
pub fn fix(code: &str) -> &'static str {
    match code {
        "JS_SYNTAX" => "close every bracket, brace and quote on that line, as plain JavaScript",
        "JS_THROWN" => "guard the value that line reads, for example with isNaN() before using it",
        "JS_DECLARATION" => "call indicator(title) or strategy(title) once, before any other call",
        "JS_OUT_OF_FUEL" | "JS_OUT_OF_TIME" => {
            "do less work per bar: loop over at most a few hundred bars and keep sums in state"
        }
        "JS_OUT_OF_MEMORY" => "keep less in state: store numbers, not growing arrays",
        "JS_BAD_VALUE" => "pass numbers, strings and plain objects only",
        _ => "read the message and the contract that script.api returns",
    }
}

/// The templates `script.api` hands an author: one indicator, one alarm and
/// one strategy, each a complete script that loads as written.
pub const TEMPLATES: [(&str, &str); 3] = [
    (
        "indicator",
        include_str!("javascript/templates/indicator.js"),
    ),
    ("alarm", include_str!("javascript/templates/alarm.js")),
    ("strategy", include_str!("javascript/templates/strategy.js")),
];

/// One loaded script and its window.
pub struct JsScript {
    runtime: &'static dyn ScriptRuntime,
    /// The wrapped body and the prelude: what every load runs.
    source: String,
    /// The body's line count, to tell its lines from the prelude's.
    lines: usize,
    /// `None` after a fault, which may leave the engine unusable.
    loaded: Option<Box<dyn Script>>,
    /// Whether the loaded engine's window differs from [`Self::window`].
    resend: bool,
    declaration: Declaration,
    /// The inputs the body reads, by title.
    inputs: Value,
    window: VecDeque<Value>,
    /// The state after the last committed bar, as the script's JSON text.
    state: Option<String>,
    /// Bars per call: [`BATCH_BARS`], or 1 once a batch faulted.
    batch: usize,
}

impl JsScript {
    /// Load `source` on `runtime` and read its declaration, with every input
    /// at its default.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading or on the declaring run, or a script
    /// that declares neither `indicator()` nor `strategy()`.
    pub fn load(runtime: &'static dyn ScriptRuntime, source: &str) -> Result<Self, JsError> {
        let wrapped = format!("{BODY_OPEN}{source}\n}}\n{PRELUDE}");
        let lines = source.lines().count().max(1);
        let (loaded, declared) = start(runtime, &wrapped).map_err(|fault| error(&fault, lines))?;
        let declaration = declaration(&declared)?;
        let mut script = Self {
            runtime,
            source: wrapped,
            lines,
            loaded: Some(loaded),
            resend: false,
            inputs: Value::Null,
            declaration,
            window: VecDeque::new(),
            state: None,
            batch: BATCH_BARS,
        };
        let defaults: Vec<_> = (script.declaration.inputs.iter())
            .map(InputSpec::default_value)
            .collect();
        script.set_inputs(&defaults);
        Ok(script)
    }

    #[must_use]
    pub fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    /// The body reads `values`, one per declared input in order, as
    /// [`crate::bind_by_position`] binds them.
    pub fn set_inputs(&mut self, values: &[InputValue]) {
        let inputs = (self.declaration.inputs.iter().zip(values))
            .map(|(spec, value)| (spec.name().to_owned(), input_json(value)))
            .collect::<Map<_, _>>();
        self.inputs = Value::Object(inputs);
    }

    /// Commit `bars`, oldest first, handing `each` every bar's output in
    /// order. `account` is the `position` and `fills` a strategy reads, as
    /// JSON; `Null` reads flat. The fills reach the first bar only.
    ///
    /// # Errors
    ///
    /// The offset in `bars` of the bar that faulted, and why; the bars before
    /// it stay committed.
    pub fn run(
        &mut self,
        bars: &[IndicatorBar],
        account: &Value,
        mut each: impl FnMut(BarOutput),
    ) -> Result<(), (usize, JsError)> {
        let later = json!({ "position": account.get("position") });
        let mut done = 0;
        while done < bars.len() {
            let take = self.batch.min(bars.len() - done);
            let rows: Vec<Value> = bars[done..done + take].iter().map(row).collect();
            // Only the call that runs the first bar reads the account's fills.
            let account = if done == 0 { account } else { &later };
            let (outputs, state) = match self.call(&rows, account, false) {
                Ok(ran) => ran,
                Err(_) if take > 1 => {
                    self.batch = 1;
                    continue;
                }
                Err(error) => return Err((done, error)),
            };
            for (row, output) in rows.into_iter().zip(outputs) {
                self.window.push_back(row);
                if self.window.len() > WINDOW_BARS {
                    self.window.pop_front();
                }
                each(output);
            }
            self.state = Some(state);
            done += take;
        }
        Ok(())
    }

    /// The plots the body draws for the forming bar `bar`, which is not kept.
    ///
    /// # Errors
    ///
    /// Why the body did not run.
    pub fn preview(&mut self, bar: &IndicatorBar) -> Result<Vec<f64>, JsError> {
        let (outputs, _) = self.call(&[row(bar)], &Value::Null, true)?;
        Ok(outputs
            .into_iter()
            .next()
            .map(|output| output.plots)
            .unwrap_or_default())
    }

    /// The series was rebuilt: no bar is committed.
    pub fn reset(&mut self) {
        self.window.clear();
        self.state = None;
        self.resend = true;
        self.batch = BATCH_BARS;
    }

    /// One call over `rows` from the committed state; a fresh load first
    /// when the last call faulted.
    fn call(
        &mut self,
        rows: &[Value],
        account: &Value,
        preview: bool,
    ) -> Result<(Vec<BarOutput>, String), JsError> {
        let mut loaded = match self.loaded.take() {
            Some(loaded) => loaded,
            None => {
                self.resend = true;
                start(self.runtime, &self.source)
                    .map_err(|fault| error(&fault, self.lines))?
                    .0
            }
        };
        let mut input = json!({
            "bars": rows,
            "state": self.state,
            "inputs": self.inputs,
            "position": account.get("position"),
            "fills": account.get("fills"),
            "preview": preview,
        });
        if self.resend {
            input["window"] = Value::Array(self.window.iter().cloned().collect());
        }
        let bars = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let fuel = BAR_FUEL.saturating_mul(bars + u64::from(self.resend));
        let output = loaded
            .call(RUN, &input, fuel)
            .map_err(|fault| error(&fault, self.lines))?;
        let ran = ran(&output).ok_or_else(|| JsError {
            code: "JS_BAD_VALUE",
            line: None,
            message: "the host prelude answered in a shape the host does not read".to_owned(),
        })?;
        self.loaded = Some(loaded);
        self.resend = false;
        Ok(ran)
    }
}

/// A fresh load of the wrapped source and its declaring run.
fn start(
    runtime: &'static dyn ScriptRuntime,
    source: &str,
) -> Result<(Box<dyn Script>, Value), ScriptFault> {
    let mut loaded = runtime.load(source, LIMITS)?;
    let declared = loaded.call(DECLARE, &Value::Null, BAR_FUEL)?;
    Ok((loaded, declared))
}

/// An engine fault at the trader's line: the innermost frame inside the
/// body, or the body's end for a syntax error past it, such as a missing `}`.
fn error(fault: &ScriptFault, lines: usize) -> JsError {
    let body = 2..=lines + 1;
    let inside = fault.lines().iter().find(|line| body.contains(line));
    let line = match (inside, fault) {
        (Some(line), _) => Some(line - 1),
        (None, ScriptFault::Syntax { .. }) if !fault.lines().is_empty() => Some(lines),
        (None, _) => None,
    };
    JsError {
        code: fault.code(),
        line,
        message: fault.to_string(),
    }
}

/// The outputs and the state text `__quantickRun` returned.
fn ran(output: &Value) -> Option<(Vec<BarOutput>, String)> {
    let state = output.get("state")?.as_str()?.to_owned();
    let outputs = (output.get("results")?.as_array()?.iter())
        .map(|result| {
            let [plots, alerts] = result.as_array()?.as_slice() else {
                return None;
            };
            let plots = (plots.as_array()?.iter())
                .map(|text| {
                    let value = text.as_str()?.parse::<f64>().ok()?;
                    Some(if value.is_finite() { value } else { f64::NAN })
                })
                .collect::<Option<_>>()?;
            let alerts = (alerts.as_array()?.iter())
                .map(|alert| {
                    let [message, side] = alert.as_array()?.as_slice() else {
                        return None;
                    };
                    let side = match side.as_str()? {
                        "buy" => Side::Buy,
                        "sell" => Side::Sell,
                        _ => return None,
                    };
                    let message = message.as_str()?.to_owned();
                    Some(Alert { message, side })
                })
                .collect::<Option<_>>()?;
            Some(BarOutput { plots, alerts })
        })
        .collect::<Option<_>>()?;
    Some((outputs, state))
}

/// What the declaring run read, or the sentence the trader reads.
fn declaration(declared: &Value) -> Result<Declaration, JsError> {
    let refused = |message: &str| JsError {
        code: "JS_DECLARATION",
        line: None,
        message: message.to_owned(),
    };
    let opened = (declared.get("declared").and_then(Value::as_object)).ok_or_else(|| {
        refused("the script opens with neither indicator(\"Title\") nor strategy(\"Title\")")
    })?;
    let unread = || refused("the host prelude declared in a shape the host does not read");
    let kind = match opened.get("kind").and_then(Value::as_str) {
        Some("indicator") => ScriptKind::Indicator,
        Some("strategy") => ScriptKind::Strategy,
        _ => return Err(unread()),
    };
    let list = |key: &str| {
        declared
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(unread)
    };
    Ok(Declaration {
        kind,
        title: (opened.get("title").and_then(Value::as_str))
            .ok_or_else(unread)?
            .to_owned(),
        overlay: (opened.get("overlay").and_then(Value::as_bool)).ok_or_else(unread)?,
        inputs: (list("inputs")?.iter())
            .map(input_spec)
            .collect::<Option<_>>()
            .ok_or_else(unread)?,
        plots: (list("plots")?.iter())
            .map(|title| title.as_str().map(str::to_owned))
            .collect::<Option<_>>()
            .ok_or_else(unread)?,
    })
}

/// One `input.*` call as the edit form's input: the one mapping every
/// script's form goes through. Numbers arrive as text, which parses exactly.
fn input_spec(declared: &Value) -> Option<InputSpec> {
    let title = declared.get("title")?.as_str()?.to_owned();
    let name = title.clone();
    let default = declared.get("default")?;
    Some(match declared.get("type")?.as_str()? {
        "int" => InputSpec::Int {
            name,
            title,
            default: default.as_str()?.parse().ok()?,
            min: bound(declared, "min")?,
            max: bound(declared, "max")?,
            step: None,
            options: Vec::new(),
        },
        "float" => InputSpec::Float {
            name,
            title,
            default: default.as_str()?.parse().ok()?,
            min: bound(declared, "min")?,
            max: bound(declared, "max")?,
            step: None,
            options: Vec::new(),
        },
        "bool" => InputSpec::Bool {
            name,
            title,
            default: default.as_bool()?,
        },
        "string" => InputSpec::Str {
            name,
            title,
            default: default.as_str()?.to_owned(),
            options: Vec::new(),
        },
        _ => return None,
    })
}

/// An input's `min` or `max`: `Some(None)` when absent.
fn bound<T: FromStr>(declared: &Value, key: &str) -> Option<Option<T>> {
    match declared.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(text)) => text.parse().ok().map(Some),
        Some(_) => None,
    }
}

fn input_json(value: &InputValue) -> Value {
    match value {
        InputValue::Int(value) => json!(value),
        InputValue::Float(value) => json!(value),
        InputValue::Bool(value) => json!(value),
        InputValue::Str(value) => json!(value),
        // Never declared by a script.
        InputValue::Color(_) | InputValue::Source(_) => Value::Null,
    }
}

/// A bar as the prelude pushes it, in the series' order; `null` is `NaN`.
fn row(bar: &IndicatorBar) -> Value {
    json!([
        bar.open,
        bar.high,
        bar.low,
        bar.close,
        bar.volume(),
        bar.buy_volume,
        bar.sell_volume,
        bar.trade_count,
        bar.open_time,
        bar.poc,
    ])
}

/// A JavaScript script drawn on the chart.
pub struct JsIndicator {
    script: JsScript,
    descriptor: IndicatorDescriptor,
    values: Vec<InputValue>,
    plots: PlotBuffer,
}

impl JsIndicator {
    /// Load `source` on `runtime`, its inputs at their defaults.
    ///
    /// # Errors
    ///
    /// Why [`JsScript::load`] refused it.
    pub fn load(runtime: &'static dyn ScriptRuntime, source: &str) -> Result<Self, JsError> {
        let script = JsScript::load(runtime, source)?;
        let declared = script.declaration();
        let plots = (declared.plots.iter().enumerate())
            .map(|(index, title)| PlotSpec {
                id: PlotId::new(index),
                title: title.clone(),
                style: PlotStyle::Line,
                base_color: PLOT_COLORS[index % PLOT_COLORS.len()],
                width: PLOT_WIDTH_PT,
                offset: 0,
                marker: None,
            })
            .collect::<Vec<_>>();
        let descriptor = IndicatorDescriptor {
            title: declared.title.clone(),
            short_title: None,
            overlay: declared.overlay,
            plots,
            inputs: declared.inputs.clone(),
            fills: Vec::new(),
        };
        Ok(Self {
            values: descriptor
                .inputs
                .iter()
                .map(InputSpec::default_value)
                .collect(),
            plots: PlotBuffer::for_plots(&descriptor.plots),
            descriptor,
            script,
        })
    }

    /// This indicator with `values`, one per declared input in order, as
    /// [`crate::bind_by_position`] binds them.
    #[must_use]
    pub fn with_inputs(mut self, values: Vec<InputValue>) -> Self {
        self.script.set_inputs(&values);
        self.values = values;
        self
    }
}

impl Indicator for JsIndicator {
    fn descriptor(&self) -> &IndicatorDescriptor {
        &self.descriptor
    }

    fn plots(&self) -> &PlotBuffer {
        &self.plots
    }

    fn on_close(&mut self, bar: &IndicatorBar, ctx: &mut Ctx<'_>) -> Result<(), EvalError> {
        self.on_close_many(std::slice::from_ref(bar), ctx.bar_index, ctx.cvd)
    }

    fn on_close_many(
        &mut self,
        bars: &[IndicatorBar],
        first: usize,
        _cvd: &[f64],
    ) -> Result<(), EvalError> {
        let plots = &mut self.plots;
        (self.script)
            .run(bars, &Value::Null, |output| plots.push_row(&output.plots))
            .map_err(|(offset, error)| EvalError {
                bar_index: first + offset,
                message: error.to_string(),
            })
    }

    fn preview(
        &mut self,
        partial: &IndicatorBar,
        ctx: &mut Ctx<'_>,
    ) -> Result<PreviewFrame, EvalError> {
        let row = self.script.preview(partial).map_err(|error| EvalError {
            bar_index: ctx.bar_index,
            message: error.to_string(),
        })?;
        Ok(PreviewFrame::new(row))
    }

    fn reset(&mut self) {
        self.plots.clear();
        self.script.reset();
    }

    fn input_values(&self) -> Vec<InputValue> {
        self.values.clone()
    }
}
