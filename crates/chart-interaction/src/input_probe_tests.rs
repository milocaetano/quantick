use super::*;

fn view(view: u64) -> Fingerprint {
    Fingerprint { view, marks: 0 }
}

#[test]
fn gestures_cycle_on_the_period_and_wait_for_the_one_in_flight() {
    let mut probe = InputProbe::new(1_000);
    assert_eq!(probe.due(0, 0, view(7)), None, "the first is a period away");
    assert_eq!(probe.due(999, 1, view(7)), None);
    assert_eq!(probe.due(1_000, 2, view(7)), Some(Gesture::Pan));
    assert_eq!(probe.due(5_000, 3, view(7)), None, "one gesture at a time");
    assert_eq!(
        probe.observe(4, view(8)),
        Some(Outcome {
            gesture: Gesture::Pan,
            frames: Some(2),
            by_mark: false
        })
    );
    assert_eq!(probe.due(5_000, 5, view(8)), Some(Gesture::Zoom));
    probe.observe(5, view(9));
    assert_eq!(probe.due(6_000, 6, view(9)), Some(Gesture::DoubleClick));
    probe.observe(7, view(10));
    assert_eq!(probe.due(7_000, 8, view(10)), Some(Gesture::Pan));
}

#[test]
fn a_late_answer_is_answered_but_not_on_time_and_silence_is_a_stall() {
    let mut probe = InputProbe::new(10);
    assert_eq!(probe.due(0, 0, view(1)), None);
    assert_eq!(probe.due(10, 0, view(1)), Some(Gesture::Pan));
    probe.delivered(2);
    assert_eq!(probe.observe(4, view(1)), None);
    assert!(
        probe.observe(5, view(2)).is_some(),
        "three frames after delivery"
    );
    probe.due(100, 6, view(2));
    assert_eq!(probe.observe(6 + STALL_FRAMES - 1, view(2)), None);
    assert_eq!(
        probe.observe(6 + STALL_FRAMES, view(2)),
        Some(Outcome {
            gesture: Gesture::Zoom,
            frames: None,
            by_mark: false
        })
    );
    let summary = probe.summary();
    assert_eq!(
        (
            summary.sent,
            summary.answered,
            summary.on_time,
            summary.stalls
        ),
        (2, 1, 0, 1)
    );
    assert_eq!(summary.slowest_answer_frames, 3);
}

#[test]
fn frame_percentiles_count_freezes_and_the_tail() {
    let mut probe = InputProbe::new(1_000);
    probe.record_frame(900.0);
    assert_eq!(probe.due(0, 0, view(0)), None);
    assert_eq!(probe.due(1_000, 1, view(0)), Some(Gesture::Pan));
    for _ in 0..990 {
        probe.record_frame(16.6);
    }
    for _ in 0..9 {
        probe.record_frame(40.2);
    }
    probe.record_frame(300.0);
    let summary = probe.summary();
    assert_eq!(summary.frames, 1_000);
    assert_eq!(summary.freezes, 1);
    assert_eq!(summary.worst_ms, 300.0);
    assert_eq!(summary.opening_worst_ms, 900.0, "kept apart from the run");
    assert_eq!(
        summary.p99_ms, 17.0,
        "990 of 1000 sit in the 16.5-17 bucket"
    );
    probe.record_frame(40.2);
    assert_eq!(probe.summary().p99_ms, 40.5);
}

#[test]
fn a_moved_mark_answers_and_is_counted_apart() {
    let mut probe = InputProbe::new(10);
    let before = Fingerprint { view: 1, marks: 1 };
    assert_eq!(probe.due(0, 0, before), None);
    assert_eq!(probe.due(10, 0, before), Some(Gesture::Pan));
    let moved = probe.observe(1, Fingerprint { view: 1, marks: 2 });
    assert_eq!(moved.map(|outcome| outcome.by_mark), Some(true));
    let summary = probe.summary();
    assert_eq!((summary.answered, summary.answered_by_mark), (1, 1));
}
