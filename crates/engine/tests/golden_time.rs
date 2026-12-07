//! Golden test for time bars, with an explicit empty-interval-policy check.

use quantick_engine::{BarBuilder, TimeBarBuilder, fixture, golden};
use rust_decimal::Decimal;

const TRADES: &str = include_str!("fixtures/time_trades.csv");
const EXPECTED: &str = include_str!("fixtures/time_i1000_expected.csv");

#[test]
fn time_bars_match_golden() {
    golden::assert_golden(|| TimeBarBuilder::new(1000), TRADES, EXPECTED);
}

#[test]
fn empty_bucket_3000_produces_no_bar() {
    let trades = fixture::parse_trades(TRADES).unwrap();
    let bars = golden::replay(&mut TimeBarBuilder::new(1000), &trades);

    // Three closed bars, for buckets 1000, 2000 and 4000 — not four. The empty
    // [3000,4000) bucket is absent.
    assert_eq!(bars.len(), 3);
    let buckets: Vec<i64> = bars.iter().map(|b| b.open_time / 1000 * 1000).collect();
    assert_eq!(buckets, vec![1000, 2000, 4000]);
    assert!(
        !buckets.contains(&3000),
        "the empty interval must not be fabricated as a bar"
    );

    // The gap is visible: bar 1 closes at 2100, bar 2 opens at 4200.
    assert_eq!(bars[1].close_time, 2100);
    assert_eq!(bars[2].open_time, 4200);
}

const LATE_TRADES: &str = include_str!("fixtures/time_late_trades.csv");
const LATE_EXPECTED: &str = include_str!("fixtures/time_late_i1000_expected.csv");

#[test]
fn late_prints_fold_into_the_forming_bar_and_are_counted() {
    golden::assert_golden(|| TimeBarBuilder::new(1000), LATE_TRADES, LATE_EXPECTED);

    let trades = fixture::parse_trades(LATE_TRADES).unwrap();
    let mut builder = TimeBarBuilder::new(1000);
    let bars = golden::replay(&mut builder, &trades);
    assert_eq!(builder.diagnostics().late_prints, 2, "trades 4 and 7");

    let buckets: Vec<i64> = bars.iter().map(|b| b.open_time / 1000 * 1000).collect();
    assert_eq!(buckets, vec![1000, 2000, 3000], "never back in time");
    assert!(bars.iter().all(|b| b.open_time <= b.close_time));

    let partial = builder.partial().expect("trade 8 forms a bar");
    let binned: Decimal = bars
        .iter()
        .chain([partial])
        .map(|b| b.buy_volume + b.sell_volume)
        .sum();
    let traded: Decimal = trades.iter().map(|t| t.quantity).sum();
    assert_eq!(binned, traded, "a late print keeps its volume");
}

#[test]
fn in_order_prints_count_no_late_print() {
    let trades = fixture::parse_trades(TRADES).unwrap();
    let mut builder = TimeBarBuilder::new(1000);
    let _ = golden::replay(&mut builder, &trades);
    assert_eq!(builder.diagnostics().late_prints, 0);
}

const OUT_OF_ORDER_TRADES: &str = include_str!("fixtures/time_out_of_order_trades.csv");
const OUT_OF_ORDER_EXPECTED: &str = include_str!("fixtures/time_out_of_order_i1000_expected.csv");

/// #1355: a print inside the forming bucket stamped before the bar's close folds in like a late
/// print. The close and its stamp stay the latest print's, and the print is counted.
#[test]
fn in_bucket_out_of_order_prints_never_move_the_close_back() {
    golden::assert_golden(
        || TimeBarBuilder::new(1000),
        OUT_OF_ORDER_TRADES,
        OUT_OF_ORDER_EXPECTED,
    );

    let trades = fixture::parse_trades(OUT_OF_ORDER_TRADES).unwrap();
    let mut builder = TimeBarBuilder::new(1000);
    let bars = golden::replay(&mut builder, &trades);
    assert!(bars.iter().all(|b| b.open_time <= b.close_time));
    assert_eq!(builder.diagnostics().late_prints, 2, "trades 3 and 7");
}
