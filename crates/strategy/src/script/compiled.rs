//! A loaded script ready to arm, Pine or JavaScript, and the reasons one is
//! refused.

use std::fmt;

use quantick_engine::Side;
use quantick_indicators::InputValue;
use quantick_pine::{AlertTitle, CompiledScript, PineError, RuntimeFault, alert_titles, compile};

use super::js::{JsKind, JsScript};
use crate::script_runtime::ScriptRuntime;

/// The words a title may open with to name a side, any case.
const BUY_WORDS: [&str; 3] = ["bull", "buy", "long"];
const SELL_WORDS: [&str; 3] = ["bear", "sell", "short"];

/// The side an alert title names by its first word — `bull`, `buy` or
/// `long` for a buy, `bear`, `sell` or `short` for a sell, in any case — or
/// `None`. The whole word: `Bullish` names nothing.
#[must_use]
pub(crate) fn side_of_title(title: &str) -> Option<Side> {
    let first = title.split_whitespace().next()?.to_ascii_lowercase();
    if BUY_WORDS.contains(&first.as_str()) {
        Some(Side::Buy)
    } else if SELL_WORDS.contains(&first.as_str()) {
        Some(Side::Sell)
    } else {
        None
    }
}

/// A script failure as the trader reads it: `line N: <CODE> <message>`, or
/// `<CODE> <message>` when the engine names no line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFault {
    /// 1-based source line; `None` for a JavaScript fault.
    pub line: Option<usize>,
    /// The stable error code (`PINE_LOOP_BUDGET`, `JS_OUT_OF_FUEL`, …).
    pub code: &'static str,
    pub message: String,
}

impl ScriptFault {
    /// The first of a compile's errors, located in `source`.
    #[expect(
        clippy::expect_used,
        reason = "only called on a failed compile, which always reports an error"
    )]
    fn compiled(errors: &[PineError], source: &str) -> Self {
        let first = errors.first().expect("a failed compile reports an error");
        Self {
            line: Some(first.span.line_col(source).0),
            code: first.code.as_str(),
            message: first.message.clone(),
        }
    }

    pub(crate) fn runtime(fault: &RuntimeFault) -> Self {
        Self {
            line: Some(fault.line),
            code: fault.code.as_str(),
            message: fault.message.clone(),
        }
    }
}

impl fmt::Display for ScriptFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        write!(f, "{} {}", self.code, self.message)
    }
}

/// Why a script cannot be armed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArmRefusal {
    /// The script does not compile, or a JavaScript source faulted while
    /// loading; the first error.
    #[error("the script does not compile: {0}")]
    Compile(ScriptFault),
    /// A JavaScript script declares something its contract does not allow.
    #[error("{0}")]
    Declaration(String),
    /// A JavaScript script, and no engine to run it.
    #[error("this build runs no JavaScript")]
    NoRuntime,
    /// No `alertcondition` at all: nothing could ever ring.
    #[error("the script has no alertcondition, so it can never ring")]
    NoAlerts,
    /// An `alertcondition` with no title fires under a default that names
    /// no side.
    #[error(
        "an alertcondition has no title; its first word must be bull, buy, long, bear, sell or short"
    )]
    DefaultTitle,
    /// A title computed per bar: its side cannot be checked before it fires.
    #[error(
        "line {line}: an alertcondition title is computed per bar; write it as a string \
             literal whose first word names the side"
    )]
    ComputedTitle { line: usize },
    /// A literal title whose first word names no side.
    #[error(
        "alertcondition title `{0}` names no side; its first word must be bull, buy, long, bear, sell or short"
    )]
    UnsidedTitle(String),
}

/// A script ready to arm: a Pine script that compiled and whose every alert
/// title names a side, or a JavaScript script whose declarations hold.
#[derive(Clone)]
pub struct Script {
    name: String,
    source: String,
    body: Body,
}

#[derive(Clone)]
pub(crate) enum Body {
    Pine {
        compiled: Box<CompiledScript>,
        /// Each alert title the script declares, with the side it names.
        sides: Vec<(String, Side)>,
    },
    Js(JsScript),
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Script")
            .field("name", &self.name)
            .field("sides", &self.sides())
            .finish_non_exhaustive()
    }
}

/// Whether `name` is a JavaScript file: its extension is `js`, any case.
#[must_use]
pub fn is_javascript(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("js"))
}

impl Script {
    /// Compile `source` and read its alert titles.
    ///
    /// # Errors
    ///
    /// The first compile error, or the first title that names no side.
    pub fn load(name: &str, source: &str) -> Result<Self, ArmRefusal> {
        let compiled = compile(source, name)
            .map_err(|errors| ArmRefusal::Compile(ScriptFault::compiled(&errors, source)))?;
        let titles = alert_titles(&compiled, source);
        if titles.is_empty() {
            return Err(ArmRefusal::NoAlerts);
        }
        let sides = titles
            .into_iter()
            .map(|title| match title {
                AlertTitle::Default => Err(ArmRefusal::DefaultTitle),
                AlertTitle::Computed { line } => Err(ArmRefusal::ComputedTitle { line }),
                AlertTitle::Literal(title) => match side_of_title(&title) {
                    Some(side) => Ok((title, side)),
                    None => Err(ArmRefusal::UnsidedTitle(title)),
                },
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            name: name.to_owned(),
            source: source.to_owned(),
            body: Body::Pine {
                compiled: Box::new(compiled),
                sides,
            },
        })
    }

    /// Run a JavaScript `source` once on `runtime` and read its declarations.
    ///
    /// # Errors
    ///
    /// The engine's fault while loading, or the first declaration the
    /// contract does not allow.
    pub fn load_js(
        name: &str,
        source: &str,
        runtime: &'static dyn ScriptRuntime,
    ) -> Result<Self, ArmRefusal> {
        Ok(Self {
            name: name.to_owned(),
            source: source.to_owned(),
            body: Body::Js(JsScript::read(source, runtime)?),
        })
    }

    /// Load a library file by its name's extension: `.js` on `runtime`,
    /// anything else as Pine.
    ///
    /// # Errors
    ///
    /// What [`Self::load`] or [`Self::load_js`] refuses, or a `.js` file with
    /// no `runtime`.
    pub fn open(
        name: &str,
        source: &str,
        runtime: Option<&'static dyn ScriptRuntime>,
    ) -> Result<Self, ArmRefusal> {
        if !is_javascript(name) {
            return Self::load(name, source);
        }
        Self::load_js(name, source, runtime.ok_or(ArmRefusal::NoRuntime)?)
    }

    /// The name it was loaded under: its library file name.
    #[must_use]
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Each alert title with the side it names, in source order; none for a
    /// JavaScript script, whose intents name their side.
    #[must_use]
    pub fn sides(&self) -> &[(String, Side)] {
        match &self.body {
            Body::Pine { sides, .. } => sides,
            Body::Js(_) => &[],
        }
    }

    /// Whether an instance armed to hunt `side` can ever fire: a Pine alert
    /// title names it, or the script is JavaScript.
    #[must_use]
    pub fn can_fire(&self, side: Side) -> bool {
        match &self.body {
            Body::Pine { sides, .. } => sides.iter().any(|(_, named)| *named == side),
            Body::Js(_) => true,
        }
    }

    /// Whether the script only rings: a JavaScript alarm, which returns no
    /// order intent and so is never armed to place orders.
    #[must_use]
    pub fn rings_only(&self) -> bool {
        matches!(&self.body, Body::Js(js) if js.kind == JsKind::Alarm)
    }

    /// The text it was compiled from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The title its `indicator()` declaration or its `meta.title` gives, or
    /// the file name.
    #[must_use]
    pub fn title(&self) -> &str {
        match &self.body {
            Body::Pine { compiled, .. } => &compiled.title,
            Body::Js(js) => js.title.as_deref().unwrap_or(&self.name),
        }
    }

    /// Each declared `input.*` in source order, or each JavaScript param by
    /// name, as its label and default value: what the script runs with, since an
    /// armed script takes no overrides.
    #[must_use]
    pub fn inputs(&self) -> Vec<(String, String)> {
        let compiled = match &self.body {
            Body::Pine { compiled, .. } => compiled,
            Body::Js(js) => return js.inputs(),
        };
        (compiled.inputs.iter())
            .map(|input| (input.title().to_owned(), input_text(&input.default_value())))
            .collect()
    }

    pub(crate) fn body(&self) -> &Body {
        &self.body
    }
}

/// A default as the trader typed it.
fn input_text(value: &InputValue) -> String {
    match value {
        InputValue::Int(value) => value.to_string(),
        InputValue::Float(value) => format!("{value:?}"),
        InputValue::Bool(value) => value.to_string(),
        InputValue::Color(value) => {
            format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                value.r, value.g, value.b, value.a
            )
        }
        InputValue::Str(value) => value.clone(),
        InputValue::Source(value) => value.as_str().to_owned(),
    }
}

#[cfg(test)]
#[path = "compiled_tests.rs"]
mod compiled_tests;
