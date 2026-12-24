//! Bars out of time order, on every rule that takes prints in arrival order.
use std::ops::Range;

use super::*;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::test_support::{flat_bar, trade};
use quantick_engine::{DealSample, Side};

/// `trades:N` counts the venue's deals.
const RULES: [&str; 5] = [
    "tick:1",
    "volume:1",
    "renko:2",
    "imbalance:trades:2",
    "trades:1",
];
const T0: i64 = 1_790_046_000_000;

/// A hundred prints, enough for Renko to know its step, cut by `rule`, those
/// of `odd` stamped back by `back_ms`, or ahead when it is negative.
fn cut(rule: &str, odd: Range<i64>, back_ms: i64) -> Vec<Bar> {
    let mut builder = BUILTIN_BARS.parse(rule).unwrap().build();
    let mut closed = Vec::new();
    for n in 0..100_i64 {
        let at = T0 + n * 400;
        let id = u64::try_from(n).unwrap();
        if let Some(input) = builder.deal_counter_input() {
            input.observe(DealSample {
                time_ms: at - 1,
                session_deals: id,
            });
        }
        let stamp = at - if odd.contains(&n) { back_ms } else { 0 };
        let price = (100 + 3 * n).to_string();
        builder.push_into(&trade(id, stamp, &price, "1", Side::Buy), &mut closed);
    }
    closed
}

/// The slots of `bars` alone on a timeline.
fn slots(bars: &[Bar], edge: Option<LiveEdge>) -> Vec<(i64, i64)> {
    let timeline = BarTimeline::from_bars(0, bars, None, edge);
    let all = timeline.slots_between(i64::MIN, i64::MAX);
    all.map(|slot| (slot.start_ms, slot.end_ms)).collect()
}

/// The slots as they were cut before bars out of order had a rule.
fn cut_at_opens(bars: &[Bar]) -> Vec<(i64, i64)> {
    let next_opens = bars.iter().skip(1).map(|bar| Some(bar.open_time));
    bars.iter()
        .zip(next_opens.chain([None]))
        .map(|(bar, next)| (bar.open_time, next.unwrap_or(bar.close_time)))
        .map(|(open, end)| (open, end.max(open + 1)))
        .collect()
}

#[test]
fn slots_keep_time_order_and_bars_in_order_keep_their_own_times() {
    for rule in RULES {
        for odd in [90..91, 90..94, 97..100] {
            for back_ms in [0, 1, 1_000, 60_000, -1_000, -60_000] {
                let case = format!("{rule} {odd:?} back {back_ms}");
                let bars = cut(rule, odd.clone(), back_ms);
                let ordered = bars.is_sorted_by_key(|bar| bar.open_time);
                assert!(ordered || back_ms.abs() >= 1_000, "{case}");
                for shown in [1, 2, 3, 10, bars.len()] {
                    for window in bars.windows(shown) {
                        let slots = slots(window, None);
                        assert!(
                            slots.is_sorted_by(|a, b| a.0 <= b.0 && a.1 <= b.1),
                            "{case}"
                        );
                        if window.is_sorted_by_key(|bar| bar.open_time) {
                            assert_eq!(slots, cut_at_opens(window), "{case}");
                        }
                    }
                }
            }
        }
    }
}

/// Any time is found on any of these timelines, lane or not.
#[test]
fn a_timeline_over_bars_out_of_order_never_runs_backwards() {
    for rule in RULES {
        let bars = cut(rule, 90..94, 60_000);
        let ordered = bars.is_sorted_by_key(|bar| bar.open_time);
        assert!(!ordered, "{rule} opened no bar back in time");
        for shown in 1..=3 {
            for window in bars.windows(shown) {
                let now_ms = window[shown - 1].close_time;
                for edge in [
                    None,
                    Some(LiveEdge::new(now_ms, 5_000)),
                    // A lane that ended long before every bar.
                    Some(LiveEdge {
                        on_newest_bar: false,
                        ..LiveEdge::new(1_401, 5_000)
                    }),
                ] {
                    let timeline = BarTimeline::from_bars(0, window, None, edge);
                    let slots = slots(window, edge);
                    assert_eq!(slots.len(), shown);
                    assert!(slots.is_sorted_by(|a, b| a.0 <= b.0 && a.1 <= b.1));
                    for bar in &bars {
                        assert!(timeline.locate_clamped(bar.open_time).is_some());
                    }
                }
            }
        }
    }
}

type Spans = &'static [(i64, i64)];

#[test]
fn a_bar_out_of_order_fits_between_its_neighbours() {
    let cases: [(&str, Spans, Spans); 8] = [
        (
            "late",
            &[(100, 190), (200, 290), (150, 390), (400, 490)],
            &[(100, 200), (200, 290), (290, 400), (400, 490)],
        ),
        (
            "ahead: the bars after it keep their times",
            &[(100, 190), (9_000, 9_000), (300, 390), (400, 490)],
            &[(100, 190), (190, 300), (300, 400), (400, 490)],
        ),
        (
            "late, with no time left before the next bar",
            &[(100, 190), (200, 290), (150, 290), (290, 400)],
            &[(100, 200), (200, 290), (290, 291), (290, 400)],
        ),
        (
            "the first bar ahead: every bar after it keeps its times",
            &[(9_000, 9_000), (100, 190), (200, 290), (300, 390)],
            &[(100, 101), (100, 200), (200, 300), (300, 390)],
        ),
        (
            "a late bar second: the first keeps its open",
            &[(200, 290), (150, 390), (400, 490)],
            &[(200, 290), (290, 400), (400, 490)],
        ),
        (
            "only a late bar behind the first: the first is taken for ahead",
            &[(200, 290), (150, 190)],
            &[(150, 151), (150, 190)],
        ),
        (
            "a clock that steps back and stays: thin slots until it catches up",
            &[(9_000, 9_090), (9_100, 9_190), (100, 190), (200, 290)],
            &[
                (9_000, 9_100),
                (9_100, 9_190),
                (9_190, 9_191),
                (9_191, 9_192),
            ],
        ),
        (
            "the stamps of the panic seen in the book worker",
            &[(12_300, 12_300), (1_400, 1_400)],
            &[(1_400, 1_401), (1_400, 1_401)],
        ),
    ];
    for (case, stamps, expected) in cases {
        let bars: Vec<Bar> = stamps.iter().map(|&(a, b)| flat_bar(a, b)).collect();
        assert_eq!(slots(&bars, None), expected, "{case}");
    }
}
