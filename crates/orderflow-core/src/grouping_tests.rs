use super::*;
use quantick_orderbook::BookSide;
use std::str::FromStr as _;

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn run(
    side: RestingSide,
    price: &str,
    quantity: &str,
    start_ms: i64,
    end_ms: Option<i64>,
) -> LiquidityRun {
    LiquidityRun {
        generation: 7,
        side,
        price_bucket: dec(price),
        quantity: dec(quantity),
        start_ms,
        end_ms,
        left_view: false,
    }
}

fn coverage(start_ms: i64, end_ms: Option<i64>) -> CoverageSegment {
    CoverageSegment {
        generation: 7,
        start_ms,
        end_ms,
    }
}

fn window() -> GroupingWindow {
    GroupingWindow {
        start_ms: 0,
        end_ms: 1_000,
        open_run_end_ms: 1_000,
        price_low: dec("99"),
        price_high: dec("104"),
    }
}

/// Culling by raw price before the bucket division drops only runs the
/// visual window could never show: the sweep equals one over the runs the
/// division itself keeps, edge-straddling ranges included.
#[test]
fn the_raw_price_cull_keeps_every_run_a_visible_range_sums() {
    let mut runs = Vec::new();
    for (index, price) in (90..120).enumerate() {
        let index = i64::try_from(index).unwrap();
        let side = if price < 105 {
            BookSide::Bid
        } else {
            BookSide::Ask
        };
        for step in 0..4 {
            let start_ms = step * 250 + index;
            let end_ms = (step < 3).then_some(start_ms + 250);
            runs.push(run(side, &format!("{price}.5"), "3", start_ms, end_ms));
        }
    }
    for multiple in [1, 2, 3, 7] {
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), dec("0.5"), dec("5"));
        for (low, high) in [
            ("99", "104"),
            ("98.7", "99.2"),
            ("100.25", "113"),
            ("85", "95"),
        ] {
            let window = GroupingWindow {
                price_low: dec(low),
                price_high: dec(high),
                ..window()
            };
            let visible: Vec<_> = runs
                .iter()
                .filter(|run| {
                    let bucket = bucket_for_price(run.price_bucket, grouping);
                    bucket + grouping.bucket_width > window.price_low && bucket < window.price_high
                })
                .collect();
            assert_eq!(
                sweep_grouped_runs(&runs, [&coverage(0, None)], grouping, window),
                sweep_grouped_runs(visible, [&coverage(0, None)], grouping, window),
                "x{multiple} {low}..{high}"
            );
        }
    }
}

#[test]
fn adaptive_resolution_is_an_integer_base_multiple() {
    let grouping = EffectiveGrouping::resolve(
        DisplayGrouping::Adaptive { target_rows: 160 },
        dec("0.25"),
        dec("100"),
    );
    assert_eq!(grouping.multiple, 3);
    assert_eq!(grouping.bucket_width, dec("0.75"));

    let native = EffectiveGrouping::resolve(DisplayGrouping::Multiple(0), dec("0.25"), dec("100"));
    assert_eq!(native.multiple, 1);
    assert_eq!(native.bucket_width, dec("0.25"));
}

#[test]
fn sums_base_runs_and_emits_one_visual_transition() {
    let runs = [
        run(BookSide::Ask, "100", "4", 100, Some(500)),
        run(BookSide::Ask, "100", "1", 500, None),
        run(BookSide::Ask, "101", "6", 100, None),
    ];
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs(&runs, [&coverage(100, None)], grouping, window());

    assert_eq!(
        grouped.runs,
        [
            VisualLiquidityRun {
                generation: 7,
                side: BookSide::Ask,
                price_bucket: dec("100"),
                quantity: dec("10"),
                peak: dec("6"),
                start_ms: 100,
                end_ms: 500,
                since_ms: 100,
            },
            VisualLiquidityRun {
                generation: 7,
                side: BookSide::Ask,
                price_bucket: dec("100"),
                quantity: dec("7"),
                peak: dec("6"),
                start_ms: 500,
                end_ms: 1_000,
                since_ms: 100,
            }
        ]
    );
    assert_eq!(
        grouped.transitions,
        [LiquidityTransition {
            generation: 7,
            side: BookSide::Ask,
            price_bucket: dec("100"),
            timestamp_ms: 500,
            before: dec("10"),
            after: dec("7"),
        }]
    );
}

#[test]
fn a_new_peak_under_an_unchanged_sum_splits_the_run_without_a_transition() {
    let runs = [
        run(BookSide::Ask, "100", "4", 100, Some(500)),
        run(BookSide::Ask, "100", "1", 500, None),
        run(BookSide::Ask, "101", "2", 100, Some(500)),
        run(BookSide::Ask, "101", "5", 500, None),
    ];
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs(&runs, [&coverage(100, None)], grouping, window());

    let shape: Vec<_> = grouped
        .runs
        .iter()
        .map(|run| (run.quantity, run.peak, run.start_ms, run.end_ms))
        .collect();
    assert_eq!(
        shape,
        [
            (dec("6"), dec("4"), 100, 500),
            (dec("6"), dec("5"), 500, 1_000)
        ]
    );
    assert!(grouped.transitions.is_empty(), "the sum never changed");
}

#[test]
fn partially_visible_range_keeps_offscreen_base_quantity() {
    let runs = [
        run(BookSide::Bid, "100", "2", 100, None),
        run(BookSide::Bid, "101", "3", 100, None),
    ];
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("1"));
    let grouped = sweep_grouped_runs(
        &runs,
        [&coverage(100, None)],
        grouping,
        GroupingWindow {
            price_low: dec("100.75"),
            price_high: dec("101.25"),
            ..window()
        },
    );
    assert_eq!(grouped.runs.len(), 1);
    assert_eq!(grouped.runs[0].quantity, dec("5"));
}

#[test]
fn suppresses_window_and_coverage_end_removals() {
    let at_window_end = run(BookSide::Ask, "100", "4", 100, Some(1_000));
    let at_coverage_end = run(BookSide::Ask, "101", "5", 100, Some(800));
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs(
        [&at_window_end, &at_coverage_end],
        [&coverage(100, Some(800))],
        grouping,
        window(),
    );
    assert!(grouped.transitions.is_empty());
    assert_eq!(grouped.runs.len(), 2);
}

#[test]
fn visible_clipping_does_not_create_a_removal() {
    let older = run(BookSide::Bid, "100", "8", -500, None);
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs([&older], [&coverage(-500, None)], grouping, window());
    assert!(grouped.transitions.is_empty());
    assert_eq!(grouped.runs[0].start_ms, 0);
    assert_eq!(grouped.runs[0].quantity, dec("8"));
}

#[test]
fn a_run_that_left_the_view_is_not_a_transition() {
    let left = LiquidityRun {
        left_view: true,
        ..run(BookSide::Bid, "100", "4", 100, Some(500))
    };
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs([&left], [&coverage(100, None)], grouping, window());
    assert!(grouped.transitions.is_empty());
    assert_eq!(grouped.runs.len(), 1, "the band still ends where it did");
    assert_eq!(grouped.runs[0].end_ms, 500);
}

#[test]
fn a_range_reports_only_the_reduction_it_observed() {
    // One visual range, two base levels: 101 slides out of view while 100
    // really drops from eight to four.
    let runs = [
        LiquidityRun {
            left_view: true,
            ..run(BookSide::Bid, "101", "10", 100, Some(500))
        },
        run(BookSide::Bid, "100", "8", 100, Some(500)),
        run(BookSide::Bid, "100", "4", 500, None),
    ];
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("5"));
    let grouped = sweep_grouped_runs(&runs, [&coverage(100, None)], grouping, window());
    assert_eq!(
        grouped.transitions,
        [LiquidityTransition {
            generation: 7,
            side: BookSide::Bid,
            price_bucket: dec("100"),
            timestamp_ms: 500,
            before: dec("8"),
            after: dec("4"),
        }]
    );
    let quantities: Vec<_> = grouped.runs.iter().map(|run| run.quantity).collect();
    assert_eq!(quantities, [dec("18"), dec("4")]);
}

/// A range the window's start clips is dated by its own runs, not by the
/// window: one base bucket by its run's start, and a range of several by
/// the run of its largest bucket, also after a smaller one changes.
#[test]
fn a_clipped_range_is_dated_by_its_last_change() {
    let runs = [
        run(BookSide::Ask, "100", "4", 100, None),
        run(BookSide::Ask, "101", "6", 250, Some(700)),
        run(BookSide::Ask, "102", "2", 100, None),
        run(BookSide::Ask, "103", "9", 400, None),
    ];
    let clipping = GroupingWindow {
        start_ms: 400,
        ..window()
    };
    for (multiple, expected) in [
        (
            1,
            vec![
                ("100", 400, 100),
                ("101", 400, 250),
                ("102", 400, 100),
                ("103", 400, 400),
            ],
        ),
        (
            2,
            vec![("100", 400, 250), ("100", 700, 100), ("102", 400, 400)],
        ),
    ] {
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), Decimal::ONE, dec("5"));
        let mut dated: Vec<(Decimal, i64, i64)> =
            sweep_grouped_runs(&runs, [&coverage(100, None)], grouping, clipping)
                .runs
                .iter()
                .map(|run| (run.price_bucket, run.start_ms, run.since_ms))
                .collect();
        dated.sort_unstable();
        let expected: Vec<(Decimal, i64, i64)> = expected
            .into_iter()
            .map(|(price, start_ms, since_ms)| (dec(price), start_ms, since_ms))
            .collect();
        assert_eq!(dated, expected, "x{multiple}");
    }
}

/// A book that changes a few levels at each instant, some instants twice,
/// recorded as a history records it: `(runs ended, runs open)` after each
/// instant.
fn recorded_book() -> Vec<(i64, Vec<LiquidityRun>)> {
    let mut seed = 11_u64;
    let mut next = move |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let mut open: BTreeMap<(u8, i64), LiquidityRun> = BTreeMap::new();
    let mut ended = Vec::new();
    let mut recorded = Vec::new();
    // Instants from before the window's start; every third one twice.
    for step in 0..120_i64 {
        let at_ms = step / 3 * 2 * 25 + (step % 3).min(1) * 25 - 200;
        for _ in 0..6 {
            let side = u8::try_from(next(2)).unwrap();
            let price = 98 + i64::try_from(next(8)).unwrap();
            if let Some(mut run) = open.remove(&(side, price)) {
                run.end_ms = Some(at_ms);
                ended.push(run);
            }
            let quantity = next(5);
            if quantity > 0 {
                let side = if side == 0 {
                    BookSide::Bid
                } else {
                    BookSide::Ask
                };
                let level = run(side, &price.to_string(), &quantity.to_string(), at_ms, None);
                open.insert((side_key(side), price), level);
            }
        }
        let mut runs = ended.clone();
        runs.extend(open.values().cloned());
        recorded.push((at_ms, runs));
    }
    recorded
}

/// A sweep resumed at each new instant of a recorded book returns, beside
/// the runs the sweeps before it settled, exactly the runs one whole sweep
/// returns: at one and at two levels a range, from a window start some runs
/// began before, at instants a second change shares.
#[test]
fn a_resumed_sweep_returns_what_a_whole_sweep_returns() {
    for multiple in [1, 2] {
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), Decimal::ONE, dec("5"));
        let (mut settled, mut cut): (Vec<VisualLiquidityRun>, Option<SweepCut>) =
            (Vec::new(), None);
        for (at_ms, runs) in recorded_book()
            .into_iter()
            .filter(|(at_ms, _)| (1..1_000).contains(at_ms))
        {
            let window = GroupingWindow {
                open_run_end_ms: at_ms,
                ..window()
            };
            let whole = sweep_grouped_runs(&runs, [&coverage(0, None)], grouping, window).runs;
            let tail = runs.iter().filter(|run| {
                cut.as_ref()
                    .is_none_or(|cut| run.end_ms.is_none_or(|end_ms| end_ms >= cut.cut_ms))
            });
            let (fresh, next) = sweep_resumable(tail, grouping, window, cut.as_ref(), None);
            let mut resumed: Vec<VisualLiquidityRun> = settled
                .iter()
                .cloned()
                .chain(fresh.iter().cloned())
                .collect();
            resumed.sort_unstable_by(visual_run_order);
            assert_eq!(resumed, whole, "x{multiple} at {at_ms}");
            let next = next.expect("a cut");
            assert_eq!(
                next.cut_ms, at_ms,
                "x{multiple}: a sweep stops at the newest book"
            );
            settled.extend(fresh.into_iter().filter(|run| run.end_ms < next.cut_ms));
            cut = Some(next);
        }
        assert!(
            settled.len() > 50,
            "x{multiple}: the book settles runs to resume over"
        );
    }
}

/// A truncation starts the runs standing at its cutoff there. A sweep resumed
/// across it, dated from the cutoff, pairs a run's end with its start again:
/// the range's peak falls when its largest level leaves, and the runs equal
/// a whole sweep's but for dates before the cutoff, which read one scale.
/// So it does for a cutoff before the window's start and one exactly at it.
#[test]
fn a_sweep_resumed_across_a_truncation_returns_what_a_whole_sweep_returns() {
    for cutoff_ms in [-10, window().start_ms] {
        resumes_across_a_truncation(cutoff_ms);
    }
}

fn resumes_across_a_truncation(cutoff_ms: i64) {
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, dec("5"));
    let at = |open_run_end_ms| GroupingWindow {
        open_run_end_ms,
        ..window()
    };
    let wall = run(BookSide::Bid, "100", "5", -50, None);
    let beside = run(BookSide::Bid, "101", "3", 20, None);
    let (mut runs, cut) = sweep_resumable([&wall, &beside], grouping, at(200), None, None);
    runs.retain(|run| cut.as_ref().is_some_and(|cut| run.end_ms < cut.cut_ms));
    // Truncated at the cutoff, then the wall leaves.
    let wall = LiquidityRun {
        start_ms: cutoff_ms,
        end_ms: Some(300),
        ..wall
    };
    let (fresh, _) = sweep_resumable(
        [&wall, &beside],
        grouping,
        at(400),
        cut.as_ref(),
        Some(cutoff_ms),
    );
    runs.extend(fresh);
    let (whole, _) = sweep_resumable([&wall, &beside], grouping, at(400), None, Some(cutoff_ms));
    let dated = |runs: Vec<VisualLiquidityRun>| {
        let mut runs: Vec<_> = (runs.into_iter())
            .map(|run| VisualLiquidityRun {
                since_ms: run.since_ms.max(cutoff_ms),
                ..run
            })
            .collect();
        runs.sort_unstable_by(visual_run_order);
        runs
    };
    let runs = dated(runs);
    assert_eq!(runs, dated(whole), "cut at {cutoff_ms}");
    assert_eq!(
        runs.last().map(|run| (run.start_ms, run.peak)),
        Some((300, dec("3"))),
        "cut at {cutoff_ms}: the wall's end takes its size off the range"
    );
}
