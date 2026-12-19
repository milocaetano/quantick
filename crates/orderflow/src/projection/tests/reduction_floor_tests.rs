//! Which reductions draw a marker: the depth floor, the size floor on the
//! book's scale at the reduction's own time (or the trader's pinned
//! maximum), and the per-layer switches; never the window on screen.

use super::*;
use crate::config::IntensityMode;
use crate::history::heat_scale_tests::{WIN_ASKS, WIN_BIDS, win_snapshot};
use crate::interaction::LiquidityEvent;

const AT_MS: i64 = 100;

/// A history under `config`, with the WIN book measured from instant 0
/// when `booked`.
fn history(config: HeatmapConfig, booked: bool) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(config);
    if booked {
        history
            .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
            .unwrap();
    }
    history
}

fn reduction(removed: Decimal, fraction: f32, evidence: LiquidityEvidence) -> LiquidityEvent {
    LiquidityEvent {
        event_id: 1,
        generation: 1,
        side: BookSide::Bid,
        price_bucket: dec("100"),
        timestamp_ms: AT_MS,
        before: removed,
        after: Decimal::ZERO,
        removed,
        fraction,
        full_removal: false,
        matched_quantity: Decimal::ZERO,
        matched_fraction: 0.0,
        evidence,
    }
}

#[test]
fn a_marker_is_kept_by_its_depth_and_its_size_at_its_own_time() {
    let config = HeatmapConfig {
        enabled: true,
        price_grouping: dec("5"),
        ..HeatmapConfig::default()
    };
    let share = Decimal::from_f32(config.min_unattributed_pull_share).unwrap();
    let measured = history(config.clone(), true);
    let top = measured
        .heat_scale_at(AT_MS)
        .and_then(|scale| scale.top_size())
        .expect("the book is measured");
    let floor = top * share;
    let unmeasured = history(config.clone(), false);
    let pinned_maximum = floor * dec("10");
    let pinned = history(
        HeatmapConfig {
            intensity_mode: IntensityMode::Fixed(pinned_maximum),
            ..config.clone()
        },
        true,
    );
    let switched_off = history(
        HeatmapConfig {
            show_unattributed_reductions: false,
            ..config.clone()
        },
        true,
    );
    let aligned_off = history(
        HeatmapConfig {
            show_aligned_depletion: false,
            ..config.clone()
        },
        true,
    );
    let depth = LiquidityEvidence::DepthOnly;
    let aligned = LiquidityEvidence::AggressionAligned;
    let tiny = dec("0.01");
    let rows: [(&str, &LiquidityHistory, LiquidityEvent, bool); 9] = [
        (
            "deep and big",
            &measured,
            reduction(floor, 0.9, depth),
            true,
        ),
        (
            "deep but small",
            &measured,
            reduction(floor - tiny, 0.9, depth),
            false,
        ),
        (
            "big but shallow",
            &measured,
            reduction(floor, 0.1, depth),
            false,
        ),
        (
            "a full pull is deep",
            &measured,
            LiquidityEvent {
                full_removal: true,
                ..reduction(floor, 0.1, depth)
            },
            true,
        ),
        (
            "aligned is exempt",
            &measured,
            reduction(tiny, 0.1, aligned),
            true,
        ),
        (
            "no scale yet: depth only",
            &unmeasured,
            reduction(tiny, 0.9, depth),
            true,
        ),
        (
            "pinned maximum",
            &pinned,
            reduction(floor, 0.9, depth),
            false,
        ),
        (
            "unattributed off",
            &switched_off,
            reduction(floor, 0.9, depth),
            false,
        ),
        (
            "aligned off",
            &aligned_off,
            reduction(floor, 0.9, aligned),
            false,
        ),
    ];
    for (name, history, event, expected) in rows {
        assert_eq!(shows_reduction(&event, history), expected, "{name}");
    }
}
