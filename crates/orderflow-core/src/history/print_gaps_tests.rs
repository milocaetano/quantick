use quantick_engine::test_support::dec;

use super::*;
use crate::capture::CaptureConfig;

fn history() -> LiquidityHistory {
    LiquidityHistory::new(CaptureConfig {
        price_grouping: dec("1"),
        retention_ms: 1_000,
        ..CaptureConfig::default()
    })
}

fn gaps(history: &LiquidityHistory) -> Vec<(i64, Option<i64>, String)> {
    history
        .print_coverage_gaps()
        .map(|gap| (gap.start_ms, gap.end_ms, gap.reason.clone()))
        .collect()
}

#[test]
fn a_stop_opens_one_gap_and_a_resume_closes_it() {
    let mut history = history();
    assert!(history.is_recording_prints());
    history.resume_print_recording(50);
    assert!(
        gaps(&history).is_empty(),
        "a resume with no stop records nothing"
    );

    history.stop_print_recording(100, PRINTS_OFF);
    history.stop_print_recording(150, "other");
    assert!(!history.is_recording_prints());
    assert_eq!(gaps(&history), [(100, None, PRINTS_OFF.to_owned())]);

    history.resume_print_recording(90);
    assert!(history.is_recording_prints());
    assert_eq!(
        gaps(&history),
        [(100, Some(100), PRINTS_OFF.to_owned())],
        "a gap never ends before it began"
    );
}

#[test]
fn retention_drops_print_gaps_that_ended_before_it() {
    let mut history = history();
    history.stop_print_recording(100, PRINTS_OFF);
    history.resume_print_recording(200);
    history.stop_print_recording(300, PRINTS_OFF);
    history.mark_gap(1_250, "transport_closed").unwrap();
    assert_eq!(gaps(&history), [(300, None, PRINTS_OFF.to_owned())]);

    history.mark_gap(1_400, "transport_closed").unwrap();
    assert_eq!(
        gaps(&history),
        [(400, None, PRINTS_OFF.to_owned())],
        "the open gap starts at the floor"
    );
}
