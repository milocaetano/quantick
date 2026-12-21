//! What a fold's coverage comparison reads: a truncation before or at the
//! range a fold read changes nothing it copies; one inside it does.
use super::{NativeInputs, clipped, reusable_through};
use crate::history::CoverageSegment;
use crate::projection::{
    PriceWindow, SealInputs, TapeFacts, TapeKey, VolumeDots, project_live_after, project_settled,
    seal_tape,
};
use crate::rebuild_cause::TapeRefold;
use crate::{BarTimeline, HeatmapConfig, LiquidityHistory, LiveEdge};
use quantick_engine::{Bar, Side, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use rust_decimal::Decimal;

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

fn depth_config(max_history_runs: usize) -> HeatmapConfig {
    HeatmapConfig {
        enabled: true,
        show_depth: false,
        show_aggressions: true,
        max_history_runs,
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: true,
            window: crate::LaneWindow::Fixed { ms: 30_000 },
            ..Default::default()
        },
        volume_dots: crate::config::VolumeDotStyle {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn book_level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

const PRINTS_FROM_MS: i64 = 3_500;

/// Record the book churning at the ask and a print against it every 100 ms
/// from `from_ms` up to `until_ms`.
fn churn(history: &mut LiquidityHistory, from_ms: i64, until_ms: i64) {
    for step in from_ms / 100..until_ms / 100 {
        let at = step * 100;
        let quantity = 3 + step % 4;
        history
            .apply_delta(
                at,
                &BookDelta::new(
                    step as u64 + 10,
                    step as u64 + 10,
                    vec![],
                    vec![book_level(101, quantity)],
                ),
            )
            .unwrap();
        // Prints begin after the span the cap cuts, so it evicts none.
        if at < PRINTS_FROM_MS {
            continue;
        }
        history.record_aggression(&Trade {
            agg_id: step as u64,
            timestamp_ms: at + 10,
            price: Decimal::from(101),
            quantity: Decimal::from(2),
            side: Side::Buy,
        });
    }
}

/// A cap cutting the runs inside the live half, with no print evicted and
/// the coverage compared unchanged, must refold: the reductions the live half matched were
/// swept from runs the cap has since cut, though the coverage compared equal.
#[test]
fn a_run_cap_cutting_inside_the_live_half_refolds_the_tape() {
    let mut history = LiquidityHistory::new(depth_config(500_000));
    history
        .install_snapshot(
            0,
            1,
            BookSnapshot::new(
                10,
                vec![book_level(99, 2)],
                vec![book_level(101, 4)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    let prices = PriceWindow::new(Decimal::from(95), Decimal::from(106)).unwrap();
    let zoom = crate::DotZoom {
        native_tape: true,
        tape_window_ms: 100,
        tape_level_ticks: 1,
        candle_level_ticks: 1,
        lane_bars: Vec::new(),
        tape_lead_share: 0.0,
    };
    churn(&mut history, 100, 4_000);
    let bars = [Bar {
        open_time: 0,
        close_time: 3_000,
        open: Decimal::from(100),
        high: Decimal::from(101),
        low: Decimal::from(99),
        close: Decimal::from(100),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }];
    let edge = LiveEdge {
        reference_ms: 6_000,
        ..LiveEdge::new(4_000, history.config().lane_window_ms(6_000))
    };
    let timeline = BarTimeline::from_bars(0, &bars, None, Some(edge)).with_full_lane_coverage();
    let dots = VolumeDots::resolve(&zoom, &bars, None);
    let settled = project_settled(&history, &timeline, prices, Some(&dots));
    let live = project_live_after(&history, &timeline, prices, &settled, Some(&dots), None);
    let mut sealed: TapeFacts = live.tape_facts.as_deref().cloned().expect("tape facts");
    seal_tape(
        &mut sealed,
        None,
        SealInputs {
            key: TapeKey::of(history.config(), 100),
            seal_from_ms: crate::projection::seal_from_ms(&history, &timeline),
            lane_from_ms: timeline.lane_start_ms(),
            recorded: history.counters().aggressions_recorded,
        },
    );
    let coverage = sealed.carry.as_deref().expect("carry").coverage.clone();
    let live_from_ms = settled.live_from_ms.expect("a live half");
    let verdict = |history: &LiquidityHistory, sealed: &TapeFacts| {
        let settled = project_settled(history, &timeline, prices, Some(&dots));
        let inputs = NativeInputs {
            history,
            timeline: &timeline,
            prices,
            settled: &settled,
            dots: &dots,
            coverage: &coverage,
            live_from_ms,
            lane_from_ms: timeline.lane_start_ms().unwrap_or(i64::MIN),
        };
        reusable_through(sealed, &inputs).map(|_| ())
    };
    assert_eq!(
        verdict(&history, &sealed),
        Ok(()),
        "nothing cut: the tape continues"
    );
    churn(&mut history, 4_000, 4_100);
    assert_eq!(
        verdict(&history, &sealed),
        Ok(()),
        "time moving on is no cut"
    );
    // The cap now keeps a handful of runs: it cuts at the end of the oldest
    // it drops, far inside the live half, while the coverage compared above
    // is the sealed pass's own.
    let mut capped = history.config().clone();
    capped.max_history_runs = 8;
    history.update_config(capped).unwrap();
    churn(&mut history, 4_100, 4_200);
    assert!(
        history
            .truncated_through_ms()
            .is_some_and(|cut| cut > live_from_ms),
        "the cap cut inside the live half"
    );
    // The fold settings are not what changed: the key follows the cap.
    sealed.seal.as_mut().expect("sealed").key = TapeKey::of(history.config(), 100);
    assert_eq!(verdict(&history, &sealed), Err(TapeRefold::Coverage));
}
