use super::*;

#[test]
fn an_absent_ratio_never_prints_as_zero() {
    assert_eq!(maybe(None), NOT_AVAILABLE);
    assert_eq!(maybe_signed(None), NOT_AVAILABLE);
    assert_eq!(percent(None), NOT_AVAILABLE);
    assert_eq!(duration(None), NOT_AVAILABLE);
    assert_eq!(maybe(Some(Decimal::ZERO)), "0", "a real zero still prints");
}

#[test]
fn signs_and_rounding_are_stable() {
    assert_eq!(
        signed(Decimal::from_str_exact("12.500").expect("d")),
        "+12.5"
    );
    assert_eq!(
        signed(Decimal::from_str_exact("-3.14159").expect("d")),
        "-3.14"
    );
    assert_eq!(signed(Decimal::ZERO), "0");
    assert_eq!(
        percent(Some(Decimal::from_str_exact("54.05").expect("d"))),
        "54.05%"
    );
}

/// A finished round trip with the given signed result.
fn trade(points: i64) -> quantick_trading::ClosedTrade {
    // Each call is its own position: closes sharing an opening time are one.
    static OPENED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let opened_ms = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    quantick_trading::ClosedTrade {
        entry_agg_id: Some(1),
        exit_agg_id: Some(2),
        ..quantick_trading::ClosedTrade::new(
            quantick_engine::Side::Buy,
            Decimal::ONE,
            Decimal::from(100),
            Decimal::from(100 + points),
            opened_ms,
            opened_ms + 60_000,
        )
    }
}

#[test]
fn a_loss_never_prints_with_a_plus_in_front_of_it() {
    // `sim::report` reports the losing side as a magnitude. Rendering
    // that through the signed formatter would print "avg loss +40.99",
    // which reads as a profit — the one formatting bug in this file that
    // would actually mislead a trader.
    let report = PerformanceReport::from_trades(&[trade(30), trade(-40), trade(-10)]);
    assert_eq!(report.avg_loss, Some(Decimal::from(25)), "a magnitude");
    assert_eq!(report.largest_loss, Decimal::from(40), "a magnitude");

    let text = push_block(&report);
    assert!(text.contains("avg loss          25"), "{text}");
    assert!(text.contains("largest loss      40"), "{text}");
    assert!(!text.contains("avg loss          +"), "{text}");
    assert!(!text.contains("largest loss      +"), "{text}");
    // The genuinely signed figures keep their sign.
    assert!(text.contains("net points        -20"), "{text}");
}

fn push_block(report: &PerformanceReport) -> String {
    let mut out = String::new();
    push_metrics(&mut out, report);
    out
}

#[test]
fn every_run_names_the_limit_fill_rule_it_ran_on() {
    use crate::fills::LimitFills;
    let rows = [
        (LimitFills::Conservative, "one tick through the limit price"),
        (
            LimitFills::Touch,
            "on a touch at full size (--touch-limits)",
        ),
        (LimitFills::TouchWithoutTick, "no --tick-size"),
    ];
    for (fills, expected) in rows {
        let outcome = RunOutcome::from_sessions(
            "ema-cross(9/21)",
            crate::bars::BarSpec::Tick(10),
            fills,
            Vec::new(),
        );
        let text = render_run(&outcome);
        let second = text.lines().nth(1).unwrap_or_default();
        assert!(
            second.starts_with("limit fills: ") && second.contains(expected),
            "{fills:?} under the header:
{text}"
        );
    }
}

#[test]
fn durations_read_in_the_coarsest_useful_unit() {
    assert_eq!(duration(Some(450)), "450ms");
    assert_eq!(duration(Some(9_000)), "9s");
    assert_eq!(duration(Some(187_000)), "3m 07s");
    assert_eq!(duration(Some(3_720_000)), "1h 02m");
}
