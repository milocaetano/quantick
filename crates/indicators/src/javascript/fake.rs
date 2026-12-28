//! A stand-in [`ScriptRuntime`] for tests of crates that may not link the
//! engine (only the shell does). Each script it knows is a real JavaScript
//! source paired with a rule written in Rust that does what the source says.

use quantick_engine::Side;
use serde_json::{Value, json};

use super::{DECLARE, ScriptKind};
use crate::script_runtime::{Script, ScriptFault, ScriptLimits, ScriptRuntime};

/// One closed bar as a rule reads it; `poc` is NaN without a footprint.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FakeBar {
    pub open: f64,
    pub close: f64,
    pub poc: f64,
}

/// The alerts bar number `index` (from 0) raises, given the bar before it;
/// `Err((line, message))` throws at the source's line.
pub type FakeRule = fn(
    index: usize,
    bar: FakeBar,
    before: Option<FakeBar>,
) -> Result<Vec<(&'static str, Side)>, (usize, &'static str)>;

/// A source the fake engine knows, and what it declares and does.
pub struct FakeScript {
    pub source: &'static str,
    pub kind: ScriptKind,
    pub title: &'static str,
    /// Each `input.int` as its title and default.
    pub inputs: &'static [(&'static str, i64)],
    pub rule: FakeRule,
}

/// Rings "Long up" on every up bar; a strategy, so it may place orders.
pub const STEADY: FakeScript = FakeScript {
    source: "strategy(\"Steady rise\");\n\
             const length = input.int(\"Length\", 14);\n\
             if (close[0] > open[0]) alert(\"Long up\", { side: \"buy\" });\n",
    kind: ScriptKind::Strategy,
    title: "Steady rise",
    inputs: &[("Length", 14)],
    rule: |_, bar, _| {
        Ok(up(bar)
            .then_some(("Long up", Side::Buy))
            .into_iter()
            .collect())
    },
};

/// Rings "Buy now" on up bars and throws on line 4 on its third bar.
pub const BREAKS: FakeScript = FakeScript {
    source: "strategy(\"breaks\");\n\
             state.bars = (state.bars ?? 0) + 1;\n\
             if (close[0] > open[0]) alert(\"Buy now\", { side: \"buy\" });\n\
             if (state.bars === 3) throw new Error(\"broke on the third bar\");\n",
    kind: ScriptKind::Strategy,
    title: "breaks",
    inputs: &[],
    rule: |index, bar, _| {
        if index == 2 {
            return Err((4, "broke on the third bar"));
        }
        Ok(up(bar)
            .then_some(("Buy now", Side::Buy))
            .into_iter()
            .collect())
    },
};

/// The shipped `renko_poc_flip.js`: an alarm that rings a colour flip its
/// POC confirms.
pub const POC_FLIP: FakeScript = FakeScript {
    source: "indicator(\"Renko POC flip\", { overlay: true });\n\
             const up = (back) => close[back] > open[back];\n\
             const down = (back) => close[back] < open[back];\n\
             if (up(0) && down(1) && poc[0] > poc[1]) alert(\"Bull flip\", { side: \"buy\" });\n\
             if (down(0) && up(1) && poc[0] < poc[1]) alert(\"Bear flip\", { side: \"sell\" });\n",
    kind: ScriptKind::Indicator,
    title: "Renko POC flip",
    inputs: &[],
    rule: |_, bar, before| {
        let Some(before) = before else {
            return Ok(Vec::new());
        };
        Ok(
            if up(bar) && before.close < before.open && bar.poc > before.poc {
                vec![("Bull flip", Side::Buy)]
            } else if bar.close < bar.open && up(before) && bar.poc < before.poc {
                vec![("Bear flip", Side::Sell)]
            } else {
                Vec::new()
            },
        )
    },
};

fn up(bar: FakeBar) -> bool {
    bar.close > bar.open
}

/// An indicator named `title` that plots `close * k`, its one input, which
/// defaults to `k`.
#[must_use]
pub fn closes(title: &str, k: i64) -> String {
    format!(
        "indicator(\"{title}\", {{ overlay: true }});\n\
         const k = input.int(\"k\", {k});\n\
         {CLOSES_PLOT}\n"
    )
}

/// [`closes`], throwing on a bar that closes above `limit`.
#[must_use]
pub fn closes_up_to(title: &str, k: i64, limit: i64) -> String {
    let source = closes(title, k);
    format!("{source}if (close[0] > {limit}) throw new Error(\"too high\");\n")
}

const CLOSES_PLOT: &str = "plot(close[0] * k, \"close\");";

/// A source of [`closes`] or [`closes_up_to`], read back.
struct Closes {
    title: String,
    k: i64,
    limit: f64,
}

impl Closes {
    fn read(source: &str) -> Option<Self> {
        let between = |open: &str, close: &str| {
            let (_, rest) = source.split_once(open)?;
            Some(rest.split_once(close)?.0)
        };
        source.contains(CLOSES_PLOT).then_some(())?;
        Some(Self {
            title: between("indicator(\"", "\"")?.to_owned(),
            k: between("input.int(\"k\", ", ")")?.parse().ok()?,
            limit: between("if (close[0] > ", ")")
                .map_or(Some(f64::INFINITY), |n| n.parse().ok())?,
        })
    }
}

impl Script for Closes {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        if hook == DECLARE {
            return Ok(json!({
                "declared": {"kind": "indicator", "title": self.title, "overlay": true},
                "inputs": [{"type": "int", "title": "k", "default": self.k.to_string()}],
                "plots": [{"title": "close", "color": null, "linewidth": null,
                    "style": "line", "marker": null}],
            }));
        }
        let k = input["inputs"]["k"].as_f64().unwrap_or(f64::NAN);
        let mut rows = input["bars"].as_array().into_iter().flatten();
        if rows.any(|row| bar_of(row).is_some_and(|bar| bar.close > self.limit)) {
            return Err(ScriptFault::Thrown {
                message: "too high".to_owned(),
                lines: vec![5],
            });
        }
        let results: Vec<Value> = (input["bars"].as_array().into_iter().flatten())
            .map(|row| {
                let close = bar_of(row).map_or(f64::NAN, |bar| bar.close);
                json!([[(close * k).to_string()], [], null])
            })
            .collect();
        Ok(json!({"state": "{}", "results": results}))
    }
}

/// The fake engine: it loads the sources of [`STEADY`], [`BREAKS`],
/// [`POC_FLIP`] and [`closes`] and refuses any other as a syntax error.
pub struct FakeRuntime;

/// The one fake engine tests lend.
pub static FAKE_RUNTIME: FakeRuntime = FakeRuntime;

const KNOWN: [&FakeScript; 3] = [&STEADY, &BREAKS, &POC_FLIP];

impl ScriptRuntime for FakeRuntime {
    fn load(&self, source: &str, _: ScriptLimits) -> Result<Box<dyn Script>, ScriptFault> {
        if let Some(closes) = Closes::read(source) {
            return Ok(Box::new(closes));
        }
        let script = (KNOWN.into_iter())
            // The host loads the body wrapped in its prelude.
            .find(|script| source.contains(script.source))
            .ok_or_else(|| ScriptFault::Syntax {
                message: "the fake engine knows no such source".to_owned(),
                lines: vec![2],
            })?;
        Ok(Box::new(Loaded(script)))
    }
}

struct Loaded(&'static FakeScript);

impl Script for Loaded {
    fn call(&mut self, hook: &str, input: &Value, _: u64) -> Result<Value, ScriptFault> {
        let script = self.0;
        if hook == DECLARE {
            let kind = match script.kind {
                ScriptKind::Indicator => "indicator",
                ScriptKind::Strategy => "strategy",
            };
            let inputs: Vec<Value> = (script.inputs.iter())
                .map(|(title, default)| {
                    json!({"type": "int", "title": title, "default": default.to_string()})
                })
                .collect();
            return Ok(json!({
                "declared": {"kind": kind, "title": script.title, "overlay": false},
                "inputs": inputs,
                "plots": [],
            }));
        }
        let state: Value = (input["state"].as_str())
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let mut index = (state["bars"].as_u64()).map_or(0, |n| usize::try_from(n).unwrap_or(0));
        let mut before = bar_of(&state["before"]);
        let mut results = Vec::new();
        for row in input["bars"].as_array().into_iter().flatten() {
            let bar = bar_of(row).ok_or_else(|| ScriptFault::BadValue {
                message: "a bar row the fake does not read".to_owned(),
            })?;
            let alerts = (script.rule)(index, bar, before).map_err(|(line, message)| {
                ScriptFault::Thrown {
                    message: message.to_owned(),
                    // The host wraps the body in one line.
                    lines: vec![line + 1],
                }
            })?;
            let alerts: Vec<Value> = (alerts.into_iter())
                .map(|(text, side)| json!([text, if side == Side::Buy { "buy" } else { "sell" }]))
                .collect();
            results.push(json!([[], alerts, null]));
            before = Some(bar);
            index += 1;
        }
        let before = before.map(|bar| json!([bar.open, 0, 0, bar.close, 0, 0, 0, 0, 0, bar.poc]));
        Ok(json!({
            "state": json!({"bars": index, "before": before}).to_string(),
            "results": results,
        }))
    }
}

/// A row as the host sends it: open, high, low, close, …, poc (`null` NaN).
fn bar_of(row: &Value) -> Option<FakeBar> {
    let row = row.as_array()?;
    Some(FakeBar {
        open: row.first()?.as_f64()?,
        close: row.get(3)?.as_f64()?,
        poc: row.get(9).and_then(Value::as_f64).unwrap_or(f64::NAN),
    })
}
