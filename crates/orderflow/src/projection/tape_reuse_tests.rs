//! What a fold's coverage comparison reads: a truncation before or at the
//! range a fold read changes nothing it copies; one inside it does.
use super::clipped;
use crate::history::CoverageSegment;

const READ: (i64, i64) = (1_000, 2_000);

fn segment(generation: u64, start_ms: i64, end_ms: Option<i64>) -> CoverageSegment {
    CoverageSegment {
        generation,
        start_ms,
        end_ms,
    }
}

#[test]
fn a_truncation_changes_the_coverage_read_only_inside_the_range() {
    let recorded = [segment(1, 0, Some(500)), segment(2, 500, None)];
    for (case, truncated, same) in [
        ("cut before the range", vec![segment(2, 700, None)], true),
        (
            "cut exactly at the range's start",
            vec![segment(2, 1_000, None)],
            true,
        ),
        ("cut inside the range", vec![segment(2, 1_200, None)], false),
        (
            "another generation inside the range",
            vec![segment(2, 500, Some(1_500)), segment(3, 1_500, None)],
            false,
        ),
        (
            "a generation ending after the range",
            vec![segment(2, 500, Some(2_000)), segment(3, 2_000, None)],
            true,
        ),
    ] {
        assert_eq!(
            clipped(&recorded, READ).eq(clipped(&truncated, READ)),
            same,
            "{case}"
        );
    }
}
