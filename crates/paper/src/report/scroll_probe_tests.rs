use super::*;
#[test]
fn invalid_or_unbounded_requests_do_not_arm() {
    for value in [
        "report:0",
        "report:121",
        "rows:-32768",
        "chart:3",
        "rows:NaN",
    ] {
        assert!(ScrollProbe::parse(value).is_none(), "{value}");
    }
}
#[test]
fn wheel_delivery_is_bounded_and_waits_for_real_geometry() {
    let mut probe = ScrollProbe::parse("report:-2").unwrap();
    let steps: Vec<_> = (0..1000).filter_map(|_| probe.frame(true)).collect();
    assert_eq!(steps, [-120.0, -120.0]);
    let mut absent = ScrollProbe::parse("rows:2").unwrap();
    assert!((0..1000).all(|_| absent.frame(false).is_none()));
    assert!(absent.frame(true).is_none());
}

#[test]
fn sequence_targets_painted_surfaces_with_separate_settling() {
    let mut probe = ReportScroll::default();
    assert!(probe.arm("report:-2,rows:1"));
    probe.report([10.0, 20.0, 100.0, 80.0]);
    probe.rows([30.0, 40.0, 70.0, 60.0]);
    let events: Vec<_> = (0..1000)
        .filter_map(|frame| probe.input(true).map(|event| (frame, event)))
        .collect();
    assert_eq!(
        events,
        [
            (120, (99.0, 50.0, -120.0)),
            (133, (99.0, 50.0, -120.0)),
            (254, (50.0, 50.0, 120.0)),
        ]
    );
}

#[test]
fn stage_and_total_notch_budgets_reject_the_entire_plan() {
    let mut probe = ReportScroll::default();
    assert!(probe.arm("report:30,rows:-30,report:30,rows:-30"));
    for invalid in [
        "report:1,rows:1,report:1,rows:1,report:1",
        "report:60,rows:-61",
        "report:1,rows:0",
        "report:1,",
        "",
    ] {
        assert!(!probe.arm(invalid), "{invalid}");
        assert!(!probe.active());
        probe.report([0.0, 0.0, 100.0, 100.0]);
        assert!((0..2000).all(|_| probe.input(true).is_none()));
    }
}

#[test]
fn closed_or_missing_targets_expire_and_cannot_replay_later() {
    for open in [false, true] {
        let mut probe = ReportScroll::default();
        assert!(probe.arm("report:-120"));
        if !open {
            probe.report([0.0, 0.0, 100.0, 100.0]);
        }
        assert!((0..122).all(|_| probe.input(open).is_none()));
        probe.report([0.0, 0.0, 100.0, 100.0]);
        assert!((0..2000).all(|_| probe.input(true).is_none()));
    }
}

#[test]
fn missing_rows_do_not_block_later_report_stage() {
    let mut probe = ReportScroll::default();
    assert!(!probe.arm("rows:-120,report:1"));
    assert!(!probe.active());
    assert!(probe.arm("rows:-1,report:1"));
    probe.rows([0.0, 0.0, 100.0, 100.0]);
    // A new report paint invalidates the previous nested viewport.
    probe.report([0.0, 0.0, 100.0, 100.0]);
    let events: Vec<_> = (0..1000).filter_map(|_| probe.input(true)).collect();
    assert_eq!(events, [(99.0, 50.0, 120.0)]);
}
