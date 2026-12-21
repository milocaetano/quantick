use rust_decimal::Decimal;

use quantick_orderbook::{BookDelta, BookLevel};

use super::CHUNK_MS;
use crate::history::fixtures::{WIN_ASKS, WIN_BIDS, WIN_TOUCH, win_snapshot};
use crate::projection::heat_cells::finish_capped;
use crate::projection::lane_heat::{LaneFold, project_lane_heat_scaled};
use crate::projection::{HeatmapCell, PriceWindow};
use crate::timeline::BarTimeline;
use crate::{DisplayGrouping, EffectiveGrouping, HeatmapConfig, LiquidityHistory, LiveEdge};

const LANE_MS: i64 = 60_000;

/// A WIN book changing a few levels every 250 ms for four minutes.
fn book(max_visible_cells: usize) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: 5.into(),
        max_visible_cells,
        ..HeatmapConfig::default()
    });
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    for (id, at_ms) in (2_u64..).zip((250..=240_000).step_by(250)) {
        let index = (id % 12) as i64;
        let size = |base: u32| i64::from(base) * (1 + (id % 5) as i64);
        let bids = vec![
            BookLevel::new(
                (WIN_TOUCH - 5 * index).into(),
                size(WIN_BIDS[index as usize]).into(),
            )
            .unwrap(),
        ];
        let asks = vec![
            BookLevel::new(
                (WIN_TOUCH + 5 + 5 * index).into(),
                size(WIN_ASKS[index as usize]).into(),
            )
            .unwrap(),
        ];
        history
            .apply_delta(at_ms, &BookDelta::new(id, id, bids, asks))
            .unwrap();
    }
    history
}

fn prices(shift: i64) -> PriceWindow {
    PriceWindow::new(
        (WIN_TOUCH - 200 + shift).into(),
        (WIN_TOUCH + 200 + shift).into(),
    )
    .unwrap()
}

fn grouping(multiple: u32) -> EffectiveGrouping {
    EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), 5.into(), 400.into())
}

/// The lane `LANE_MS` wide ending at `now_ms`.
fn timeline(now_ms: i64) -> BarTimeline {
    let bar = quantick_engine::Bar {
        open_time: 0,
        close_time: 300_000,
        open: Decimal::from(WIN_TOUCH),
        high: Decimal::from(WIN_TOUCH),
        low: Decimal::from(WIN_TOUCH),
        close: Decimal::from(WIN_TOUCH),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ZERO,
        trade_count: 1,
    };
    BarTimeline::from_bars(
        0,
        &[bar],
        None,
        Some(LiveEdge {
            reference_ms: 50,
            ..LiveEdge::new(now_ms, LANE_MS)
        }),
    )
    .with_full_lane_coverage()
}

fn lane(
    history: &LiquidityHistory,
    fold: &mut LaneFold,
    now_ms: i64,
    prices: PriceWindow,
    grouping: EffectiveGrouping,
) -> (Vec<HeatmapCell>, usize) {
    let (cells, dropped, _) =
        project_lane_heat_scaled(history, &timeline(now_ms), prices, grouping, fold);
    (cells, dropped)
}

/// What a cell shows, its colour as bits: equal only when byte-equal.
fn bits(cells: &[HeatmapCell]) -> Vec<(HeatmapCell, u32, u32)> {
    cells
        .iter()
        .map(|cell| (cell.clone(), cell.intensity.to_bits(), cell.alpha.to_bits()))
        .collect()
}

/// A lane kept across the clock draws, at every step, what a lane cut from
/// scratch does, colours byte for byte; past the cap, the sealed chunks
/// keep no more than their share and count what they drop.
#[test]
fn a_kept_lane_draws_what_a_cut_from_scratch_draws() {
    for (case, cap, multiple) in [
        ("uncapped native", 12_000, 1),
        ("uncapped two levels", 12_000, 2),
        ("capped native", 400, 1),
    ] {
        let history = book(cap);
        let mut kept = LaneFold::default();
        let (mut sealed_any, mut dropped_any) = (false, false);
        for now_ms in (20_000..=240_000).step_by(3_700) {
            let ask = (prices(0), grouping(multiple));
            let (cells, dropped) = lane(&history, &mut kept, now_ms, ask.0, ask.1);
            let fresh = lane(&history, &mut LaneFold::default(), now_ms, ask.0, ask.1);
            assert_eq!(bits(&cells), bits(&fresh.0), "{case} {now_ms}: cells");
            assert_eq!(dropped, fresh.1, "{case} {now_ms}: dropped");
            assert!(cells.len() <= cap, "{case} {now_ms}: within the cap");
            assert!(
                !cells.is_empty(),
                "{case} {now_ms}: the lane shows the book"
            );
            sealed_any |= kept.tiles_built() > 0;
            dropped_any |= dropped > 0;
        }
        assert!(sealed_any, "{case}: the lane sealed chunks");
        assert_eq!(dropped_any, cap < 12_000, "{case}: past the cap");
    }
}

/// A sealed chunk's bands are the ones the history holds there: a tile is
/// the chunk's own cut, coloured as a fresh cut colours it.
#[test]
fn a_sealed_chunk_is_the_chunk_cut_from_the_history() {
    let history = book(12_000);
    let now_ms = 4 * CHUNK_MS;
    let mut fold = LaneFold::default();
    let (cells, _) = lane(&history, &mut fold, now_ms, prices(0), grouping(1));
    // The lane opens at 60 s: its chunks are 60-90 s and 90-120 s.
    assert_eq!(fold.tiles_built(), 2);
    let config = history.config();
    let key = crate::projection::heat_cells::HeatKey {
        scales: &history,
        row_levels: 1,
    };
    let timeline = timeline(now_ms);
    let x = |time_ms: i64| timeline.locate_in_lane_clamped(time_ms).unwrap().normalized;
    let mut rows = crate::projection::heat_cells::PriceRows::new(grouping(1), prices(0));
    let mut drafts = Vec::new();
    for chunk_ms in [2 * CHUNK_MS, 3 * CHUNK_MS] {
        let window = crate::GroupingWindow {
            start_ms: chunk_ms,
            end_ms: chunk_ms + CHUNK_MS,
            open_run_end_ms: chunk_ms + CHUNK_MS,
            price_low: prices(0).low,
            price_high: prices(0).high,
        };
        for run in super::sweep(&history, grouping(1), window) {
            let Some((y0, y1)) = rows.get(run.price_bucket) else {
                continue;
            };
            drafts.push(crate::projection::heat_cells::DraftCell {
                generation: run.generation,
                side: run.side,
                price_bucket: run.price_bucket,
                quantity: run.quantity,
                peak: run.peak,
                x0: x(run.start_ms),
                x1: x(run.end_ms),
                y0,
                y1,
                at_ms: run.since_ms,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            });
        }
    }
    let (expected, _) = finish_capped(drafts, key, config, usize::MAX);
    let sealed: Vec<_> = cells
        .iter()
        .filter(|cell| cell.x1 <= x(now_ms) && !cell.current_book)
        .cloned()
        .collect();
    assert_eq!(bits(&sealed), bits(&expected));
}

/// A pan along the lane builds only the chunk it brings in, a vertical pan
/// inside the swept band builds none, and a pan back finds its tiles.
#[test]
fn a_pan_builds_only_the_chunks_it_brings_in() {
    let history = book(12_000);
    let mut fold = LaneFold::default();
    let built = |fold: &LaneFold| fold.tiles_built();
    lane(&history, &mut fold, 100_000, prices(0), grouping(1));
    // 40-100 s: the chunks 30-60 s and 60-90 s are sealed.
    assert_eq!(built(&fold), 2);
    for (case, now_ms, shift, more) in [
        ("the same view", 100_000, 0, 0),
        ("a vertical pan", 100_000, 50, 0),
        ("a vertical pan down", 100_000, -50, 0),
        ("one chunk along", 130_000, 0, 1),
        ("part of a chunk along", 140_000, 0, 0),
        ("back", 100_000, 0, 0),
    ] {
        let before = built(&fold);
        lane(&history, &mut fold, now_ms, prices(shift), grouping(1));
        assert_eq!(built(&fold) - before, more, "{case}");
    }
    let (tiles, bytes) = fold.tiles_held();
    assert!(tiles <= 4 * super::TILES_PER_CHUNK, "{tiles} tiles held");
    assert!(bytes > 0);
}
