//! Native display rows already have the capture's quantities. Clip and merge
//! their intervals without rebuilding per-level timestamp trees or transitions
//! that the heat painter never reads.

use crate::grouping::{GroupingWindow, VisualLiquidityRun};
use crate::history::LiquidityHistory;
use quantick_orderbook::BookSide;

pub(super) fn project(
    history: &LiquidityHistory,
    window: GroupingWindow,
) -> Vec<VisualLiquidityRun> {
    let width = history.config().price_grouping;
    let render_end = window.end_ms.min(window.open_run_end_ms);
    if render_end <= window.start_ms || window.price_high <= window.price_low {
        return Vec::new();
    }
    let mut runs: Vec<_> = history
        .runs_intersecting(window.start_ms, window.end_ms)
        .filter_map(|run| {
            let start_ms = run.start_ms.max(window.start_ms);
            let end_ms = run.end_ms.unwrap_or(render_end).min(render_end);
            (end_ms > start_ms
                && run.price_bucket < window.price_high
                && run.price_bucket + width > window.price_low)
                .then_some(VisualLiquidityRun {
                    generation: run.generation,
                    side: run.side,
                    price_bucket: run.price_bucket,
                    quantity: run.quantity,
                    start_ms,
                    end_ms,
                })
        })
        .collect();
    runs.sort_unstable_by_key(|run| {
        (
            run.generation,
            run.side == BookSide::Ask,
            run.price_bucket,
            run.start_ms,
            run.end_ms,
        )
    });
    // Two updates at one timestamp can briefly change a quantity and restore
    // it. Their zero-length middle run is invisible, so the surrounding equal
    // quantities must join exactly as the general timestamp sweep joins them.
    let mut merged: Vec<VisualLiquidityRun> = Vec::with_capacity(runs.len());
    for run in runs {
        if let Some(last) = merged.last_mut()
            && last.generation == run.generation
            && last.side == run.side
            && last.price_bucket == run.price_bucket
            && last.quantity == run.quantity
            && last.end_ms == run.start_ms
        {
            last.end_ms = run.end_ms;
        } else {
            merged.push(run);
        }
    }
    merged.sort_unstable_by_key(|run| {
        (
            run.start_ms,
            run.end_ms,
            run.generation,
            run.side == BookSide::Ask,
            run.price_bucket,
        )
    });
    merged
}

#[cfg(test)]
#[path = "native_runs_tests.rs"]
mod native_runs_tests;
