//! A loaded JavaScript script ready to arm, and the reasons one is refused.

use std::fmt;

use quantick_indicators::InputValue;
use quantick_indicators::javascript::{Declaration, JsScript, ScriptKind};

use super::js::fault_of;
use crate::script_runtime::{ScriptLanguage, ScriptRuntime};

/// A script failure as the trader reads it: `<CODE> line N: <message>`, or
/// `<CODE>: <message>` when the engine names no line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFault {
    /// 1-based source line, when the engine names one.
    pub line: Option<usize>,
    /// The stable error code (`JS_THROWN`, `JS_OUT_OF_FUEL`, …).
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for ScriptFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{} line {line}: {}", self.code, self.message),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

/// Why a script cannot be armed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ArmRefusal {
    /// A JavaScript source faulted while loading or declaring; the first
    /// error.
    #[error("the script does not compile: {0}")]
    Compile(ScriptFault),
    /// A JavaScript script, and no engine to run it.
    #[error("this build runs no JavaScript")]
    NoRuntime,
    /// A `.pine` or any other non-`.js` file.
    #[error("{NOT_JAVASCRIPT}")]
    NotJavaScript,
}

/// Why a `.pine` or other non-`.js` file is not armed.
pub const NOT_JAVASCRIPT: &str =
    "alarms and strategies are written in JavaScript (.js); Pine is for indicators";

/// A JavaScript script that loaded and declared itself, ready to arm.
#[derive(Clone)]
pub struct Script {
    name: String,
    source: String,
    pub(crate) runtime: &'static dyn ScriptRuntime,
    declaration: Declaration,
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Script")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Script {
    /// Load library file `name` on `runtime` and read its declaration.
    ///
    /// # Errors
    ///
    /// A file that is not `.js`, no `runtime`, the engine's fault while
    /// loading or declaring, or a source that declares neither `indicator()`
    /// nor `strategy()`.
    pub fn open(
        name: &str,
        source: &str,
        runtime: Option<&'static dyn ScriptRuntime>,
    ) -> Result<Self, ArmRefusal> {
        if ScriptLanguage::of(name) != Some(ScriptLanguage::JavaScript) {
            return Err(ArmRefusal::NotJavaScript);
        }
        let runtime = runtime.ok_or(ArmRefusal::NoRuntime)?;
        let declaration = (JsScript::load(runtime, source))
            .map_err(|error| ArmRefusal::Compile(fault_of(error)))?
            .declaration()
            .clone();
        Ok(Self {
            name: name.to_owned(),
            source: source.to_owned(),
            runtime,
            declaration,
        })
    }

    /// The name it was loaded under: its library file name.
    #[must_use]
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Whether the script only rings: an `indicator()`, whose alerts are no
    /// entry intent, so it is never armed to place orders.
    #[must_use]
    pub fn rings_only(&self) -> bool {
        self.declaration.kind == ScriptKind::Indicator
    }

    /// The text it was loaded from.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The title its `indicator()` or `strategy()` declaration gives.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.declaration.title
    }

    /// Each declared `input.*` in source order, as its label and default
    /// value: what the script runs with, since an armed script takes no
    /// overrides.
    #[must_use]
    pub fn inputs(&self) -> Vec<(String, String)> {
        (self.declaration.inputs.iter())
            .map(|input| (input.title().to_owned(), input_text(&input.default_value())))
            .collect()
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
