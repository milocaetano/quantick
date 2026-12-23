//! The golden assertion for indicators, dev-only: it and its fixture reader
//! panic like `assert!` to fail the test that called them, so only tests and the
//! `test-support` feature compile them.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "dev-only golden helper: it fails the test that called it, like `assert!`"
)]

use quantick_engine::{BarBuilder, fixture, golden};

use super::{diff_plot_csv, plot_csv, run_indicator};
use crate::bar::IndicatorBar;
use crate::indicator::Indicator;
use crate::input::InputValue;

/// Replay a trade fixture through a bar builder and project the closed bars.
/// The trailing in-progress bar is excluded: golden runs cover committed
/// history.
///
/// # Panics
///
/// Panics if the fixture does not parse.
#[must_use]
pub fn bars_from_trades_csv<B: BarBuilder>(builder: &mut B, trades_csv: &str) -> Vec<IndicatorBar> {
    let trades = fixture::parse_trades(trades_csv).expect("trade fixture should parse");
    golden::replay(builder, &trades)
        .iter()
        .map(IndicatorBar::from)
        .collect()
}

/// Assert that replaying `trades_csv` through fresh bars and a fresh
/// indicator produces `expected_plot_csv`, and that the whole pipeline is
/// deterministic.
///
/// Both `make_indicator` and `make_builder` are factories so the harness can
/// run the pipeline twice from scratch and require byte-identical output.
///
/// # Panics
///
/// - if a fixture fails to parse;
/// - if the indicator errors on any bar;
/// - if the two runs differ (non-determinism);
/// - if the produced plots differ from the expected fixture.
pub fn assert_golden<I, FI, B, FB>(
    make_indicator: FI,
    make_builder: FB,
    trades_csv: &str,
    expected_plot_csv: &str,
) where
    I: Indicator,
    FI: Fn() -> I,
    B: BarBuilder,
    FB: Fn() -> B,
{
    let run = || {
        let bars = bars_from_trades_csv(&mut make_builder(), trades_csv);
        let mut indicator = make_indicator();
        run_indicator(&mut indicator, &bars).expect("indicator should evaluate the fixture");
        plot_csv(&indicator)
    };

    let csv1 = run();
    let csv2 = run();
    assert_eq!(
        csv1, csv2,
        "non-deterministic indicator: two runs over the same fixture produced different plots",
    );

    if let Some(report) = diff_plot_csv(expected_plot_csv, &csv1) {
        panic!("{report}");
    }
}

/// Bars from a bar fixture (`quantick_engine::fixture::parse_bars`).
///
/// # Panics
///
/// Panics if the fixture does not parse.
#[must_use]
pub fn bars_from_bars_csv(bars_csv: &str) -> Vec<IndicatorBar> {
    let bars = fixture::parse_bars(bars_csv).expect("bar fixture should parse");
    bars.iter().map(IndicatorBar::from).collect()
}

/// One section of the built-in library's golden file, which two engines
/// must both reproduce: `## <case> <script> [<input index>=<value> ...]`,
/// then the description and the plot CSV of that script with those inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryCase {
    pub name: String,
    /// The script's file stem, such as `ema`.
    pub script: String,
    /// Inputs set away from their defaults, by declaration index.
    pub inputs: Vec<(usize, String)>,
    /// Everything under the header line.
    pub expected: String,
}

impl LibraryCase {
    /// The header line that opens this case.
    #[must_use]
    pub fn header(&self) -> String {
        let mut header = format!("## {} {}", self.name, self.script);
        for (index, value) in &self.inputs {
            header.push_str(&format!(" {index}={value}"));
        }
        header
    }

    /// `defaults` with this case's inputs set, each parsed as the default's
    /// kind.
    ///
    /// # Panics
    ///
    /// Panics on an index past the inputs or a value of another kind.
    #[must_use]
    pub fn bind(&self, mut defaults: Vec<InputValue>) -> Vec<InputValue> {
        for (index, text) in &self.inputs {
            let value = defaults
                .get_mut(*index)
                .unwrap_or_else(|| panic!("{}: no input {index}", self.name));
            *value = match value {
                InputValue::Int(_) => InputValue::Int(text.parse().expect("a whole number")),
                InputValue::Float(_) => InputValue::Float(text.parse().expect("a number")),
                InputValue::Bool(_) => InputValue::Bool(text.parse().expect("true or false")),
                other => panic!(
                    "{}: input {index} is {other:?}, not settable here",
                    self.name
                ),
            };
        }
        defaults
    }
}

/// The cases of a library golden file, in file order.
///
/// # Panics
///
/// Panics on a header without a script.
#[must_use]
pub fn library_cases(text: &str) -> Vec<LibraryCase> {
    let mut cases: Vec<LibraryCase> = Vec::new();
    for line in text.lines() {
        if let Some(header) = line.strip_prefix("## ") {
            let mut words = header.split_whitespace();
            let name = words.next().expect("a case name").to_owned();
            let script = words.next().expect("a script name").to_owned();
            let inputs = words
                .map(|word| {
                    let (index, value) = word.split_once('=').expect("<index>=<value>");
                    (index.parse().expect("an input index"), value.to_owned())
                })
                .collect();
            cases.push(LibraryCase {
                name,
                script,
                inputs,
                expected: String::new(),
            });
        } else if let Some(case) = cases.last_mut() {
            case.expected.push_str(line);
            case.expected.push('\n');
        }
    }
    cases
}

/// What a trader sees of an indicator besides its values, as `#` lines a
/// golden section opens with: the title and pane, each input (its title,
/// default and bounds) and each plot's look.
#[must_use]
pub fn describe(indicator: &dyn Indicator) -> String {
    let descriptor = indicator.descriptor();
    let mut out = format!(
        "# indicator {:?} overlay={}\n",
        descriptor.title, descriptor.overlay
    );
    for input in &descriptor.inputs {
        // The name is the engine's own handle; the title is what the form shows.
        let spec = format!("{input:?}").replacen(&format!("name: {:?}, ", input.name()), "", 1);
        out.push_str(&format!("# input {spec}\n"));
    }
    for plot in &descriptor.plots {
        out.push_str(&format!("# plot {plot:?}\n"));
    }
    out
}

/// `got` against `expected` golden text: the `#` description lines, the
/// header and every `bar_paint` cell exactly, each value within `1e-8`
/// absolute plus `1e-8` relative. `None` on a match, else the first lines
/// that differ.
#[must_use]
pub fn diff_library_case(expected: &str, got: &str) -> Option<String> {
    let lines = |text: &str| -> Vec<String> {
        (text.lines().map(str::trim))
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (expected, got) = (lines(expected), lines(got));
    let close = |e: &str, g: &str| {
        e == g
            || matches!((e.parse::<f64>(), g.parse::<f64>()), (Ok(e), Ok(g))
                if e.is_finite() && g.is_finite() && (e - g).abs() <= 1e-8 + 1e-8 * e.abs())
    };
    let mut report = String::new();
    for (index, (e, g)) in expected.iter().zip(&got).enumerate() {
        let same = e.starts_with('#') && e == g
            || !e.starts_with('#')
                && e.split(',').count() == g.split(',').count()
                && e.split(',').zip(g.split(',')).all(|(e, g)| close(e, g));
        if !same && report.lines().count() < 6 {
            report.push_str(&format!("  line {index}: expected `{e}`, got `{g}`\n"));
        }
    }
    if expected.len() != got.len() {
        report.push_str(&format!(
            "  expected {} lines, got {}\n",
            expected.len(),
            got.len()
        ));
    }
    (!report.is_empty()).then_some(report)
}
