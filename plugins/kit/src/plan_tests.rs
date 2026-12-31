use super::*;

const MINUTE: i64 = 60_000;
const DAY: i64 = 24 * 60 * MINUTE;

#[test]
fn no_slice_width_asks_for_the_whole_span_at_once() {
    let plan = plan(1_000_000, 90 * DAY, None);
    assert_eq!(
        plan,
        vec![OhlcvWindow {
            from_ms: 1_000_000 - 90 * DAY,
            to_ms: 1_000_000,
            last: true,
        }]
    );
}

#[test]
fn a_slice_at_least_as_wide_as_the_span_is_one_window() {
    let one = plan(0, 7 * DAY, Some(7 * DAY));
    assert_eq!(one.len(), 1);
    assert!(one[0].last);
    let wider = plan(0, 7 * DAY, Some(30 * DAY));
    assert_eq!(wider, one);
}

#[test]
fn a_nonsense_slice_width_falls_back_to_one_window() {
    for width in [0, -1, i64::MIN] {
        let plan = plan(0, 90 * DAY, Some(width));
        assert_eq!(plan.len(), 1, "width {width} should not slice");
        assert!(plan[0].last);
    }
}

#[test]
fn slices_run_newest_first_and_only_the_oldest_is_last() {
    let now = 100 * DAY;
    let plan = plan(now, 90 * DAY, Some(7 * DAY));
    assert!(plan.len() > 1);
    assert_eq!(plan[0].to_ms, now, "the first window ends at now");
    for pair in plan.windows(2) {
        assert!(
            pair[0].from_ms > pair[1].to_ms,
            "windows must walk backwards in time"
        );
    }
    assert!(!plan[0].last);
    assert!(plan.last().expect("non-empty").last);
    assert_eq!(
        plan.iter().filter(|window| window.last).count(),
        1,
        "exactly one reply ends the request"
    );
}
/// Reaching further back is the same plan with a different right-hand
/// edge — which is the whole reason `FetchOhlcv::before_ms` needed no new
/// planning code. A *load older* passes the millisecond before the oldest
/// bucket it holds, so the two runs must meet exactly: the newest window
/// of the older plan ends there, and nothing it covers was already drawn.
#[test]
fn a_plan_anchored_before_held_history_meets_it_without_overlapping() {
    let held_oldest = 1_000_000_000_i64;
    let span = 7 * 24 * 60 * 60 * 1_000;
    let older = plan(held_oldest - 1, span, Some(24 * 60 * 60 * 1_000));

    assert_eq!(
        older.first().expect("a plan is never empty").to_ms,
        held_oldest - 1,
        "the newest window stops one millisecond short of what is held"
    );
    assert_eq!(
        older.last().expect("a plan is never empty").from_ms,
        held_oldest - 1 - span,
        "and the oldest reaches a full span further back"
    );
    assert!(
        older.iter().all(|window| window.to_ms < held_oldest),
        "no window claims a bucket already on screen"
    );
}

#[test]
fn the_windows_cover_the_whole_span_without_overlapping() {
    let now = 100 * DAY;
    let span = 90 * DAY;
    let plan = plan(now, span, Some(7 * DAY));
    assert_eq!(plan[0].to_ms, now);
    assert_eq!(plan.last().expect("non-empty").from_ms, now - span);
    for pair in plan.windows(2) {
        // Newer window's first millisecond sits immediately after the
        // older window's last: contiguous, and no shared millisecond.
        assert_eq!(pair[0].from_ms, pair[1].to_ms + 1);
    }
    for window in &plan {
        assert!(window.from_ms <= window.to_ms);
    }
}

#[test]
fn the_slice_count_is_capped_and_the_span_still_covered() {
    let now = 1_000 * DAY;
    let span = 90 * DAY;
    // One minute per slice would ask for 129 600 replies.
    let plan = plan(now, span, Some(MINUTE));
    assert!(
        plan.len() <= MAX_SLICES,
        "{} slices exceeds the cap",
        plan.len()
    );
    assert_eq!(plan[0].to_ms, now);
    assert_eq!(plan.last().expect("non-empty").from_ms, now - span);
    for pair in plan.windows(2) {
        assert_eq!(pair[0].from_ms, pair[1].to_ms + 1);
    }
}

/// The cap is what bounds the per-slice refold work, so it holds for
/// every input the type permits — including the ones that overflow a
/// naive `ceil`, which must saturate rather than panic.
#[test]
fn no_input_the_type_permits_exceeds_the_cap_or_panics() {
    let cases = [
        (0_i64, 90 * DAY, 1_i64),
        (i64::MAX, i64::MAX, 1),
        (i64::MAX, i64::MAX, MINUTE),
        (i64::MIN, i64::MAX, DAY),
        (0, i64::MAX, i64::MAX - 1),
        (0, 90 * DAY, MINUTE),
    ];
    for (now, span, slice) in cases {
        let plan = plan(now, span, Some(slice));
        assert!(
            !plan.is_empty() && plan.len() <= MAX_SLICES,
            "now={now} span={span} slice={slice} gave {} windows",
            plan.len()
        );
        assert_eq!(
            plan.iter().filter(|window| window.last).count(),
            1,
            "exactly one reply must close the request"
        );
        for window in &plan {
            assert!(window.from_ms <= window.to_ms);
        }
    }
}

#[test]
fn a_degenerate_span_still_produces_one_answerable_window() {
    for span in [0, -1, i64::MIN] {
        let plan = plan(1_000, span, Some(DAY));
        assert_eq!(plan.len(), 1, "span {span} should answer once");
        assert!(plan[0].last);
        assert_eq!(plan[0].to_ms, 1_000);
    }
}

#[test]
fn the_oldest_window_absorbs_the_remainder_instead_of_being_a_sliver() {
    // 10 days in 3-day slices: 4 windows, and the last must not be the
    // one-day leftover a naive walk would leave.
    let plan = plan(100 * DAY, 10 * DAY, Some(3 * DAY));
    let widths: Vec<i64> = plan
        .iter()
        .map(|window| window.to_ms - window.from_ms)
        .collect();
    let smallest = widths.iter().copied().min().expect("non-empty");
    let largest = widths.iter().copied().max().expect("non-empty");
    assert!(smallest * 2 >= largest, "windows are lopsided: {widths:?}");
}
