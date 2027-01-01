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
//!   whole budget and the shell's deadline. A bar's `book.events` earn it
//!   more, by their number.
//! - **Order-flow data on request.** A script that names kinds in `data`
//!   reads them for the bar being run only ([`script_flow`](crate::script_flow));
//!   a call carries at most [`MAX_CALL_BYTES`] of it, so a heavy ladder
//!   means fewer bars per call, never less data.
//! - **Drawings by key.** `draw.*` calls apply in bar order to the script's
//!   [`ObjectStore`] ([`script_drawings`](crate::script_drawings)), which
//!   outlives a fresh load; a preview's drawings are its own and are dropped
//!   with it.
//! - **Faults name the trader's line** when the engine knows it: [`JsError`]
//!   reads `CODE line N: ...`. A runaway names none.
//!
//! [`JsScript`] is the run every consumer shares; [`JsIndicator`] draws it on
//! the chart, and `strategy` arms it as an alarm or a strategy. A `lock()`
//! runs over no bars: [`LockScript`] asks it about one order at a time, and
//! [`JsScript::load`] refuses it.

use std::collections::VecDeque;
use std::fmt;
use std::str::FromStr;

use quantick_engine::Side;
use rust_decimal::Decimal;
use serde_json::{Map, Value, json};

use crate::bar::IndicatorBar;
use crate::indicator::{Ctx, EvalError, Indicator, IndicatorDescriptor};
use crate::input::{InputDetails, InputSpec, InputValue, Looser, SourceId};
use crate::native::{AVWAP_COLOR, CVD_COLOR, EMA_COLOR, PLOT_WIDTH_PT};
use crate::objects::{AtLimit, ObjectSnapshot, ObjectStore};
use crate::output::{
    MarkerLocation, MarkerShape, MarkerSpec, PlotBuffer, PlotId, PlotSpec, PlotStyle, PreviewFrame,
    Rgba8,
};
use crate::script_drawings;
use crate::script_flow::{self, Kind, MAX_CALL_BYTES};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

#[cfg(any(test, feature = "test-support"))]
pub mod fake;

mod detached;
#[cfg(test)]
mod flow_tests;
mod lock;
mod lock_question;
mod lock_sample;
mod warm_up;
pub use detached::{Detached, Progress};
pub use lock::{
    AskKind, BarsRead, DAY_CLOSES, Fact, JS_LOCK, LockAnswer, LockAsk, LockBar, LockClose, LockDay,
    LockDeclaration, LockMoney, LockOrder, LockPosition, LockScript, LockStop, Missing,
    QUESTION_LIMIT, Stood, ask_together,
};
pub use lock_question::{LockReply, replies_json};
pub use lock_sample::{SAMPLE_FIGURES, Sampled, Samples};
pub use warm_up::{WarmingUp, Warmth};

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

/// The most bars one call commits. Each bar of a batch, and a resent window,
/// gets one bar's fuel and one bar's share of the shell's deadline.
pub const BATCH_BARS: usize = 64;

/// How many bars back a series reaches: `close[499]` is the oldest.
pub const WINDOW_BARS: usize = 500;

/// The host prelude every script runs on; `script-lint` reads its names.
pub const PRELUDE: &str = include_str!("javascript/prelude.js");

/// The wrapper's first line, so the trader's line `N` is loaded line `N + 1`.
const BODY_OPEN: &str = "function __quantickBody() { \"use strict\";\n";

const DECLARE: &str = "__quantickDeclare";
const RUN: &str = "__quantickRun";

/// The colours of plots that name none, in declaration order, repeating.
const PLOT_COLORS: [Rgba8; 3] = [EMA_COLOR, CVD_COLOR, AVWAP_COLOR];

/// What a script declares itself as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptKind {
    /// `indicator()`: draws, and its alerts only ring.
    Indicator,
    /// `strategy()`: `strategy.entry` is its entry intent, or an alert's side
    /// in a script that never names it.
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
    /// Each `plot` and `plotshape`, in call order, with the look it asked for.
    pub plots: Vec<PlotSpec>,
    /// The order-flow data it named in `data`, in the order named, and what
    /// that implies.
    pub data: Vec<&'static str>,
    /// What a new drawing does when its kind is full (`drawings`).
    pub at_limit: AtLimit,
}

/// One `alert(message, { side })` or `strategy.entry(side, options)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub message: String,
    pub side: Side,
    pub entry: Entry,
}

/// What a signal asks of an instance that places orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Entry {
    /// Enter, with the legs the instance says: none are stated.
    #[default]
    Unstated,
    /// In price, from the close of the bar the alert was raised on; zero is
    /// no leg.
    Stated { stop: Decimal, gain: Decimal },
    /// A stated distance is not a number above zero: no order may rest on it.
    Invalid,
    /// An alert that is no entry: it rings and places nothing.
    RingOnly,
}

/// What the body left for one committed bar.
#[derive(Debug, Clone, PartialEq)]
pub struct BarOutput {
    /// One value per declared plot; NaN draws nothing.
    pub plots: Vec<f64>,
    pub alerts: Vec<Alert>,
    /// The candle colour `barcolor()` asked for; `None` leaves the chart's.
    pub paint: Option<Rgba8>,
    /// A preview's drawings, when it drew or was refused: its calls as a
    /// layer over the committed set, which they leave untouched. `None` on a
    /// committed bar, whose calls land in [`JsScript::drawings`].
    pub drawn: Option<ObjectSnapshot>,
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

/// The code of a script that threw.
const JS_THROWN: &str = "JS_THROWN";

/// How to fix an error of stable `code`, as one sentence.
#[must_use]
pub fn fix(code: &str) -> &'static str {
    match code {
        "JS_SYNTAX" => "close every bracket, brace and quote on that line, as plain JavaScript",
        JS_THROWN => {
            "correct the name that line reads, or guard its value before using it: isNaN() for a number of a bar, .unknown for a fact of a lock's question"
        }
        "JS_DECLARATION" => {
            "open with one of indicator(title), strategy(title) or lock(title, reads, answer), the one this place takes, once and before any other call"
        }
        JS_LOCK => {
            "open it with indicator(title) or strategy(title), or save it with role lock and watch it with trade.lock.script.watch"
        }
        lock::JS_LOCK_READS => {
            "name each timeframe as a chart does and how many bars, such as { bars: { \"1m\": 5 } }"
        }
        lock::JS_LOCK_ANSWER => {
            "answer nothing, { warn }, { trim, reason } or { refuse }, each with a sentence; `question` goes beside `warn` or `refuse`"
        }
        "JS_OUT_OF_FUEL" | "JS_OUT_OF_TIME" => {
            "do less work per bar, or per question of a lock: loop over at most a few hundred bars, and keep sums over bars in state"
        }
        "JS_OUT_OF_MEMORY" => "keep less in state: store numbers, not growing arrays",
        "JS_HOST" | "JS_LATE" => {
            "call again in a moment; the script itself needs no change unless this keeps coming back"
        }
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

/// The template of a `lock()`, which no place that takes [`TEMPLATES`] loads.
pub const LOCK_TEMPLATE: &str = include_str!("javascript/templates/lock.js");

/// A lock to count as it stands: an entry's risk to the extreme of the last
/// candles, in the total with what is held and resting.
pub const ENTRY_RISK_LOCK: &str = include_str!("javascript/templates/entry_risk.js");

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
    /// The inputs the body reads, by name.
    inputs: Value,
    window: VecDeque<Value>,
    /// The state after the last committed bar, as the script's JSON text.
    state: Option<String>,
    /// Bars per call: [`BATCH_BARS`], or 1 once a batch faulted.
    batch: usize,
    /// The running sum of every committed bar's delta: the `cvd` series.
    cvd: f64,
    /// The kinds of order-flow data the script named.
    flow: Vec<&'static Kind>,
    /// The drawings of every committed bar.
    drawings: ObjectStore,
    /// The index of the next bar to commit.
    bar: i64,
}

impl JsScript {
    /// Load `source` on `runtime` and read its declaration, with every input
    /// at its default.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading or on the declaring run, a script
    /// that declares neither `indicator()` nor `strategy()`, or a `lock()`
    /// ([`JS_LOCK`]).
    pub fn load(runtime: &'static dyn ScriptRuntime, source: &str) -> Result<Self, JsError> {
        let (wrapped, lines) = wrap(source);
        let (loaded, declared) = start(runtime, &wrapped).map_err(|fault| error(&fault, lines))?;
        let declaration = declaration(&declared)?;
        let flow = (script_flow::KINDS.into_iter())
            .filter(|kind| declaration.data.contains(&kind.name))
            .collect();
        let drawings = ObjectStore::new(declaration.at_limit);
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
            cvd: 0.0,
            flow,
            drawings,
            bar: 0,
        };
        let defaults: Vec<_> = (script.declaration.inputs.iter())
            .map(InputSpec::default_value)
            .collect();
        script.set_inputs(&defaults);
        Ok(script)
    }

    /// Whether the script named the order-flow data `kind`.
    #[must_use]
    pub fn reads(&self, kind: &str) -> bool {
        self.flow.iter().any(|named| named.name == kind)
    }

    #[must_use]
    pub fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    /// The drawings of every committed bar.
    #[must_use]
    pub fn drawings(&self) -> &ObjectStore {
        &self.drawings
    }

    /// The body reads `values`, one per declared input in order, as
    /// [`crate::bind_by_position`] binds them.
    pub fn set_inputs(&mut self, values: &[InputValue]) {
        self.inputs = inputs_json(&self.declaration.inputs, values);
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
            let (take, flow) = self.flow_for(&bars[done..]);
            let mut cvd = self.cvd;
            let rows: Vec<Value> = (bars[done..done + take].iter())
                .map(|bar| {
                    cvd += bar.delta();
                    row(bar, cvd)
                })
                .collect();
            // Only the call that runs the first bar reads the account's fills.
            let account = if done == 0 { account } else { &later };
            let (outputs, state) = match self.call(&rows, flow, account, false) {
                Ok(ran) => ran,
                Err(_) if take > 1 => {
                    self.batch = 1;
                    continue;
                }
                Err(error) => return Err((done, error)),
            };
            for (row, (output, drawn)) in rows.into_iter().zip(outputs) {
                self.window.push_back(row);
                if self.window.len() > WINDOW_BARS {
                    self.window.pop_front();
                }
                if let Some(drawn) = drawn {
                    script_drawings::apply(&mut self.drawings, &drawn, self.bar);
                }
                self.bar += 1;
                each(output);
            }
            self.state = Some(state);
            self.cvd = cvd;
            done += take;
        }
        Ok(())
    }

    /// What the body draws for the forming bar `bar`, which is not kept.
    ///
    /// # Errors
    ///
    /// Why the body did not run.
    pub fn preview(&mut self, bar: &IndicatorBar) -> Result<BarOutput, JsError> {
        let staged = row(bar, self.cvd + bar.delta());
        let flow =
            (!self.flow.is_empty()).then(|| vec![script_flow::bar_json(&self.flow, &bar.flow)]);
        let (outputs, _) = self.call(&[staged], flow, &Value::Null, true)?;
        let (mut output, drawn) = outputs.into_iter().next().ok_or_else(|| JsError {
            code: "JS_BAD_VALUE",
            line: None,
            message: "the host prelude previewed no bar".to_owned(),
        })?;
        output.drawn = drawn.map(|drawn| {
            let mut preview = self.drawings.preview();
            script_drawings::apply(&mut preview, &drawn, self.bar);
            preview.snapshot()
        });
        Ok(output)
    }

    /// The series was rebuilt: no bar is committed.
    pub fn reset(&mut self) {
        self.window.clear();
        self.state = None;
        self.resend = true;
        self.batch = BATCH_BARS;
        self.cvd = 0.0;
        self.drawings.reset();
        self.bar = 0;
    }

    /// How many of `bars` the next call commits, and the order-flow data of
    /// each when the script named any: at most the batch, and no more data
    /// than [`MAX_CALL_BYTES`] unless one bar alone holds more.
    fn flow_for(&self, bars: &[IndicatorBar]) -> (usize, Option<Vec<Value>>) {
        let most = self.batch.min(bars.len());
        if self.flow.is_empty() {
            return (most, None);
        }
        let mut flow = Vec::new();
        let mut bytes = 0;
        for bar in &bars[..most] {
            let globals = script_flow::bar_json(&self.flow, &bar.flow);
            bytes += script_flow::json_bytes(&globals);
            if !flow.is_empty() && bytes > MAX_CALL_BYTES {
                break;
            }
            flow.push(globals);
        }
        (flow.len(), Some(flow))
    }

    /// One call over `rows`, with each row's order-flow data `flow`, from
    /// the committed state; a fresh load first when the last call faulted.
    fn call(
        &mut self,
        rows: &[Value],
        flow: Option<Vec<Value>>,
        account: &Value,
        preview: bool,
    ) -> Result<(Vec<Ran>, String), JsError> {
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
            input["drawn"] = script_drawings::mirror(&self.drawings);
        }
        let earned = flow.as_deref().map_or(0, script_flow::budget);
        if let Some(flow) = flow {
            input["flow"] = Value::Array(flow);
        }
        let bars = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let fuel = BAR_FUEL.saturating_mul(bars + u64::from(self.resend) + earned);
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

/// `source` as every load runs it, and its line count.
fn wrap(source: &str) -> (String, usize) {
    let wrapped = format!("{BODY_OPEN}{source}\n}}\n{PRELUDE}");
    (wrapped, source.lines().count().max(1))
}

/// A fresh load of the wrapped source and its declaring run.
fn start(
    runtime: &'static dyn ScriptRuntime,
    source: &str,
) -> Result<(Box<dyn Script>, Value), ScriptFault> {
    let mut loaded = runtime.load(source, LIMITS)?;
    let kinds = json!({ "data": script_flow::catalogue(), "draw": script_drawings::catalogue() });
    let declared = loaded.call(DECLARE, &kinds, BAR_FUEL)?;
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

/// One bar's output, and its drawing calls when it made any.
type Ran = (BarOutput, Option<Value>);

/// The outputs and the state text `__quantickRun` returned.
fn ran(output: &Value) -> Option<(Vec<Ran>, String)> {
    let state = output.get("state")?.as_str()?.to_owned();
    let outputs = (output.get("results")?.as_array()?.iter())
        .map(|result| {
            let (plots, alerts, paint, drawn) = match result.as_array()?.as_slice() {
                [plots, alerts, paint] => (plots, alerts, paint, None),
                [plots, alerts, paint, Value::Null] => (plots, alerts, paint, None),
                [plots, alerts, paint, drawn] => (plots, alerts, paint, Some(drawn.clone())),
                _ => return None,
            };
            let paint = match paint {
                Value::Null => None,
                paint => Some(hex_color(paint.as_str()?)?),
            };
            let plots = (plots.as_array()?.iter())
                .map(|text| {
                    let value = text.as_str()?.parse::<f64>().ok()?;
                    Some(if value.is_finite() { value } else { f64::NAN })
                })
                .collect::<Option<_>>()?;
            let alerts = (alerts.as_array()?.iter())
                .map(|alert| {
                    let (message, side, entry) = match alert.as_array()?.as_slice() {
                        [message, side] => (message, side, Entry::Unstated),
                        [message, side, Value::Null] => (message, side, Entry::Invalid),
                        [message, side, Value::Bool(false)] => (message, side, Entry::RingOnly),
                        [message, side, stated] => (message, side, distances(stated)?),
                        _ => return None,
                    };
                    let side = match side.as_str()? {
                        "buy" => Side::Buy,
                        "sell" => Side::Sell,
                        _ => return None,
                    };
                    let message = message.as_str()?.to_owned();
                    Some(Alert {
                        message,
                        side,
                        entry,
                    })
                })
                .collect::<Option<_>>()?;
            let output = BarOutput {
                plots,
                alerts,
                paint,
                drawn: None,
            };
            Some((output, drawn))
        })
        .collect::<Option<_>>()?;
    Some((outputs, state))
}

/// `[stop, gain]` as the prelude writes them, decimal text to 8 places.
fn distances(stated: &Value) -> Option<Entry> {
    let [stop, gain] = stated.as_array()?.as_slice() else {
        return None;
    };
    let read = |text: &Value| Some(Decimal::from_str(text.as_str()?).ok()?.normalize());
    Some(Entry::Stated {
        stop: read(stop)?,
        gain: read(gain)?,
    })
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
        Some("lock") => return Err(lock::not_here()),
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
        plots: (list("plots")?.iter().enumerate())
            .map(|(index, plot)| plot_spec(index, plot))
            .collect::<Option<_>>()
            .ok_or_else(unread)?,
        at_limit: match opened.get("drawings") {
            None | Some(Value::Null) => AtLimit::Refuse,
            Some(name) => AtLimit::parse(name.as_str().ok_or_else(unread)?).ok_or_else(unread)?,
        },
        data: match opened.get("data") {
            None | Some(Value::Null) => Vec::new(),
            Some(data) => (data.as_array().ok_or_else(unread)?.iter())
                .map(|name| Some(script_flow::kind(name.as_str()?)?.name))
                .collect::<Option<_>>()
                .ok_or_else(unread)?,
        },
    })
}

/// One `plot` or `plotshape` as the chart draws it: the colour, width and
/// style it named, else the palette's colour and the default width.
fn plot_spec(index: usize, declared: &Value) -> Option<PlotSpec> {
    let base_color = match declared.get("color")? {
        Value::Null => PLOT_COLORS[index % PLOT_COLORS.len()],
        color => hex_color(color.as_str()?)?,
    };
    let width = match declared.get("linewidth")? {
        Value::Null => PLOT_WIDTH_PT,
        #[expect(clippy::cast_possible_truncation, reason = "a width of at most 10")]
        width => width.as_f64()? as f32,
    };
    let marker = match declared.get("marker")? {
        Value::Null => None,
        marker => Some(MarkerSpec {
            shape: match marker.get("style")?.as_str()? {
                "triangleup" => MarkerShape::TriangleUp,
                "triangledown" => MarkerShape::TriangleDown,
                _ => return None,
            },
            location: match marker.get("location")?.as_str()? {
                "abovebar" => MarkerLocation::AboveBar,
                "belowbar" => MarkerLocation::BelowBar,
                _ => return None,
            },
            text: None,
        }),
    };
    let style = match (&marker, declared.get("style")?.as_str()?) {
        // A marker column draws as Pine's `plotshape` does.
        (Some(_), _) => PlotStyle::Circles,
        (None, "line") => PlotStyle::Line,
        (None, "histogram") => PlotStyle::Histogram,
        _ => return None,
    };
    Some(PlotSpec {
        id: PlotId::new(index),
        title: declared.get("title")?.as_str()?.to_owned(),
        style,
        base_color,
        width,
        offset: 0,
        marker,
    })
}

/// `"#RRGGBBAA"`, as the prelude writes every colour.
pub(crate) fn hex_color(text: &str) -> Option<Rgba8> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 8)?;
    u32::from_str_radix(digits, 16).ok().map(Rgba8::from_u32)
}

/// One `input.*` call as the edit form's input: the one mapping every
/// script's form goes through. Numbers arrive as text, which parses exactly.
fn input_spec(declared: &Value) -> Option<InputSpec> {
    let title = declared.get("title")?.as_str()?.to_owned();
    let name = match declared.get("key") {
        None | Some(Value::Null) => title.clone(),
        Some(key) => key.as_str()?.to_owned(),
    };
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
            step: bound(declared, "step")?,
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
        "time" => InputSpec::Time {
            name,
            title,
            default: default.as_str()?.to_owned(),
        },
        "source" => InputSpec::Source {
            name,
            title,
            default: *SourceId::ALL
                .iter()
                .find(|source| source.as_str() == default.as_str().unwrap_or_default())?,
        },
        "color" => InputSpec::Color {
            name,
            title,
            default: hex_color(default.as_str()?)?,
        },
        _ => return None,
    })
}

/// What an `input.*` of a lock says besides its value's kind.
fn input_details(declared: &Value) -> Option<InputDetails> {
    let text = |key: &str| match declared.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(text) => Some(Some(text.as_str()?.to_owned())),
    };
    Some(InputDetails {
        unit: text("unit")?,
        hint: text("hint")?,
        looser: match text("looser")?.as_deref() {
            None => None,
            Some("up") => Some(Looser::Up),
            Some("down") => Some(Looser::Down),
            Some(_) => return None,
        },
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

/// What the body reads for its inputs: `values`, one per spec, by name.
fn inputs_json(specs: &[InputSpec], values: &[InputValue]) -> Value {
    let inputs = (specs.iter().zip(values))
        .map(|(spec, value)| (spec.name().to_owned(), input_json(value)))
        .collect::<Map<_, _>>();
    Value::Object(inputs)
}

fn input_json(value: &InputValue) -> Value {
    match value {
        InputValue::Int(value) => json!(value),
        InputValue::Float(value) => json!(value),
        InputValue::Bool(value) => json!(value),
        InputValue::Str(value) => json!(value),
        InputValue::Color(color) => json!(format!("#{:08X}", color.to_u32())),
        InputValue::Source(source) => json!(source.as_str()),
    }
}

/// A bar and its `cvd` as the prelude pushes them, in the series' order;
/// `null` is `NaN`.
fn row(bar: &IndicatorBar, cvd: f64) -> Value {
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
        cvd,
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
        let descriptor = IndicatorDescriptor {
            title: declared.title.clone(),
            short_title: None,
            overlay: declared.overlay,
            plots: declared.plots.clone(),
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

    fn is_strategy(&self) -> bool {
        self.script.declaration().kind == ScriptKind::Strategy
    }

    fn reads(&self, kind: &str) -> bool {
        self.script.reads(kind)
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
            .run(bars, &Value::Null, |output| {
                plots.push_row_painted(&output.plots, output.paint);
            })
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
        let output = self.script.preview(partial).map_err(|error| EvalError {
            bar_index: ctx.bar_index,
            message: error.to_string(),
        })?;
        let mut frame = PreviewFrame::new(output.plots);
        frame.paint = output.paint;
        frame.objects = output.drawn;
        Ok(frame)
    }

    fn reset(&mut self) {
        self.plots.clear();
        self.script.reset();
    }

    fn objects(&self) -> Option<&ObjectStore> {
        Some(self.script.drawings())
    }

    fn input_values(&self) -> Vec<InputValue> {
        self.values.clone()
    }
}
