//! The builders test suites across the workspace share, behind `test-support`
//! so no production build compiles them.

use crate::{Bar, Side, Trade};
use rust_decimal::Decimal;

/// The decimal a test wrote as a literal.
#[must_use]
#[expect(clippy::expect_used, reason = "a bad literal is a broken test")]
pub fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal literal")
}

/// One print, every field named by the caller.
#[must_use]
pub fn trade(agg_id: u64, timestamp_ms: i64, price: &str, quantity: &str, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: dec(price),
        quantity: dec(quantity),
        side,
    }
}

/// A flat one-unit bar: every price 1, one buy of 1, over `open_ms..close_ms`.
#[must_use]
pub fn flat_bar(open_ms: i64, close_ms: i64) -> Bar {
    Bar {
        open_time: open_ms,
        close_time: close_ms,
        open: Decimal::ONE,
        high: Decimal::ONE,
        low: Decimal::ONE,
        close: Decimal::ONE,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    }
}
