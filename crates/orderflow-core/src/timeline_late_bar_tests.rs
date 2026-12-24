//! Bars opened by late prints, on every rule that takes prints in arrival
//! order: the timeline keeps the bars' order and never runs backwards.
use super::*;
use quantick_engine::bar_registry::BUILTIN_BARS;
use quantick_engine::test_support::{flat_bar, trade};
use quantick_engine::{DealSample, Side};

const RULES: [&str; 5] = [
    "tick:1",
    "volume:1",
    "renko:2",
    "imbalance:trades:2",
    "trades:1",
];
const T0: i64 = 1_790_046_000_000;
const STEP_MS: i64 = 400;

/// A hundred prints, enough for Renko to know its step, cut by `rule`, those of `late` stamped back by `back_ms`.
fn bars(rule: &str, late: std::ops::Range<i64>, back_ms: i64) -> Vec<Bar> {
    let mut builder = BUILTIN_BARS.parse(rule).unwrap().build();
    let mut closed = Vec::new();
    for n in 0..100_i64 {
        let at = T0 + n * STEP_MS;
        if let Some(input) = builder.deal_counter_input() {
            input.observe(DealSample {
                time_ms: at - 1,
                session_deals: u64::try_from(n).unwrap(),
            });
        }
        let stamp = at - if late.contains(&n) { back_ms } else { 0 };
        let id = u64::try_from(n).unwrap();
        let price = (100 + 3 * n).to_string();
        builder.push_into(&trade(id, stamp, &price, "1", Side::Buy), &mut closed);
    }
    closed.extend(builder.partial().cloned());
    closed
}

/// The slots as they were cut before late bars had a rule.
fn cut_at_opens(bars: &[Bar], edge: Option<LiveEdge>) -> Vec<(i64, i64)> {
    let last = bars.len() - 1;
    bars.iter()
        .enumerate()
        .map(|(n, bar)| {
            let end = match edge {
                Some(edge) if n == last && edge.on_newest_bar => bar.close_time.max(edge.now_ms),
                _ => bars
                    .get(n + 1)
                    .map_or(bar.close_time, |next| next.open_time),
            };
            (bar.open_time, end.max(bar.open_time + 1))
        })
        .collect()
}

fn spans(timeline: &BarTimeline) -> Vec<(i64, i64)> {
    let slots = timeline.slots.iter();
    slots.map(|slot| (slot.start_ms, slot.end_ms)).collect()
}

#[test]
fn a_timeline_over_late_bars_never_runs_backwards() {
    for rule in RULES {
        let mut reordered = 0;
        for late in [90..91, 90..94, 97..100] {
            for back_ms in [0, 1, 1_000, 60_000] {
                let bars = bars(rule, late.clone(), back_ms);
                assert!(bars.len() >= 20, "{rule} cut {} bars", bars.len());
                for shown in 1..=3 {
                    for window in bars.windows(shown) {
                        let ordered = window.is_sorted_by_key(|bar| bar.open_time);
                        reordered += usize::from(!ordered);
                        let now = window.last().unwrap().close_time;
                        let edge = |now_ms, on_newest_bar| {
                            Some(LiveEdge {
                                on_newest_bar,
                                ..LiveEdge::new(now_ms, 5_000)
                            })
                        };
                        // The last lane ends long before every bar.
                        for edge in [None, edge(now, true), edge(now, false), edge(1_401, false)] {
                            let case =
                                format!("{rule} {late:?} back {back_ms} {window:?} {edge:?}");
                            let timeline = BarTimeline::from_bars(0, window, None, edge);
                            let spans = spans(&timeline);
                            if ordered {
                                assert_eq!(spans, cut_at_opens(window, edge), "{case}");
                            }
                            assert_eq!(spans.len(), shown, "{case}");
                            assert!(spans.iter().all(|span| span.0 < span.1), "{case}");
                            assert!(
                                ordered || spans.is_sorted_by(|a, b| a.1 <= b.0),
                                "{case}: {spans:?}"
                            );
                            for bar in &bars {
                                assert!(timeline.locate_clamped(bar.open_time).is_some());
                            }
                        }
                    }
                }
            }
        }
        assert!(reordered > 0, "{rule} opened no bar back in time");
    }
}

/// The two stamps of the panic seen in the book worker.
#[test]
fn a_late_bar_starts_once_the_one_before_it_closed() {
    let late = [flat_bar(12_300, 12_300), flat_bar(1_400, 1_400)];
    let timeline = BarTimeline::from_bars(0, &late, None, None);
    assert_eq!(spans(&timeline), [(12_300, 12_301), (12_301, 12_302)]);
    assert_eq!(timeline.locate(1_400), None, "never placed at a wrong time");

    let kept = [
        flat_bar(100, 190),
        flat_bar(200, 290),
        flat_bar(150, 390),
        flat_bar(400, 490),
    ];
    let timeline = BarTimeline::from_bars(0, &kept, None, None);
    assert_eq!(
        spans(&timeline),
        [(100, 200), (200, 290), (290, 400), (400, 490)]
    );
}
