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
