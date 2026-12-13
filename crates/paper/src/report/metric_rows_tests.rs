use super::*;

#[test]
fn an_empty_report_reads_blank_where_a_ratio_has_no_denominator() {
    let report = PerformanceReport::from_trades(&[]);
    let rows = metric_rows(&report);
    let value = |label: &str| {
        let row = rows.iter().find(|row| row.0 == label).expect(label);
        row.1.clone()
    };
    assert_eq!(value("trades"), "0 (0 long / 0 short)");
    assert_eq!(value("recovery factor"), "—");
    assert_eq!(value("payoff ratio"), "—");
    assert!(rows.iter().all(|(_, _, explain)| !explain.is_empty()));
    let sides = side_rows();
    assert_eq!(sides[0].0, "trades");
    assert_eq!((sides[0].1)(&report.long), "0");
    assert_eq!((sides[2].1)(&report.long), "—", "0/0 is no win rate");
    assert_eq!(value("gross / fees / net"), "0 / 0 / 0 pts");
}

#[test]
fn the_fees_row_shows_what_the_gross_paid_to_become_the_net() {
    let trade = quantick_trading::ClosedTrade {
        fees_points: Decimal::from(4),
        ..quantick_trading::ClosedTrade::new(
            quantick_engine::Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(111),
            0,
            1_000,
        )
    };
    let rows = metric_rows(&PerformanceReport::from_trades(&[trade]));
    let row = rows
        .iter()
        .find(|row| row.0 == "gross / fees / net")
        .expect("the fees row");
    assert_eq!(row.1, "+11 / 4 / +7 pts");
}
