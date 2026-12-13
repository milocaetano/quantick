use super::*;

#[test]
fn empty_stats_report_none() {
    let s = FrameStats::new(8);
    assert!(s.avg_ms().is_none());
    assert!(s.fps().is_none());
    assert!(s.worst_ms().is_none());
}

#[test]
fn avg_fps_and_worst() {
    let mut s = FrameStats::new(8);
    s.record(10.0);
    s.record(20.0);
    s.record(30.0);
    assert!((s.avg_ms().unwrap() - 20.0).abs() < 0.001);
    assert!((s.fps().unwrap() - 50.0).abs() < 0.001); // 1000 / 20
    assert!((s.worst_ms().unwrap() - 30.0).abs() < 0.001);
}

#[test]
fn a_frame_records_the_interval_since_the_previous_one() {
    let mut s = FrameStats::new(8);
    let start = Instant::now();
    s.record_frame(start);
    assert!(s.avg_ms().is_none(), "the first frame has no interval");
    assert_eq!(s.last_frame(), Some(start));
    let later = start + std::time::Duration::from_millis(20);
    s.record_frame(later);
    assert!((s.avg_ms().unwrap() - 20.0).abs() < 0.001);
    assert_eq!(s.last_frame(), Some(later));
    s.record_frame(start);
    assert!(
        (s.avg_ms().unwrap() - 10.0).abs() < 0.001,
        "a clock step back records zero"
    );
}

#[test]
fn the_readout_marks_an_unmeasured_figure_instead_of_a_zero() {
    for (row, figures, expected) in [
        (
            "measured",
            (Some(60.0), Some(16.66), Some(4.2)),
            "  60 fps ·  16.7 ms · cpu  4.2 ms",
        ),
        (
            "no frame yet",
            (None, None, None),
            "   — fps ·     — ms · cpu    — ms",
        ),
        (
            "cpu not yet sampled",
            (Some(60.0), Some(16.66), None),
            "  60 fps ·  16.7 ms · cpu    — ms",
        ),
    ] {
        assert_eq!(
            perf_readout(figures.0, figures.1, figures.2),
            expected,
            "{row}"
        );
    }
}

#[test]
fn window_evicts_oldest() {
    let mut s = FrameStats::new(2);
    s.record(100.0);
    s.record(10.0);
    s.record(20.0); // evicts 100
    assert!((s.avg_ms().unwrap() - 15.0).abs() < 0.001);
    assert!((s.worst_ms().unwrap() - 20.0).abs() < 0.001);
}
