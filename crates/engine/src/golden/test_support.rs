//! The golden assertion for bar builders, dev-only: it panics like `assert!` to
//! fail the test that called it, so only tests and the `test-support` feature
//! compile it.

use super::{diff_bars, replay};
use crate::{BarBuilder, fixture};

/// A golden check failed: this module exists to fail the test that called it.
#[allow(clippy::panic, reason = "golden assertions panic like `assert!`")]
fn fail(message: &str) -> ! {
    panic!("{message}")
}

/// Assert replaying `trades_csv` yields `expected_bars_csv` twice over (`make_builder` is a factory).
/// # Panics
/// On a fixture parse failure, non-determinism, or bars differing (with the [`diff_bars`] report).
pub fn assert_golden<B, F>(make_builder: F, trades_csv: &str, expected_bars_csv: &str)
where
    B: BarBuilder,
    F: Fn() -> B,
{
    let trades = match fixture::parse_trades(trades_csv) {
        Ok(trades) => trades,
        Err(why) => fail(&format!("trade fixture should parse: {why:?}")),
    };
    let expected = match fixture::parse_bars(expected_bars_csv) {
        Ok(bars) => bars,
        Err(why) => fail(&format!("expected-bars fixture should parse: {why:?}")),
    };

    let run1 = replay(&mut make_builder(), &trades);
    let run2 = replay(&mut make_builder(), &trades);

    assert_eq!(
        fixture::write_bars(&run1),
        fixture::write_bars(&run2),
        "non-deterministic builder: replaying the same {} trades twice produced different bars",
        trades.len(),
    );

    if let Some(report) = diff_bars(&expected, &run1) {
        fail(&report);
    }
}
