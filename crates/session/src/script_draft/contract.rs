//! Inputs shared by a historical preview and its explicit alarm publication.
use quantick_engine::Side;
use quantick_strategy::script::{Script, ScriptInstance, ScriptPlacement};
use quantick_strategy::script_runtime::ScriptRuntime;
use quantick_strategy::{Region, RepeatPolicy};

use crate::strategies::LiveClose;

/// Oldest first. A region is resolved at this slot, including its time span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoricalClose {
    pub close: LiveClose,
    pub region: Option<(Region, bool)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub slot: usize,
    pub close_time: i64,
    pub side: Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: Option<usize>,
    pub code: String,
    pub message: String,
}

/// `CODE line N: what. Fix: how.`, the line left out when none is known.
impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (code, message) = (&self.code, self.message.trim_end_matches('.'));
        let fix = quantick_indicators::javascript::fix(code);
        match self.line {
            Some(line) => write!(f, "{code} line {line}: {message}. Fix: {fix}."),
            None => write!(f, "{code}: {message}. Fix: {fix}."),
        }
    }
}

impl From<quantick_indicators::javascript::JsError> for Diagnostic {
    fn from(error: quantick_indicators::javascript::JsError) -> Self {
        Self {
            line: error.line,
            code: error.code.into(),
            message: error.message,
        }
    }
}

/// One plot over the checked bars.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotStats {
    pub title: String,
    /// Bars where it drew a number.
    pub drawn: usize,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Its value on the newest bar; `None` for NaN.
    pub last: Option<f64>,
}

/// What a check found: the declaration, each plot's statistics, and where
/// the alerts would have rung under the asked repeat rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub title: String,
    pub strategy: bool,
    pub inputs: Vec<String>,
    pub bars: usize,
    pub plots: Vec<PlotStats>,
    pub markers: Vec<Marker>,
}

/// Warming and admission finish before the store is touched. The compiled
/// script travels with its instances so the desk can record it on commit.
pub struct PreparedAlarm<D> {
    pub(super) script: Script,
    pub(super) alarms: Vec<ScriptInstance<D>>,
}

pub struct DraftInput<'a, D> {
    pub id: &'a str,
    pub source: &'a str,
    pub placement: ScriptPlacement<D>,
    pub history: &'a [HistoricalClose],
    /// The engine a `.js` draft runs on; `None` refuses one.
    pub runtime: Option<&'static dyn ScriptRuntime>,
    pub repeat: RepeatPolicy,
}
