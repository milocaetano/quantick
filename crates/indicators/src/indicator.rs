//! The [`Indicator`] contract: Pine's execution model, adapted to the
//! forming bar.
//!
//! - **Commit run** ([`on_close`](Indicator::on_close)): when a bar closes,
//!   the indicator evaluates once and every mutation persists (one plot row,
//!   kernels advance, `var` slots keep their assignments).
//! - **Preview run** ([`preview`](Indicator::preview)): the forming bar
//!   evaluates from the last committed state and every mutation is discarded
//!   (Pine's rollback: an EMA never advances twice inside one bar). The
//!   returned [`PreviewFrame`] is kept only for rendering.
//!
//! Native and scripted indicators implement it; host, chart, backtest and bot
//! see only the trait.

use crate::bar::IndicatorBar;
use crate::input::{InputSpec, InputValue};
use crate::output::{PlotBuffer, PlotSpec, PreviewFrame};

/// Static description of an indicator: what it plots, asks and where it
/// renders. Fixed at load time (Pine's top-level-`plot` rule).
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorDescriptor {
    pub title: String,
    /// Compact name for tight UI spots (pane label); falls back to `title`.
    pub short_title: Option<String>,
    /// True = draw over the price chart; false = own sub-pane below it.
    pub overlay: bool,
    /// The declared plots, in [`PlotId`](crate::PlotId) order.
    pub plots: Vec<PlotSpec>,
    pub inputs: Vec<InputSpec>,
    /// Fills between plot pairs, drawn behind the plots.
    pub fills: Vec<crate::output::FillSpec>,
}

/// Per-evaluation context: values that belong to the chart, not one indicator.
#[derive(Debug)]
pub struct Ctx<'a> {
    /// 0-based index of the bar being evaluated: the closing bar's index in a
    /// commit run, the forming bar's (== committed bar count) in a preview.
    pub bar_index: usize,
    /// Host-maintained cumulative volume delta, one value per bar up to and
    /// including this one (`cvd[bar_index]`; a preview's is the staged value).
    pub cvd: &'a [f64],
}

impl Ctx<'_> {
    /// The cvd of the bar being evaluated; `na` before any bar exists.
    #[must_use]
    pub fn cvd_now(&self) -> f64 {
        self.cvd.last().copied().unwrap_or(f64::NAN)
    }

    /// History read on cvd: `back = 0` is the current bar; out of range is `na`.
    #[must_use]
    pub fn cvd_back(&self, back: usize) -> f64 {
        self.cvd
            .len()
            .checked_sub(back + 1)
            .map_or(f64::NAN, |i| self.cvd[i])
    }
}

/// A runtime evaluation failure; it disables only the indicator that raised it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalError {
    /// Index of the bar being evaluated when the failure happened.
    pub bar_index: usize,
    /// Human-readable description (scripts: rendered from the spanned error).
    pub message: String,
}

impl std::fmt::Display for EvalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "indicator error at bar {}: {}",
            self.bar_index, self.message
        )
    }
}

impl std::error::Error for EvalError {}

/// One alarm a commit run raised (a script's `alertcondition` that held on
/// the bar that closed). Preview runs never raise one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FiredAlert {
    pub title: String,
    pub message: String,
}

/// A [`FiredAlert`] as the chart received it: which indicator raised it, on
/// the bar closing when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptAlarm {
    /// The consumer's opaque tag for where the bar closed (its market).
    pub tag: u64,
    /// The indicator's title, as its legend shows it.
    pub indicator: String,
    /// Close time of the bar that raised it, exchange milliseconds.
    pub bar_close_ms: i64,
    pub alert: FiredAlert,
}

/// A computation from bars to plot columns, evaluated bar by bar.
/// Implementations must be **deterministic**: same bars in, same plots out,
/// bit-exact (no wall clock, no randomness, no iteration-order leakage).
pub trait Indicator {
    fn descriptor(&self) -> &IndicatorDescriptor;

    /// The committed plot columns: one row per closed bar evaluated so far.
    fn plots(&self) -> &PlotBuffer;

    /// Commit run for a closed bar. Appends exactly one row to the plot
    /// buffer — **as the last step**, so an `Err` never leaves a half-
    /// appended row behind.
    ///
    /// # Errors
    ///
    /// A runtime failure (script type error, arity violation, loop budget);
    /// the host stops evaluating this indicator and surfaces the error.
    fn on_close(&mut self, bar: &IndicatorBar, ctx: &mut Ctx<'_>) -> Result<(), EvalError>;

    /// Preview run for the forming bar. Must not observably mutate state:
    /// implementations stage into their own buffers and roll back before
    /// returning (`&mut self` only makes staging cheap).
    ///
    /// # Errors
    ///
    /// Same failure handling as [`on_close`](Indicator::on_close).
    fn preview(
        &mut self,
        partial: &IndicatorBar,
        ctx: &mut Ctx<'_>,
    ) -> Result<PreviewFrame, EvalError>;

    /// Drop all state, ready for a full replay (spec switch, replay seek).
    fn reset(&mut self);

    /// The retained draw objects, for indicators that draw any (default `None`).
    fn objects(&self) -> Option<&crate::objects::ObjectStore> {
        None
    }

    /// The values this *instance* is running with, in
    /// [`IndicatorDescriptor::inputs`] order. The default returns the declared
    /// defaults; override it when they can differ (`Ema::new(3, …)` still
    /// declares 9), or the settings dialog shows and re-applies the wrong value.
    fn input_values(&self) -> Vec<InputValue> {
        self.descriptor()
            .inputs
            .iter()
            .map(InputSpec::default_value)
            .collect()
    }

    /// A new instance of this indicator bound to `values`, or `None` when it
    /// declares no inputs to bind. The settings dialog's Apply binds through
    /// this; a `None` there silently ignores the new values.
    fn rebind(&self, values: &[InputValue]) -> Option<Box<dyn Indicator>> {
        let _ = values;
        None
    }

    /// The alarms the last commit run raised, taken so each is seen once.
    /// Empty after a failed commit run. The default raises none.
    fn take_fired_alerts(&mut self) -> Vec<FiredAlert> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctx_cvd_reads_count_back_from_current() {
        let cvd = [1.0, -2.0, 3.5];
        let ctx = Ctx {
            bar_index: 2,
            cvd: &cvd,
        };
        assert_eq!(ctx.cvd_now(), 3.5);
        assert_eq!(ctx.cvd_back(0), 3.5);
        assert_eq!(ctx.cvd_back(2), 1.0);
        assert!(ctx.cvd_back(3).is_nan(), "before history => na");
    }

    #[test]
    fn empty_cvd_reads_na() {
        let ctx = Ctx {
            bar_index: 0,
            cvd: &[],
        };
        assert!(ctx.cvd_now().is_nan());
    }

    #[test]
    fn eval_error_displays_bar_and_message() {
        let err = EvalError {
            bar_index: 41,
            message: "division of incompatible kinds".into(),
        };
        let text = err.to_string();
        assert!(text.contains("bar 41"), "{text}");
        assert!(text.contains("incompatible kinds"), "{text}");
    }
}
