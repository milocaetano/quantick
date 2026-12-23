//! Golden / snapshot harness for indicators, the plot-side counterpart of
//! [`quantick_engine::golden`]: replay a committed trade fixture, compare
//! against committed expected output, and run everything twice to catch
//! non-determinism. Plot values compare as `{:?}`-formatted f64 strings
//! (exact round-trip, NaN prints `NaN`), so the fixture format *is* the
//! comparison format.

use std::fmt::Write as _;

use crate::bar::IndicatorBar;
use crate::indicator::{Ctx, EvalError, Indicator};

/// Run an indicator over closed bars the way the host will: cvd accumulated
/// across bars, one commit run per bar.
///
/// # Errors
///
/// Returns the first [`EvalError`] the indicator raises; bars after it are
/// not evaluated (matching the host's disable-on-error rule).
pub fn run_indicator(
    indicator: &mut dyn Indicator,
    bars: &[IndicatorBar],
) -> Result<(), EvalError> {
    let mut cvd = Vec::with_capacity(bars.len());
    let mut sum = 0.0;
    for (bar_index, bar) in bars.iter().enumerate() {
        sum += bar.delta();
        cvd.push(sum);
        let mut ctx = Ctx {
            bar_index,
            cvd: &cvd,
        };
        indicator.on_close(bar, &mut ctx)?;
    }
    Ok(())
}

/// Serialise an indicator's committed plot columns as CSV: a header of plot
/// titles, then one row per bar of `{:?}`-formatted f64 values. An indicator
/// that painted any candle gets a trailing `bar_paint` column (`#RRGGBBAA` or
/// `na`); non-painting fixtures have none. Deterministic (fixed order, exact
/// float formatting, upper-case hex).
#[must_use]
pub fn plot_csv(indicator: &dyn Indicator) -> String {
    let descriptor = indicator.descriptor();
    let plots = indicator.plots();
    let paints = plots.paints_any();
    let mut out = String::new();
    out.push_str("bar_index");
    for spec in &descriptor.plots {
        out.push(',');
        out.push_str(&spec.title);
    }
    if paints {
        out.push_str(",bar_paint");
    }
    out.push('\n');
    for row in 0..plots.len() {
        let _ = write!(out, "{row}");
        for spec in &descriptor.plots {
            let _ = write!(out, ",{:?}", plots.value(spec.id, row));
        }
        if paints {
            match plots.bar_paint(row) {
                Some(color) => {
                    let _ = write!(out, ",#{:08X}", color.to_u32());
                }
                None => out.push_str(",na"),
            }
        }
        out.push('\n');
    }
    out
}

/// Compare produced plot CSV against expected text, tolerating comments and
/// blank lines in the committed fixture. Returns `None` on a match or a
/// human-readable per-line report.
#[must_use]
pub fn diff_plot_csv(expected: &str, got: &str) -> Option<String> {
    let expected_lines: Vec<&str> = expected
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let got_lines: Vec<&str> = got.lines().collect();
    if expected_lines == got_lines {
        return None;
    }
    let mut body = String::new();
    for (i, (e, g)) in expected_lines.iter().zip(&got_lines).enumerate() {
        if e != g {
            let _ = writeln!(body, "  line {i}: expected `{e}`, got `{g}`");
        }
    }
    for (i, e) in expected_lines.iter().enumerate().skip(got_lines.len()) {
        let _ = writeln!(body, "  line {i}: missing (expected `{e}`)");
    }
    for (i, g) in got_lines.iter().enumerate().skip(expected_lines.len()) {
        let _ = writeln!(body, "  line {i}: unexpected `{g}`");
    }
    Some(format!(
        "plot golden mismatch (expected {} lines, got {}):\n{}",
        expected_lines.len(),
        got_lines.len(),
        body.trim_end(),
    ))
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::{
    LibraryCase, assert_golden, bars_from_bars_csv, bars_from_trades_csv, describe,
    diff_library_case, library_cases,
};

#[cfg(test)]
#[path = "golden_tests.rs"]
mod golden_tests;
