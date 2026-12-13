use super::*;
use std::str::FromStr as _;

#[test]
fn a_path_with_backslashes_and_quotes_stays_valid_json() {
    // Windows paths are the reason this matters: every session file the
    // harness names on this desk contains backslashes.
    let line = Event::new("BACKTEST_SESSION_FAILED")
        .text("file", r#"C:\replay\WIN"Q26"\a.csv"#)
        .text("detail", "line 1:\n\tbad")
        .line();
    assert_eq!(
        line,
        r#"{"event_code":"BACKTEST_SESSION_FAILED","file":"C:\\replay\\WIN\"Q26\"\\a.csv","detail":"line 1:\n\tbad"}"#
    );
}

#[test]
fn an_absent_ratio_is_null_not_zero() {
    // The stderr twin of the report's `n/a`: a machine reading this must
    // not learn "profit factor 0" from a run that had no losses.
    let line = Event::new("BACKTEST_SESSION_DONE")
        .maybe_decimal("profit_factor", None)
        .maybe_decimal(
            "expectancy_points",
            Some(Decimal::from_str("1.50").expect("a decimal")),
        )
        .line();
    assert_eq!(
        line,
        r#"{"event_code":"BACKTEST_SESSION_DONE","profit_factor":null,"expectancy_points":1.5}"#
    );
}

#[test]
fn control_characters_take_the_unicode_escape() {
    let line = Event::new("X").text("k", "a\u{1}b").line();
    assert_eq!(line, r#"{"event_code":"X","k":"a\u0001b"}"#);
}
