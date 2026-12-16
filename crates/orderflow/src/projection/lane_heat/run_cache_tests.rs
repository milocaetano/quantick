use super::*;
use crate::config::{DisplayGrouping, HeatmapConfig};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::new(price, 2), Decimal::from(quantity)).unwrap()
}

/// Four levels a side, one capture bucket each; quantities that repeat,
/// so some changes leave a visual range's total where it was.
fn book(step: i64) -> (Vec<BookLevel>, Vec<BookLevel>) {
    let quantity = |seed: i64| (seed * 7 + step * 3) % 5;
    (
        (0..4)
            .map(|row| level(9_995 - row * 10, quantity(row)))
            .collect(),
        (0..4)
            .map(|row| level(10_005 + row * 10, quantity(row + 9)))
            .collect(),
    )
}

/// Follow one stream with one cache: churn, a gap, a new snapshot, a
/// regroup that clears the history, a window stepping back, a live edge
/// behind the book, two price windows read alternately. Every pass draws
/// what one sweep over the history draws. Returns the refolds.
fn follow(multiple: u32, max_history_runs: Option<usize>) -> (usize, usize) {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        price_grouping: Decimal::new(1, 1),
        retention_ms: 1_500,
        max_history_runs: max_history_runs.unwrap_or(500_000),
        ..HeatmapConfig::default()
    });
    let (bids, asks) = book(0);
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(0, bids, asks, BookCoverage::Full),
        )
        .unwrap();
    let grouping = EffectiveGrouping::resolve(
        DisplayGrouping::Multiple(multiple),
        Decimal::new(1, 1),
        Decimal::ZERO,
    );
    let mut cache = LaneRuns::default();
    let (mut passes, mut drawn) = (0, 0);
    let mut id = 0;
    for step in 1_i64..400 {
        let time = 1_000 + step * 13;
        let (bids, asks) = book(step);
        id += 1;
        let snapshot = || BookSnapshot::new(id, bids.clone(), asks.clone(), BookCoverage::Full);
        match step {
            120 => {
                history.mark_gap(time, "transport_closed").unwrap();
            }
            121 => {
                history.install_snapshot(time, 2, snapshot()).unwrap();
            }
            262 => {
                history.reset_price_grouping(Decimal::new(1, 1)).unwrap();
                history.install_snapshot(time, 3, snapshot()).unwrap();
            }
            _ => {
                history
                    .apply_delta(time, &BookDelta::new(id, id, bids, asks))
                    .unwrap();
            }
        }
        // Some changes share their instant with the pass before them.
        let rounds = if step % 7 == 3 && step != 120 { 2 } else { 1 };
        for round in 0..rounds {
            if round == 1 {
                id += 1;
                let (bids, asks) = book(step + 2);
                history
                    .apply_delta(time, &BookDelta::new(id, id, bids, asks))
                    .unwrap();
            }
            let back = if step % 50 == 49 { 400 } else { 0 };
            let start_ms = (time - 700 - back).max(history.retention_start_ms().unwrap());
            let open_run_end_ms = time + [0, 20, -30][usize::try_from(step % 3).unwrap()];
            for (low, high) in [(9_900, 10_100), (9_980, 10_020)] {
                let window = GroupingWindow {
                    start_ms,
                    end_ms: time + 40,
                    open_run_end_ms,
                    price_low: Decimal::new(low, 2),
                    price_high: Decimal::new(high, 2),
                };
                let swept = sweep_grouped_runs(
                    history.runs_intersecting(start_ms, window.end_ms),
                    history.coverage_segments(),
                    grouping,
                    window,
                )
                .runs;
                drawn += usize::from(!swept.is_empty());
                assert_eq!(
                    cache.project(&history, grouping, window),
                    swept,
                    "step {step} round {round} {window:?}"
                );
                passes += 1;
            }
        }
    }
    assert!(drawn * 2 > passes, "{drawn} of {passes} passes draw runs");
    (cache.refolds, passes)
}

#[test]
fn the_held_runs_continue_to_what_one_sweep_draws() {
    for multiple in [1, 2, 3] {
        let (refolds, passes) = follow(multiple, None);
        // The gap, the snapshot, the regroup and each step back refold.
        assert!(refolds * 4 < passes, "{refolds} refolds in {passes} passes");
    }
}

/// A run cap evicts runs the window still shows: the cache refolds.
#[test]
fn the_held_runs_refold_when_the_run_cap_evicts_a_shown_run() {
    for multiple in [1, 2] {
        follow(multiple, Some(40));
    }
}
