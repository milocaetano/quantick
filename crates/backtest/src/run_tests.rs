use super::*;

#[test]
fn the_median_of_nothing_is_not_zero() {
    assert_eq!(median(&mut []), None);
    assert_eq!(median(&mut [Decimal::from(3)]), Some(Decimal::from(3)));
    assert_eq!(
        median(&mut [Decimal::from(1), Decimal::from(4)]),
        Some(Decimal::from_str_exact("2.5").expect("a decimal"))
    );
    assert_eq!(
        median(&mut [Decimal::from(9), Decimal::from(1), Decimal::from(4)]),
        Some(Decimal::from(4)),
        "the input is sorted before the middle is taken"
    );
}

#[test]
fn anomaly_counts_add_up_across_sessions() {
    let mut a = Anomalies::default();
    a.observe(&VenueEvent::Rejected(RejectReason::NoMarketPrice));
    a.observe(&VenueEvent::Rejected(RejectReason::NoMarketPrice));
    a.observe(&VenueEvent::BracketDropped {
        reason: RejectReason::StopLossOnWrongSide(quantick_engine::Side::Buy),
    });
    assert_eq!(a.rejections(), 2);
    assert_eq!(a.dropped_brackets(), 1);
    assert!(!a.is_clean());

    let mut total = Anomalies::default();
    total.absorb(&a);
    total.absorb(&a);
    assert_eq!(total.rejections(), 4);
    assert_eq!(total.rejected.get("no_market_price"), Some(&4));
    assert_eq!(total.dropped_brackets(), 2);
    assert!(Anomalies::default().is_clean());
}

#[test]
fn prints_the_bar_rule_could_not_cut_dirty_the_run_and_add_up() {
    let mut a = Anomalies::default();
    a.observe_rule(quantick_engine::BarBuilderDiagnostics {
        held_prints: 7,
        late_prints: 2,
        ..Default::default()
    });
    a.observe_rule(quantick_engine::BarBuilderDiagnostics::default());
    assert_eq!(a.bar_rule.get("prints_held_uncut"), Some(&7));
    assert_eq!(a.bar_rule.get("prints_off_grid"), None, "zero is no entry");
    assert_eq!(a.late_prints, 2, "labelled beside the codes, never summed");
    assert!(!a.is_clean());

    let mut total = Anomalies::default();
    total.absorb(&a);
    total.absorb(&a);
    assert_eq!(total.bar_rule_prints(), 14);
    assert_eq!(total.late_prints, 4);

    let mut late_only = Anomalies::default();
    late_only.observe_rule(quantick_engine::BarBuilderDiagnostics {
        late_prints: 1,
        ..Default::default()
    });
    assert!(late_only.is_clean(), "a late print is placed, not refused");
}
