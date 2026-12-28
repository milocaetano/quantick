use quantick_engine::test_support::dec;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::ControlFlow;

use quantick_engine::{Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSide, BookSnapshot};
use rust_decimal::Decimal;

use super::*;
use crate::capture::CaptureConfig;
use crate::history::LiquidityHistory;
use crate::history::fixtures::btc_depth_updates;
use crate::interaction::LiquidityEvidence;

#[path = "flow_read_reference_tests.rs"]
mod flow_read_reference_tests;

thread_local! {
    /// Walks over the history's runs or prints a reductions read took.
    pub(super) static WALKS: Cell<usize> = const { Cell::new(0) };
    /// Prints compared with a reduction to label it.
    pub(super) static COMPARED: Cell<usize> = const { Cell::new(0) };
}

fn level(price: &str, quantity: &str) -> BookLevel {
    BookLevel::new(dec(price), dec(quantity)).unwrap()
}

fn config() -> CaptureConfig {
    CaptureConfig {
        price_grouping: Decimal::ONE,
        liquidity_correlation_ms: 10,
        ..CaptureConfig::default()
    }
}

fn print(agg_id: u64, timestamp_ms: i64, price: &str, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: dec(price),
        quantity: dec("2"),
        side,
    }
}

/// Bid 100 falls 3 -> 1 at 200 under a sell print there; ask 101 falls 4 -> 1
/// at 300 with the nearest buy print 50 ms away; bid 99 grows at 400. Two
/// prints share 250.
fn history(config: CaptureConfig) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config);
    let snapshot = BookSnapshot::new(
        10,
        vec![level("99", "2"), level("100", "3")],
        vec![level("101", "4"), level("102", "5")],
        BookCoverage::Full,
    );
    history.install_snapshot(100, 1, snapshot).unwrap();
    history.record_aggression(&print(1, 150, "101", Side::Buy));
    history.record_aggression(&print(2, 200, "100", Side::Sell));
    let delta = BookDelta::new(11, 11, vec![level("100", "1")], vec![]);
    history.apply_delta(200, &delta).unwrap();
    history.record_aggression(&print(3, 250, "101", Side::Buy));
    history.record_aggression(&print(4, 250, "99", Side::Sell));
    let delta = BookDelta::new(12, 12, vec![], vec![level("101", "1")]);
    history.apply_delta(300, &delta).unwrap();
    history.record_aggression(&print(5, 350, "101", Side::Buy));
    let delta = BookDelta::new(13, 13, vec![level("99", "8")], vec![]);
    history.apply_delta(400, &delta).unwrap();
    history
}

fn window(from_ms: i64, until_ms: i64, max_items: usize) -> FlowWindow {
    FlowWindow {
        from_ms,
        until_ms,
        max_items,
        skip: 0,
    }
}

fn read<T: Clone>(each: impl FnOnce(&mut Visit<'_, T>) -> FlowReadEnd) -> (Vec<T>, FlowReadEnd) {
    let mut seen = Vec::new();
    let end = each(&mut |item: &T| {
        seen.push(item.clone());
        ControlFlow::Continue(())
    });
    (seen, end)
}

/// Every item of `[from_ms, until_ms)`, page by page at `max_items`; no
/// page visits more.
fn paged<T: Clone>(
    from_ms: i64,
    until_ms: i64,
    max_items: usize,
    each: impl Fn(FlowWindow, &mut Visit<'_, T>) -> FlowReadEnd,
) -> (Vec<T>, usize) {
    let (mut all, mut pages, mut cursor) = (Vec::new(), 0, (from_ms, 0));
    loop {
        pages += 1;
        let page = FlowWindow {
            skip: cursor.1,
            ..window(cursor.0, until_ms, max_items)
        };
        let (seen, end) = read(|visit| each(page, visit));
        assert!(seen.len() <= max_items, "a page visits at most its cap");
        all.extend(seen);
        match end {
            FlowReadEnd::Truncated {
                resume_from_ms,
                skip,
            } => {
                let next = (resume_from_ms, skip);
                assert!(next > cursor, "a page must make progress");
                cursor = next;
            }
            FlowReadEnd::Complete => return (all, pages),
            other => panic!("unexpected end {other:?}"),
        }
    }
}

#[test]
fn window_intersection_is_exact() {
    let history = history(config());
    let (prints, end) = read(|visit| history.prints(window(150, 250, 64), visit));
    assert_eq!(end, FlowReadEnd::Complete);
    let ids: Vec<_> = prints.iter().map(|print| print.agg_id).collect();
    assert_eq!(ids, [1, 2], "prints: from inclusive, until exclusive");

    let (runs, end) = read(|visit| history.resting(window(200, 300, 64), visit));
    assert_eq!(end, FlowReadEnd::Complete);
    let mut expected: Vec<_> = history
        .runs()
        .filter(|run| run.start_ms < 300 && run.end_ms.unwrap_or(400) > 200)
        .cloned()
        .collect();
    expected.sort_by_key(|run| (run.end_ms.unwrap_or(400).min(300), run.start_ms));
    assert_eq!(runs.len(), expected.len(), "runs: {runs:?}");
    for run in &expected {
        assert!(runs.contains(run), "missing run {run:?}");
    }
    assert!(
        runs.iter().all(|run| run.end_ms != Some(200)),
        "a run ending at the window start does not intersect it"
    );

    let (steps, _) = read(|visit| history.bbo_steps(window(250, 300, 64), visit));
    let starts: Vec<_> = steps.iter().map(|step| step.start_ms).collect();
    assert_eq!(starts, [100], "only the step in force at 250");
}

#[test]
fn truncation_resumes_without_duplicate_or_miss() {
    let history = history(config());
    let (whole_prints, _) = read(|visit| history.prints(window(100, 1_000, 64), visit));
    let (whole_runs, _) = read(|visit| history.resting(window(100, 1_000, 64), visit));
    let (whole_steps, _) = read(|visit| history.bbo_steps(window(100, 1_000, 64), visit));
    for max_items in 1..=3 {
        let (prints, pages) = paged(100, 1_000, max_items, |w, v| history.prints(w, v));
        assert_eq!(prints, whole_prints, "prints at {max_items} a page");
        assert!(pages > 1, "prints at {max_items} a page were cut");
        let (runs, pages) = paged(100, 1_000, max_items, |w, v| history.resting(w, v));
        assert_eq!(runs, whole_runs, "runs at {max_items} a page");
        assert!(pages > 1, "runs at {max_items} a page were cut");
        let (steps, _) = paged(100, 1_000, max_items, |w, v| history.bbo_steps(w, v));
        assert_eq!(steps, whole_steps, "bbo steps at {max_items} a page");
    }
}

#[test]
fn a_page_cut_inside_one_instant_keeps_its_cap() {
    let history = history(config());
    let (first, end) = read(|visit| history.prints(window(100, 1_000, 3), visit));
    let ids: Vec<_> = first.iter().map(|print| print.agg_id).collect();
    assert_eq!(
        ids,
        [1, 2, 3],
        "prints: the instant 250 is split at the cap"
    );
    assert_eq!(
        end,
        FlowReadEnd::Truncated {
            resume_from_ms: 250,
            skip: 1
        }
    );

    // From 300 on, one closed run and all four open runs end at 400.
    let (runs, end) = read(|visit| history.resting(window(300, 1_000, 2), visit));
    assert_eq!(
        runs.len(),
        2,
        "open runs sharing one end stay within the cap"
    );
    assert_eq!(
        end,
        FlowReadEnd::Truncated {
            resume_from_ms: 399,
            skip: 2
        }
    );
    let (whole, _) = read(|visit| history.resting(window(300, 1_000, 64), visit));
    assert_eq!(whole.len(), 5);
    let (all, pages) = paged(300, 1_000, 2, |w, v| history.resting(w, v));
    assert_eq!((all, pages), (whole, 3));
}

#[test]
fn a_page_pulls_only_what_it_visits() {
    let history = history(config());
    let kept = resting_items(&history, 100, 1_000).count();
    let mut pulled = 0;
    let items = resting_items(&history, 100, 1_000).inspect(|_| pulled += 1);
    let page_window = FlowWindow {
        skip: 1,
        ..window(100, 1_000, 2)
    };
    let paged = page(items, page_window, &mut |_| ControlFlow::Continue(()));
    assert!(matches!(paged, Paged::Cut { .. }));
    assert_eq!(
        (pulled, kept),
        (4, 7),
        "one skipped, two visited, one to see the cut"
    );
}

/// However long the window and the history after it, a page walks the runs
/// once and the prints once, and labels each reduction from the prints within
/// the correlation window alone.
#[test]
fn a_reductions_page_walks_the_history_once() {
    let mut history = LiquidityHistory::new(config());
    let (bids, asks) = (vec![level("100", "9")], vec![level("101", "9")]);
    let snapshot = BookSnapshot::new(10, bids, asks, BookCoverage::Full);
    history.install_snapshot(-1_000, 1, snapshot).unwrap();
    // A fall every 200 ms, one print 5 ms before each.
    for step in 1..=2_010_i64 {
        let at_ms = step * 100 - 1_000;
        let id = 10 + step as u64;
        history.record_aggression(&print(id, at_ms - 5, "100", Side::Sell));
        let quantity = if step % 2 == 0 { "1" } else { "9" };
        let delta = BookDelta::new(id, id, vec![level("100", quantity)], vec![]);
        history.apply_delta(at_ms, &delta).unwrap();
    }
    let rows = [
        ("a bar long past", window(1_000, 61_000, 4_096), 300),
        ("the whole history", window(1_000, 200_001, 4_096), 996),
        (
            "a small page of a long window",
            window(1_000, 200_001, 3),
            3,
        ),
        (
            "an open window from before the epoch",
            window(-500, i64::MAX, 4_096),
            1_003,
        ),
    ];
    for (row, window, reductions) in rows {
        WALKS.set(0);
        COMPARED.set(0);
        let (events, _) = read(|visit| history.reductions(window, 1, visit));
        assert_eq!(events.len(), reductions, "{row}");
        assert_eq!(WALKS.get(), 2, "{row}: walks");
        // A cut page labels the one reduction that shows the cut too.
        assert!(COMPARED.get() <= reductions + 1, "{row}: prints compared");
    }
}

/// The display knobs live in the view's settings, which the history reads
/// only through `CaptureSettings::capture`: none reaches a read here.
#[test]
fn reductions_carry_evidence_whatever_the_display_hides() {
    let history = history(config());
    let (events, end) = read(|visit| history.reductions(window(100, 1_000, 64), 1, visit));
    assert_eq!(end, FlowReadEnd::Complete);
    let facts: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event.timestamp_ms,
                event.price_bucket,
                event.removed,
                event.evidence,
            )
        })
        .collect();
    assert_eq!(
        facts,
        [
            (
                200,
                dec("100"),
                dec("2"),
                LiquidityEvidence::AggressionAligned
            ),
            (300, dec("101"), dec("3"), LiquidityEvidence::DepthOnly),
        ]
    );

    let (paged_events, _) = paged(100, 1_000, 1, |w, v| history.reductions(w, 1, v));
    assert_eq!(paged_events, events, "a page does not change a label");
}

#[test]
fn a_read_before_retention_reports_the_clip() {
    let retained = CaptureConfig {
        retention_ms: 1_000,
        ..config()
    };
    let mut history = history(retained);
    let delta = BookDelta::new(14, 14, vec![level("99", "1")], vec![]);
    history.apply_delta(2_000, &delta).unwrap();
    let floor = history.meta().retained_from_ms;
    assert_eq!(floor, Some(1_000));

    let (_, end) = read(|visit| history.resting(window(0, 3_000, 64), visit));
    assert_eq!(
        end,
        FlowReadEnd::ClippedByRetention {
            retained_from_ms: 1_000
        }
    );
    let (_, end) = read(|visit| history.resting(window(1_000, 3_000, 64), visit));
    assert_eq!(end, FlowReadEnd::Complete);
    let (runs, end) = read(|visit| history.resting(window(0, 500, 64), visit));
    assert!(runs.is_empty());
    assert_eq!(
        end,
        FlowReadEnd::ClippedByRetention {
            retained_from_ms: 1_000
        },
        "a wholly evicted window is clipped, never complete"
    );
}

/// Bid 100 falls 3 -> 1 at `bid_at` and ask 101 falls 4 -> 2 at `ask_at`,
/// after `prints` are recorded.
fn two_reductions(
    config: CaptureConfig,
    bid_at: i64,
    ask_at: i64,
    prints: &[Trade],
) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config);
    let snapshot = BookSnapshot::new(
        10,
        vec![level("100", "3")],
        vec![level("101", "4")],
        BookCoverage::Full,
    );
    history.install_snapshot(100, 1, snapshot).unwrap();
    for trade in prints {
        history.record_aggression(trade);
    }
    let delta = BookDelta::new(11, 11, vec![level("100", "1")], vec![]);
    history.apply_delta(bid_at, &delta).unwrap();
    let delta = BookDelta::new(12, 12, vec![], vec![level("101", "2")]);
    history.apply_delta(ask_at, &delta).unwrap();
    history
}

/// A 1_000 ms retention evicts the depth before the reduction at 1_000.
fn evicted_depth_at_floor() -> LiquidityHistory {
    let retained = CaptureConfig {
        retention_ms: 1_000,
        ..config()
    };
    two_reductions(retained, 1_000, 2_000, &[])
}

/// A one-print cap evicts the print at 199, so the floor is 200 while the
/// book before the reduction there is kept.
fn evicted_print_at_floor() -> LiquidityHistory {
    let capped = CaptureConfig {
        max_aggressions: 1,
        ..config()
    };
    let prints = [
        print(1, 199, "100", Side::Sell),
        print(2, 300, "100", Side::Sell),
    ];
    two_reductions(capped, 200, 400, &prints)
}

#[test]
fn a_reduction_at_the_floor_is_read_when_its_earlier_depth_is_kept() {
    let rows = [
        (
            "depth before the floor evicted",
            evicted_depth_at_floor(),
            1_000,
            vec![2_000],
            FlowReadEnd::ClippedByRetention {
                retained_from_ms: 1_001,
            },
        ),
        (
            "only prints evicted",
            evicted_print_at_floor(),
            200,
            vec![200, 400],
            FlowReadEnd::Complete,
        ),
    ];
    for (row, history, floor, expected, expected_end) in rows {
        assert_eq!(history.meta().retained_from_ms, Some(floor), "{row}");
        let (events, end) = read(|visit| history.reductions(window(floor, 3_000, 64), 1, visit));
        let at: Vec<_> = events.iter().map(|event| event.timestamp_ms).collect();
        assert_eq!((at, end), (expected, expected_end), "{row}");
    }
}

#[test]
fn identical_histories_read_identically() {
    let (a, b) = (history(config()), history(config()));
    let whole = window(100, 1_000, 64);
    assert_eq!(a.meta(), b.meta());
    assert_eq!(read(|v| a.resting(whole, v)), read(|v| b.resting(whole, v)));
    assert_eq!(read(|v| a.prints(whole, v)), read(|v| b.prints(whole, v)));
    assert_eq!(
        read(|v| a.bbo_steps(whole, v)),
        read(|v| b.bbo_steps(whole, v))
    );
    assert_eq!(
        read(|v| a.reductions(whole, 2, v)),
        read(|v| b.reductions(whole, 2, v))
    );
    assert_eq!(read(|v| a.gaps(whole, v)), read(|v| b.gaps(whole, v)));
}

#[test]
fn a_visitor_stops_the_read() {
    let history = history(config());
    let mut seen = 0;
    let end = history.prints(window(100, 1_000, 64), &mut |_| {
        seen += 1;
        ControlFlow::Break(())
    });
    assert_eq!((seen, end), (1, FlowReadEnd::Stopped));
}

#[test]
fn a_gap_is_read_as_its_own_interval() {
    let mut history = history(config());
    history.mark_gap(500, "test_gap").unwrap();
    let (gaps, end) = read(|visit| history.gaps(window(450, 1_000, 64), visit));
    assert_eq!(end, FlowReadEnd::Complete);
    assert_eq!(gaps.len(), 1);
    assert_eq!((gaps[0].start_ms, gaps[0].end_ms), (500, None));
    let (gaps, _) = read(|visit| history.gaps(window(0, 500, 64), visit));
    assert!(
        gaps.is_empty(),
        "a gap starting at until is outside the window"
    );
}

#[test]
fn a_resumed_read_clipped_by_retention_skips_nothing_at_the_floor() {
    let capped = CaptureConfig {
        max_aggressions: 5,
        ..config()
    };
    let mut history = history(capped);
    let (_, end) = read(|visit| history.prints(window(100, 1_000, 3), visit));
    let FlowReadEnd::Truncated {
        resume_from_ms,
        skip,
    } = end
    else {
        panic!("the first page is cut, got {end:?}");
    };
    assert_eq!((resume_from_ms, skip), (250, 1));

    // Four new prints evict every print through 250, the cursor's instant.
    for agg_id in 6..=9 {
        history.record_aggression(&print(agg_id, 450, "101", Side::Buy));
    }
    assert_eq!(history.meta().retained_from_ms, Some(251));
    let resumed = FlowWindow {
        skip,
        ..window(resume_from_ms, 1_000, 64)
    };
    let (prints, end) = read(|visit| history.prints(resumed, visit));
    let ids: Vec<_> = prints.iter().map(|print| print.agg_id).collect();
    assert_eq!(
        ids,
        [5, 6, 7, 8, 9],
        "the skip counted the evicted instant, not the floor's"
    );
    assert_eq!(
        end,
        FlowReadEnd::ClippedByRetention {
            retained_from_ms: 251
        }
    );
}

#[test]
fn a_page_cut_inside_a_reduction_instant_resumes_it() {
    let history = two_reductions(config(), 300, 300, &[]);
    let (whole, _) = read(|visit| history.reductions(window(100, 1_000, 64), 1, visit));
    assert_eq!(whole.len(), 2, "both reductions share 300: {whole:?}");
    let (first, end) = read(|visit| history.reductions(window(100, 1_000, 1), 1, visit));
    assert_eq!(first.len(), 1);
    assert_eq!(
        end,
        FlowReadEnd::Truncated {
            resume_from_ms: 300,
            skip: 1
        }
    );
    let (all, pages) = paged(100, 1_000, 1, |w, v| history.reductions(w, 1, v));
    assert_eq!((all, pages), (whole, 2));
}

#[test]
fn a_page_cut_inside_a_gap_instant_resumes_it() {
    // Two gaps opened and closed at 500 share their end.
    let mut history = history(config());
    for (sequence, generation) in [(20, 2), (30, 3)] {
        history.mark_gap(500, "test_gap").unwrap();
        let snapshot = BookSnapshot::new(
            sequence,
            vec![level("100", "3")],
            vec![level("101", "4")],
            BookCoverage::Full,
        );
        history.install_snapshot(500, generation, snapshot).unwrap();
    }
    let (whole, _) = read(|visit| history.gaps(window(450, 1_000, 64), visit));
    assert_eq!(whole.len(), 2, "both gaps end at 500: {whole:?}");
    let (first, end) = read(|visit| history.gaps(window(450, 1_000, 1), visit));
    assert_eq!(first.len(), 1);
    assert_eq!(
        end,
        FlowReadEnd::Truncated {
            resume_from_ms: 499,
            skip: 1
        }
    );
    let (all, pages) = paged(450, 1_000, 1, |w, v| history.gaps(w, v));
    assert_eq!((all, pages), (whole, 2));
}

/// Bids 100 (100 lots) and 101 (10 lots), then: 100 -> 95 at 200 and 95 -> 92
/// at 300, up to 108 at 400, all inside the 10% band; cut to 50 at 500; bid
/// 101 10 -> 9 at 600, exactly the band; and two updates at 700, 50 -> 40 -> 45.
fn churning_bid() -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config());
    let snapshot = BookSnapshot::new(
        10,
        vec![level("100", "100"), level("101", "10")],
        vec![level("110", "5")],
        BookCoverage::Full,
    );
    history.install_snapshot(100, 1, snapshot).unwrap();
    let steps = [
        (200, "100", "95"),
        (300, "100", "92"),
        (400, "100", "108"),
        (500, "100", "50"),
        (600, "101", "9"),
        (700, "100", "40"),
        (700, "100", "45"),
    ];
    for (id, (at_ms, price, quantity)) in (11..).zip(steps) {
        let delta = BookDelta::new(id, id, vec![level(price, quantity)], vec![]);
        history.apply_delta(at_ms, &delta).unwrap();
    }
    history
}

#[test]
fn reductions_are_cut_where_the_total_leaves_the_precision_band() {
    let history = churning_bid();
    let rows = [
        (
            "one base bucket",
            1,
            vec![(500, "100", "100", "50"), (700, "100", "50", "45")],
        ),
        (
            "two base buckets a range",
            2,
            vec![(500, "100", "110", "60"), (700, "100", "60", "55")],
        ),
    ];
    for (row, multiple, expected) in rows {
        let (events, end) =
            read(|visit| history.reductions(window(100, 1_000, 64), multiple, visit));
        assert_eq!(end, FlowReadEnd::Complete, "{row}");
        let facts: Vec<_> = events
            .iter()
            .map(|event| {
                (
                    event.timestamp_ms,
                    event.price_bucket,
                    event.before,
                    event.after,
                    event.removed,
                )
            })
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(at_ms, bucket, before, after)| {
                (
                    at_ms,
                    dec(bucket),
                    dec(before),
                    dec(after),
                    dec(before) - dec(after),
                )
            })
            .collect();
        assert_eq!(facts, expected, "{row}");
    }
}

/// A level that shrinks 5% at a time is reported each time it adds up to more
/// than 10% below the size its run opened with, and the reports chain: nothing
/// between the first size and the last reported one is lost.
#[test]
fn a_slow_decline_is_read_once_it_adds_up_past_the_band() {
    let mut history = LiquidityHistory::new(config());
    let (bids, asks) = (vec![level("100", "1000")], vec![level("102", "10")]);
    let snapshot = BookSnapshot::new(10, bids, asks, BookCoverage::Full);
    history.install_snapshot(100, 1, snapshot).unwrap();
    let steps = [
        (200, "950"),
        (300, "902"),
        (400, "857"),
        (500, "814"),
        (600, "773"),
        (700, "734"),
        (800, "697"),
    ];
    for (id, (at_ms, quantity)) in (11..).zip(steps) {
        let delta = BookDelta::new(id, id, vec![level("100", quantity)], vec![]);
        history.apply_delta(at_ms, &delta).unwrap();
    }
    let (events, _) = paged(100, 10_000, MAX_FLOW_ITEMS, |w, v| {
        history.reductions(w, 1, v)
    });
    let expected = [(400, "1000", "857"), (700, "857", "734")];
    let expected: Vec<_> = expected
        .map(|(at_ms, before, after)| (at_ms, 0, dec("100"), dec(before), dec(after)))
        .into();
    assert_eq!(reduction_facts(&events), expected);
}

/// Every fall past the precision band the full-depth fixture's updates make,
/// from the quantity last reported for the level, and the largest gap seen
/// between that quantity and the book, as a fraction of the larger.
fn shadow_reductions(
    snapshot: &BookSnapshot,
    updates: &[(i64, BookDelta)],
) -> (Vec<Fact>, Decimal) {
    let mut reported: BTreeMap<(u8, Decimal), Decimal> = BTreeMap::new();
    for (side, levels) in [(0, snapshot.bids()), (1, snapshot.asks())] {
        for level in levels {
            reported.insert((side, level.price()), level.quantity());
        }
    }
    let (mut falls, mut widest) = (Vec::new(), Decimal::ZERO);
    for (at_ms, delta) in updates {
        for (side, levels) in [(0, delta.bids()), (1, delta.asks())] {
            for level in levels {
                let before = reported
                    .get(&(side, level.price()))
                    .copied()
                    .unwrap_or_default();
                let after = level.quantity();
                let larger = before.max(after);
                let moved = (before - after).abs();
                if moved * Decimal::TEN <= larger {
                    if !larger.is_zero() {
                        widest = widest.max(moved / larger);
                    }
                    continue;
                }
                if after < before {
                    falls.push((*at_ms, side, level.price(), before, after));
                }
                if after.is_zero() {
                    reported.remove(&(side, level.price()));
                } else {
                    reported.insert((side, level.price()), after);
                }
            }
        }
    }
    falls.sort();
    (falls, widest)
}

/// A reduction as (instant, side, bucket, before, after).
type Fact = (i64, u8, Decimal, Decimal, Decimal);

fn reduction_facts(events: &[LiquidityEvent]) -> Vec<Fact> {
    let mut facts: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event.timestamp_ms,
                side_key(event.side),
                event.price_bucket,
                event.before,
                event.after,
            )
        })
        .collect();
    facts.sort();
    facts
}

#[test]
fn every_fall_past_the_band_of_the_full_depth_fixture_is_read() {
    let (snapshot, updates) = btc_depth_updates(2_000);
    let mut history = LiquidityHistory::new(config());
    history
        .install_snapshot(1_000, 1, snapshot.clone())
        .unwrap();
    for (at_ms, delta) in &updates {
        history.apply_delta(*at_ms, delta).unwrap();
    }
    let (expected, widest) = shadow_reductions(&snapshot, &updates);
    let (events, _) = paged(1_000, 10_000, MAX_FLOW_ITEMS, |w, v| {
        history.reductions(w, 1, v)
    });
    assert_eq!(reduction_facts(&events), expected);
    let precision = history.meta().depth_precision;
    assert_eq!(precision, dec("0.1"));
    assert!(
        widest > Decimal::ZERO,
        "the fixture must hold moves the band absorbs"
    );
}

#[test]
fn a_capped_history_reports_its_reduction_floor_and_reads_all_after_it() {
    let capped = CaptureConfig {
        max_history_runs: 300,
        ..config()
    };
    let (snapshot, updates) = btc_depth_updates(1_000);
    let mut history = LiquidityHistory::new(capped);
    history
        .install_snapshot(1_000, 1, snapshot.clone())
        .unwrap();
    for (at_ms, delta) in &updates {
        history.apply_delta(*at_ms, delta).unwrap();
    }
    let (events, end) = read(|visit| history.reductions(window(1_000, 10_000, 4096), 1, visit));
    let FlowReadEnd::ClippedByRetention { retained_from_ms } = end else {
        panic!("the capped history must report its clip, got {end:?}");
    };
    assert!(retained_from_ms > 1_001, "the cap evicted early depth");
    let meta = history.meta();
    assert_eq!(
        meta.reductions_from_ms,
        Some(retained_from_ms),
        "the meta names the floor the read clipped at"
    );
    assert!(
        meta.reductions_from_ms > meta.retained_from_ms,
        "a reduction at the floor lost the depth before it"
    );
    let (expected, _) = shadow_reductions(&snapshot, &updates);
    let expected: Vec<_> = expected
        .into_iter()
        .filter(|(at_ms, ..)| *at_ms >= retained_from_ms)
        .collect();
    assert_eq!(reduction_facts(&events), expected);
}

/// `history` resynced at 600 onto a new image of `bids` and asks 101 at 1
/// and 102 at 5, then `delta_bids` at 700; and its reductions over
/// `[100, 1_000)` with how the read ended, ordered as [`reduction_facts`].
fn resynced(
    mut history: LiquidityHistory,
    bids: Vec<BookLevel>,
    delta_bids: Vec<BookLevel>,
) -> (LiquidityHistory, Vec<Fact>, FlowReadEnd) {
    let asks = vec![level("101", "1"), level("102", "5")];
    let snapshot = BookSnapshot::new(20, bids, asks, BookCoverage::Full);
    history.install_snapshot(600, 2, snapshot).unwrap();
    let delta = BookDelta::new(21, 21, delta_bids, vec![]);
    history.apply_delta(700, &delta).unwrap();
    let (events, end) = read(|visit| history.reductions(window(100, 1_000, 64), 1, visit));
    (history, reduction_facts(&events), end)
}

#[test]
fn a_gap_then_a_new_snapshot_reads_no_reduction_across_them() {
    let mut history = history(config());
    history.mark_gap(500, "test_gap").unwrap();
    // Bid 99 stood at 8 before the gap and the new image shows it at 5: a
    // read comparing the image with the book before the gap would see it
    // fall. Neither the gap nor the image is a reduction.
    let (_, facts, end) = resynced(
        history,
        vec![level("99", "5"), level("100", "6")],
        vec![level("100", "2")],
    );
    assert_eq!(end, FlowReadEnd::Complete);
    let bid = side_key(BookSide::Bid);
    let ask = side_key(BookSide::Ask);
    assert_eq!(
        facts,
        [
            (200, bid, dec("100"), dec("3"), dec("1")),
            (300, ask, dec("101"), dec("4"), dec("1")),
            (700, bid, dec("100"), dec("6"), dec("2")),
        ]
    );
}

#[test]
fn a_grouping_reset_reads_only_the_new_buckets() {
    let mut history = history(config());
    history.reset_price_grouping(dec("2")).unwrap();
    let (history, facts, end) = resynced(
        history,
        vec![level("99", "8"), level("100", "6")],
        vec![level("99", "7"), level("100", "2")],
    );
    assert_eq!(
        end,
        FlowReadEnd::ClippedByRetention {
            retained_from_ms: 600
        },
        "the reset dropped everything before the new snapshot"
    );
    assert_eq!(history.meta().base_grouping, dec("2"));
    let bid = side_key(BookSide::Bid);
    assert_eq!(
        facts,
        [
            (700, bid, dec("98"), dec("8"), dec("7")),
            (700, bid, dec("100"), dec("6"), dec("2")),
        ]
    );
}

#[test]
fn the_meta_names_where_the_book_began_and_the_correlation_window() {
    let mut history = LiquidityHistory::new(CaptureConfig {
        retention_ms: 1_000,
        ..config()
    });
    assert_eq!(history.meta().book_recorded_from_ms, None);
    history.record_aggression(&print(1, 50, "100", Side::Sell));
    let snapshot = BookSnapshot::new(10, vec![level("100", "3")], vec![], BookCoverage::Full);
    history.install_snapshot(100, 1, snapshot).unwrap();
    let meta = history.meta();
    assert_eq!(meta.correlation_ms, 10);
    assert_eq!(
        meta.book_recorded_from_ms,
        Some(100),
        "prints are not a book"
    );
    assert_eq!(meta.retained_from_ms, Some(50));

    let delta = BookDelta::new(11, 11, vec![level("100", "1")], vec![]);
    history.apply_delta(5_000, &delta).unwrap();
    let meta = history.meta();
    assert_eq!(meta.retained_from_ms, Some(4_000));
    assert_eq!(
        meta.book_recorded_from_ms,
        Some(100),
        "kept past the eviction, so evicted is told from unrecorded"
    );
}

#[test]
fn the_flow_read_floor_begins_at_the_earliest_stream_whichever_arrived_first() {
    let mut history = LiquidityHistory::new(config());
    history.record_aggression(&print(1, 150, "100", Side::Sell));
    let snapshot = BookSnapshot::new(10, vec![level("100", "3")], vec![], BookCoverage::Full);
    history.install_snapshot(100, 1, snapshot).unwrap();
    assert_eq!(history.meta().retained_from_ms, Some(100));
    assert_eq!(
        history.recorded_from_ms(),
        Some(150),
        "the painter keeps the first arrival"
    );
}

#[test]
fn a_late_print_older_than_the_first_event_keeps_the_drawn_floor() {
    let mut history = LiquidityHistory::new(config());
    let snapshot = BookSnapshot::new(10, vec![level("100", "3")], vec![], BookCoverage::Full);
    history.install_snapshot(100, 1, snapshot).unwrap();
    history.record_aggression(&print(1, 40, "100", Side::Sell));
    assert_eq!(
        history.recorded_from_ms(),
        Some(100),
        "the painter's floor is the first arrival"
    );
    assert_eq!(history.earliest_recorded_ms(), Some(40));
    assert_eq!(history.meta().retained_from_ms, Some(40));
}

#[test]
fn print_gaps_are_read_by_window_and_stopped_prints_leave_the_book_clock() {
    let mut history = history(config());
    assert_eq!(history.meta().complete_through_ms, Some(350));
    history.stop_print_recording(360, crate::history::PRINTS_OFF);
    assert_eq!(
        history.meta().complete_through_ms,
        Some(400),
        "no print can arrive while recording is stopped"
    );
    history.resume_print_recording(450);
    assert_eq!(
        history.meta().complete_through_ms,
        Some(400),
        "the tape is known through the gap, the book through 400"
    );
    history.stop_print_recording(500, crate::history::PRINTS_OFF);

    let span = |gap: &PrintGap| (gap.start_ms, gap.end_ms);
    let (gaps, end) = read(|visit| history.print_gaps(window(100, 1_000, 10), visit));
    assert_eq!(end, FlowReadEnd::Complete);
    assert_eq!(
        gaps.iter().map(span).collect::<Vec<_>>(),
        [(351, Some(450)), (450, None)]
    );
    let (gaps, end) = read(|visit| history.print_gaps(window(100, 1_000, 1), visit));
    assert_eq!(
        gaps.iter().map(span).collect::<Vec<_>>(),
        [(351, Some(450))]
    );
    let FlowReadEnd::Truncated {
        resume_from_ms,
        skip,
    } = end
    else {
        panic!("one item per page, got {end:?}");
    };
    let (rest, _) = read(|visit| {
        history.print_gaps(
            FlowWindow {
                from_ms: resume_from_ms,
                until_ms: 1_000,
                max_items: 1,
                skip,
            },
            visit,
        )
    });
    assert_eq!(rest.iter().map(span).collect::<Vec<_>>(), [(450, None)]);
    let (none, _) = read(|visit| history.print_gaps(window(300, 351, 10), visit));
    assert!(none.is_empty(), "the first gap begins at the window's end");
}
