use super::*;
use rust_decimal::Decimal;
use std::str::FromStr as _;

fn bar(close: &str, trade_count: u64) -> Bar {
    let c = Decimal::from_str(close).unwrap();
    Bar {
        open_time: 0,
        close_time: 0,
        open: c,
        high: c,
        low: c,
        close: c,
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count,
    }
}

#[test]
fn identical_bars_have_no_diff() {
    let bars = vec![bar("1.0", 1)];
    assert!(diff_bars(&bars, &bars).is_none());
}

#[test]
fn diff_names_the_bar_and_the_fields() {
    let expected = vec![bar("36000.30", 3)];
    let got = vec![bar("36000.00", 2)];
    let report = diff_bars(&expected, &got).expect("bars differ");
    assert!(report.contains("bar[0]"), "{report}");
    assert!(
        report.contains("close expected 36000.30, got 36000.00"),
        "{report}"
    );
    assert!(report.contains("trade_count expected 3, got 2"), "{report}");
}

#[test]
fn diff_flags_a_missing_bar() {
    let expected = vec![bar("1.0", 1), bar("2.0", 1)];
    let got = vec![bar("1.0", 1)];
    let report = diff_bars(&expected, &got).expect("lengths differ");
    assert!(report.contains("bar[1]: missing"), "{report}");
}

#[test]
fn diff_flags_an_extra_bar() {
    let expected = vec![bar("1.0", 1)];
    let got = vec![bar("1.0", 1), bar("2.0", 1)];
    let report = diff_bars(&expected, &got).expect("lengths differ");
    assert!(report.contains("bar[1]: unexpected"), "{report}");
}
