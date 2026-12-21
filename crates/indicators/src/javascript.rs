//! A JavaScript indicator: `meta`, `params` and an `onBar` hook that returns
//! plot values, run on the engine the shell lends through [`ScriptRuntime`].
//!
//! The contract is `quantick.d.ts`, beside the port. Prices cross as decimal
//! strings, and so do the plot values coming back, so no JSON float parse
//! rounds them; the state crosses as the JSON text the script's own engine
//! wrote, which the host keeps and never parses.
//!
//! History is committed in batches: one hook call runs `onBar` over up to
//! [`BATCH_BARS`] bars inside the engine, so a warmup over thousands of bars
//! crosses to the engine's thread once per batch, not once per bar. A batch
//! that faults is run again one bar per call on a fresh load, and the
//! indicator stays at one bar per call: a script too heavy for a batch still
//! gets each bar's whole budget and deadline, and a fault names its bar.

use serde_json::{Map, Value, json};

use crate::bar::IndicatorBar;
use crate::indicator::{Ctx, EvalError, Indicator, IndicatorDescriptor};
use crate::input::{InputSpec, InputValue};
use crate::native::{AVWAP_COLOR, CVD_COLOR, EMA_COLOR, PLOT_WIDTH_PT};
use crate::output::{PlotBuffer, PlotId, PlotSpec, PlotStyle, PreviewFrame, Rgba8};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

/// What one load or one hook call may spend: the alarm and strategy hooks'
/// budget, which ADR 0005 measured, once for each bar of a [`BATCH_BARS`]
/// batch, so a batch never runs out of fuel where its bars one by one would
/// not. Every call keeps the host's deadline.
pub const INDICATOR_LIMITS: ScriptLimits = ScriptLimits {
    fuel: 8 * BATCH_BARS as u64,
    memory_bytes: 4 * 1024 * 1024,
};

/// The most bars one hook call commits. A plain moving average spends a few
/// microseconds a bar, so a batch stays far inside the 20 ms deadline and the
/// fuel; a heavier script falls back to one bar per call.
pub const BATCH_BARS: usize = 64;

/// The plot colours, in declaration order, repeating.
const PLOT_COLORS: [Rgba8; 3] = [EMA_COLOR, CVD_COLOR, AVWAP_COLOR];

const DECLARATIONS: &str = "__quantickIndicatorDeclarations";
const RUN: &str = "__quantickIndicatorRun";

/// The host's hooks, appended to every source. A top-level `const` is not a
/// property of the global object, so the host asks functions compiled in the
/// same scope. Numbers come back as text, which Rust parses exactly.
const HOST_SOURCE: &str = r"
;function __quantickIndicatorDeclarations() {
  const declared = typeof params === 'undefined' ? null : params;
  const listed = declared !== null && typeof declared === 'object' && !Array.isArray(declared);
  return {
    meta: typeof meta === 'undefined' ? null : meta,
    params: !listed ? declared : Object.keys(declared).map((name) => {
      const value = declared[name];
      const kind = Number.isInteger(value) ? 'integer' : typeof value;
      return [name, kind, typeof value === 'number' ? String(value) : value];
    }),
    onBar: typeof onBar === 'function',
  };
}
function __quantickIndicatorPlots(plots) {
  if (plots === null || typeof plots !== 'object' || Array.isArray(plots)) return plots;
  return Object.fromEntries(Object.entries(plots).map(([name, value]) => [
    name,
    typeof value === 'number' ? String(value)
      : value === null || value === undefined ? null : { not: typeof value },
  ]));
}
function __quantickIndicatorRun(input) {
  let state = input.state === null ? null : JSON.parse(input.state);
  const results = input.bars.map(({ index, bar }) => {
    const result = onBar({ index, time: bar.closeTime, bar, params: input.params, state });
    const isObject = result !== null && typeof result === 'object' && !Array.isArray(result);
    if (isObject && 'state' in result) state = result.state;
    // Through JSON on every bar, as a live bar's state crosses, even one
    // `onBar` only mutated, so a batch and one bar per call give the same rows.
    const text = JSON.stringify(state === undefined ? null : state);
    if (text === undefined) throw new TypeError('the state is not JSON: return an object, array, number, string or boolean');
    state = JSON.parse(text);
    if (result === null || result === undefined) return null;
    if (!isObject) return { not: typeof result };
    const { state: _, plots, ...rest } = result;
    return { plots: __quantickIndicatorPlots(plots), rest: Object.keys(rest) };
  });
  return { state: JSON.stringify(state === undefined ? null : state), results };
}
";

/// Why a JavaScript indicator does not load: a stable code and the reason.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct LoadError {
    pub code: &'static str,
    pub message: String,
}

fn declaration(message: impl Into<String>) -> LoadError {
    LoadError {
        code: "JS_DECLARATION",
        message: message.into(),
    }
}

fn fault_message(hook: &str, fault: &ScriptFault) -> String {
    format!("{}: {hook}: {fault}", fault.code())
}

/// One JavaScript indicator instance. The host keeps its state.
pub struct JsIndicator {
    runtime: &'static dyn ScriptRuntime,
    /// The script with [`HOST_SOURCE`] appended: what every load runs.
    source: String,
    loaded: Box<dyn Script>,
    descriptor: IndicatorDescriptor,
    values: Vec<InputValue>,
    plots: PlotBuffer,
    /// The state after the last committed bar, as the script's JSON text.
    state: Option<String>,
    /// Bars per hook call: [`BATCH_BARS`], or 1 once a batch faulted.
    batch: usize,
}

impl JsIndicator {
    /// Run `source` once on `runtime` and read what it declares, with the
    /// params' declared values. `name` titles it when `meta.title` is absent.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading, or the first declaration the
    /// contract does not allow.
    pub fn load(
        runtime: &'static dyn ScriptRuntime,
        name: &str,
        source: &str,
    ) -> Result<Self, LoadError> {
        let source = format!("{source}{HOST_SOURCE}");
        let engine = |fault: ScriptFault| LoadError {
            code: fault.code(),
            message: format!("load: {fault}"),
        };
        let mut loaded = runtime.load(&source, INDICATOR_LIMITS).map_err(engine)?;
        let declared = loaded.call(DECLARATIONS, &Value::Null).map_err(engine)?;
        let descriptor = descriptor(name, &declared)?;
        let values = descriptor
            .inputs
            .iter()
            .map(InputSpec::default_value)
            .collect();
        Ok(Self {
            runtime,
            source,
            loaded,
            plots: PlotBuffer::for_plots(&descriptor.plots),
            descriptor,
            values,
            state: None,
            batch: BATCH_BARS,
        })
    }

    /// This indicator with `values`, one per declared input in order, as
    /// [`crate::bind_by_position`] binds them.
    #[must_use]
    pub fn with_inputs(mut self, values: Vec<InputValue>) -> Self {
        self.values = values;
        self
    }

    /// The params as `onBar` reads them, by name.
    fn params(&self) -> Value {
        let params = (self.descriptor.inputs.iter().zip(&self.values))
            .map(|(spec, value)| {
                let value = match value {
                    InputValue::Int(value) => json!(value),
                    InputValue::Float(value) => json!(value),
                    InputValue::Bool(value) => json!(value),
                    InputValue::Str(value) => json!(value),
                    // Never declared by a script.
                    InputValue::Color(_) | InputValue::Source(_) => Value::Null,
                };
                (spec.name().to_owned(), value)
            })
            .collect::<Map<_, _>>();
        Value::Object(params)
    }

    /// One hook call over `bars`, the first at index `first`, from the
    /// committed state: each bar's row or the reason its result is refused,
    /// and the state after the last.
    fn call(&mut self, bars: &[IndicatorBar], first: usize) -> Result<Ran, ScriptFault> {
        let bars = (bars.iter().enumerate())
            .map(|(offset, bar)| json!({ "index": first + offset, "bar": bar_json(bar) }))
            .collect();
        let input = json!({
            "params": self.params(),
            "state": self.state,
            "bars": Value::Array(bars),
        });
        let output = self.loaded.call(RUN, &input)?;
        let bad = |why: &str| ScriptFault::BadValue {
            message: why.to_owned(),
        };
        let state = (output.get("state").and_then(Value::as_str))
            .ok_or_else(|| bad("the state did not come back as JSON text"))?
            .to_owned();
        let rows = (output.get("results").and_then(Value::as_array))
            .ok_or_else(|| bad("the results did not come back"))?
            .iter()
            .map(|result| self.row(result))
            .collect();
        Ok(Ran { rows, state })
    }

    /// One bar's plot values from what `onBar` returned.
    fn row(&self, result: &Value) -> Result<Vec<f64>, BadResult> {
        let mut row = vec![f64::NAN; self.descriptor.plots.len()];
        let result = match result {
            Value::Null => return Ok(row),
            Value::Object(result) => result,
            _ => return Err(BadResult("the results did not come back".to_owned())),
        };
        if let Some(kind) = result.get("not").and_then(Value::as_str) {
            return Err(BadResult(format!(
                "onBar returns an object, null or nothing, not a {kind}"
            )));
        }
        let extra = result.get("rest").and_then(Value::as_array);
        if let Some(key) = extra.and_then(|keys| keys.first()).and_then(Value::as_str) {
            return Err(BadResult(format!(
                "{key} is not a result key: return state and plots"
            )));
        }
        let plots = match result.get("plots") {
            None | Some(Value::Null) => return Ok(row),
            Some(Value::Object(plots)) => plots,
            Some(_) => {
                return Err(BadResult(
                    "plots must be an object of plot names".to_owned(),
                ));
            }
        };
        for (name, value) in plots {
            let at = (self.descriptor.plots.iter())
                .position(|plot| plot.title == *name)
                .ok_or_else(|| {
                    BadResult(format!("plots.{name} is not a plot meta.plots declares"))
                })?;
            row[at] = match value {
                Value::Null => f64::NAN,
                Value::String(text) => text
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite())
                    .unwrap_or(f64::NAN),
                other => {
                    let kind = other.get("not").and_then(Value::as_str).unwrap_or("value");
                    return Err(BadResult(format!(
                        "plots.{name} must be a number or null, not a {kind}"
                    )));
                }
            };
        }
        Ok(row)
    }

    /// A fresh load, after a fault that may have left the loaded script
    /// unusable.
    fn reload(&mut self, at: usize) -> Result<(), EvalError> {
        self.loaded = (self.runtime)
            .load(&self.source, INDICATOR_LIMITS)
            .map_err(|fault| EvalError {
                bar_index: at,
                message: fault_message("load", &fault),
            })?;
        Ok(())
    }
}

/// Why one bar's result is refused.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
struct BadResult(String);

/// What one hook call gave back.
struct Ran {
    rows: Vec<Result<Vec<f64>, BadResult>>,
    state: String,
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
        let mut done = 0;
        while done < bars.len() {
            let take = self.batch.min(bars.len() - done);
            let at = first + done;
            let ran = match self.call(&bars[done..done + take], at) {
                Ok(ran) => ran,
                Err(_) if take > 1 => {
                    self.batch = 1;
                    self.reload(at)?;
                    continue;
                }
                Err(fault) => {
                    return Err(EvalError {
                        bar_index: at,
                        message: fault_message("onBar", &fault),
                    });
                }
            };
            for (offset, row) in ran.rows.into_iter().enumerate() {
                let row = row.map_err(|why| EvalError {
                    bar_index: at + offset,
                    message: format!("JS_BAD_RESULT: onBar: {why}"),
                })?;
                self.plots.push_row(&row);
            }
            self.state = Some(ran.state);
            done += take;
        }
        Ok(())
    }

    fn preview(
        &mut self,
        partial: &IndicatorBar,
        ctx: &mut Ctx<'_>,
    ) -> Result<PreviewFrame, EvalError> {
        let failed = |message: String| EvalError {
            bar_index: ctx.bar_index,
            message,
        };
        let ran = (self.call(std::slice::from_ref(partial), ctx.bar_index))
            .map_err(|fault| failed(fault_message("onBar", &fault)))?;
        let row = (ran.rows.into_iter().next())
            .unwrap_or_else(|| Err(BadResult("the results did not come back".to_owned())))
            .map_err(|why| failed(format!("JS_BAD_RESULT: onBar: {why}")))?;
        Ok(PreviewFrame::new(row))
    }

    fn reset(&mut self) {
        self.plots.clear();
        self.state = None;
    }

    fn input_values(&self) -> Vec<InputValue> {
        self.values.clone()
    }
}

/// The descriptor `declared` asks for, as the contract allows it.
fn descriptor(name: &str, declared: &Value) -> Result<IndicatorDescriptor, LoadError> {
    let meta = (declared.get("meta").and_then(Value::as_object))
        .ok_or_else(|| declaration("the script declares no `meta` object"))?;
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let mut descriptor = IndicatorDescriptor {
        title: stem.to_owned(),
        short_title: None,
        overlay: false,
        plots: Vec::new(),
        inputs: Vec::new(),
        fills: Vec::new(),
    };
    let mut kind = false;
    for (key, value) in meta {
        match key.as_str() {
            "kind" => kind = value.as_str() == Some("indicator"),
            "title" => {
                descriptor.title = (value.as_str())
                    .ok_or_else(|| declaration("meta.title must be a string"))?
                    .to_owned();
            }
            "overlay" => {
                descriptor.overlay = (value.as_bool())
                    .ok_or_else(|| declaration("meta.overlay must be true or false"))?;
            }
            "plots" => descriptor.plots = plots(value)?,
            other => {
                return Err(declaration(format!(
                    "meta.{other} is not part of an indicator's contract"
                )));
            }
        }
    }
    if !kind {
        return Err(declaration(
            "meta.kind must be \"indicator\" for a script in the indicator library",
        ));
    }
    if descriptor.plots.is_empty() {
        return Err(declaration("meta.plots must name one plot at least"));
    }
    descriptor.inputs = match declared.get("params") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(params)) => params.iter().map(input).collect::<Result<_, _>>()?,
        Some(_) => return Err(declaration("params must be an object")),
    };
    if declared.get("onBar") != Some(&Value::Bool(true)) {
        return Err(declaration("an indicator defines onBar"));
    }
    Ok(descriptor)
}

/// `meta.plots`: distinct, non-empty names.
fn plots(value: &Value) -> Result<Vec<PlotSpec>, LoadError> {
    let refused = || declaration("meta.plots must be a list of distinct plot names");
    let names = value.as_array().ok_or_else(refused)?;
    let mut plots: Vec<PlotSpec> = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        let name = name
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(refused)?;
        if plots.iter().any(|plot| plot.title == name) {
            return Err(refused());
        }
        plots.push(PlotSpec {
            id: PlotId::new(index),
            title: name.to_owned(),
            style: PlotStyle::Line,
            base_color: PLOT_COLORS[index % PLOT_COLORS.len()],
            width: PLOT_WIDTH_PT,
            offset: 0,
            marker: None,
        });
    }
    Ok(plots)
}

/// One param, `[name, kind, value]` as the host hook lists it, as an input.
fn input(param: &Value) -> Result<InputSpec, LoadError> {
    let (name, kind, value) = match param.as_array().map(Vec::as_slice) {
        Some([Value::String(name), Value::String(kind), value]) => (name.clone(), kind, value),
        _ => return Err(declaration("params must be an object")),
    };
    let title = name.clone();
    let text = value.as_str().unwrap_or_default();
    let spec = match (kind.as_str(), value) {
        ("integer", _) if text.parse::<i64>().is_ok() => InputSpec::Int {
            name,
            title,
            default: text.parse().unwrap_or_default(),
            min: None,
            max: None,
            step: None,
            options: Vec::new(),
        },
        ("integer" | "number", _) => InputSpec::Float {
            default: (text.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .ok_or_else(|| declaration(format!("params.{name} must be a finite number")))?,
            name,
            title,
            min: None,
            max: None,
            step: None,
            options: Vec::new(),
        },
        ("boolean", Value::Bool(default)) => InputSpec::Bool {
            name,
            title,
            default: *default,
        },
        ("string", Value::String(default)) => InputSpec::Str {
            default: default.clone(),
            name,
            title,
            options: Vec::new(),
        },
        _ => {
            return Err(declaration(format!(
                "params.{name} must be a number, a boolean or a string"
            )));
        }
    };
    Ok(spec)
}

/// A bar as a script reads it: prices and volumes as decimal strings.
fn bar_json(bar: &IndicatorBar) -> Value {
    let decimal = |value: f64| Value::String(value.to_string());
    let mut fields = json!({
        "openTime": bar.open_time,
        "closeTime": bar.close_time,
        "open": decimal(bar.open),
        "high": decimal(bar.high),
        "low": decimal(bar.low),
        "close": decimal(bar.close),
        "buyVolume": decimal(bar.buy_volume),
        "sellVolume": decimal(bar.sell_volume),
        "trades": bar.trade_count,
    });
    if let (Some(poc), Some(fields)) = (bar.poc, fields.as_object_mut()) {
        fields.insert("poc".into(), decimal(poc));
    }
    fields
}

#[cfg(test)]
#[path = "javascript_tests.rs"]
mod javascript_tests;
