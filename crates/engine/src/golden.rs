//! Golden test harness for bar builders: replays a committed trade fixture through a
//! [`BarBuilder`] and diffs the bars against a committed expected-bars fixture.
//! `assert_golden` also runs the builder twice and requires byte-identical output; it
//! panics to fail a test, so it lives in the dev-only `test_support` module.

use std::fmt::Write as _;

use crate::{Bar, BarBuilder, Trade};

/// Feed every trade through `builder` in order, collecting the closed bars.
/// The trailing in-progress bar is not emitted (it is not closed); use [`BarBuilder::partial`].
#[must_use]
pub fn replay<B: BarBuilder + ?Sized>(builder: &mut B, trades: &[Trade]) -> Vec<Bar> {
    let mut bars = Vec::with_capacity(trades.len());
    for trade in trades {
        builder.push_into(trade, &mut bars);
    }
    bars
}

/// Compare produced bars against expected bars.
/// Returns `None` on an exact match, or `Some(report)` pinpointing every differing bar and field:
///
/// ```text
/// golden mismatch (expected 2 bars, got 2):
///   bar[1]: close expected 36000.30, got 36000.00
///           trade_count expected 3, got 2
/// ```
#[must_use]
pub fn diff_bars(expected: &[Bar], got: &[Bar]) -> Option<String> {
    if expected == got {
        return None;
    }
    let mut body = String::new();
    for (i, (e, g)) in expected.iter().zip(got).enumerate() {
        if e != g {
            let diffs = field_diffs(e, g);
            let _ = writeln!(body, "  bar[{i}]: {}", diffs.join("\n          "));
        }
    }
    for i in got.len()..expected.len() {
        let _ = writeln!(body, "  bar[{i}]: missing (builder produced no such bar)");
    }
    for i in expected.len()..got.len() {
        let _ = writeln!(
            body,
            "  bar[{i}]: unexpected (builder produced an extra bar)"
        );
    }
    Some(format!(
        "golden mismatch (expected {} bars, got {}):\n{}",
        expected.len(),
        got.len(),
        body.trim_end(),
    ))
}

fn field_diffs(e: &Bar, g: &Bar) -> Vec<String> {
    let mut diffs = Vec::new();
    macro_rules! cmp {
        ($field:ident) => {
            if e.$field != g.$field {
                diffs.push(format!(
                    "{} expected {}, got {}",
                    stringify!($field),
                    e.$field,
                    g.$field
                ));
            }
        };
    }
    cmp!(open_time);
    cmp!(close_time);
    cmp!(open);
    cmp!(high);
    cmp!(low);
    cmp!(close);
    cmp!(buy_volume);
    cmp!(sell_volume);
    cmp!(trade_count);
    diffs
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(any(test, feature = "test-support"))]
pub use test_support::assert_golden;

#[cfg(test)]
#[path = "golden_tests.rs"]
mod golden_tests;
