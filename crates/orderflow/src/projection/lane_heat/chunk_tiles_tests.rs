use std::collections::BTreeMap;

use rust_decimal::Decimal;

use quantick_orderbook::{BookDelta, BookLevel};

use super::{CHUNK_MS, Fineness, Piece, Stretch, cut_to_fit};
use crate::history::fixtures::{WIN_ASKS, WIN_BIDS, WIN_TOUCH, win_snapshot};
use crate::projection::heat_cells::finish_capped;
use crate::projection::lane_heat::{LaneFold, project_lane_heat_scaled};
use crate::projection::{HeatmapCell, PriceWindow};
use crate::timeline::BarTimeline;
use crate::{DisplayGrouping, EffectiveGrouping, HeatmapConfig, LiquidityHistory, LiveEdge};

const LANE_MS: i64 = 60_000;

/// A WIN book changing a few levels every 250 ms for four minutes.
fn book(max_visible_cells: usize) -> LiquidityHistory {
    let mut history = snapshot(max_visible_cells);
    feed(&mut history, 250, 240_000);
    history
}

fn snapshot(max_visible_cells: usize) -> LiquidityHistory {
    snapshot_kept(max_visible_cells, crate::config::DEFAULT_RETENTION_MS)
}

fn snapshot_kept(max_visible_cells: usize, retention_ms: i64) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: 5.into(),
        max_visible_cells,
        retention_ms,
        ..HeatmapConfig::default()
    });
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    history
}

/// The book's changes every 250 ms over `[from_ms, to_ms]`.
fn feed(history: &mut LiquidityHistory, from_ms: i64, to_ms: i64) {
    for at_ms in (from_ms..=to_ms).step_by(250) {
        let id = u64::try_from(at_ms / 250 + 1).unwrap();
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
}

fn prices(shift: i64) -> PriceWindow {
    PriceWindow::new(
        (WIN_TOUCH - 200 + shift).into(),
        (WIN_TOUCH + 200 + shift).into(),
    )
    .unwrap()
}

pub(super) fn grouping(multiple: u32) -> EffectiveGrouping {
    EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), 5.into(), 400.into())
}

/// The lane `LANE_MS` wide ending at `now_ms`.
fn timeline(now_ms: i64) -> BarTimeline {
    timeline_over(now_ms, LANE_MS)
}

pub(super) fn timeline_over(now_ms: i64, lane_ms: i64) -> BarTimeline {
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
            ..LiveEdge::new(now_ms, lane_ms)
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
    lane_over(history, fold, timeline(now_ms), (prices, grouping))
}

fn lane_over(
    history: &LiquidityHistory,
    fold: &mut LaneFold,
    timeline: BarTimeline,
    (prices, grouping): (PriceWindow, EffectiveGrouping),
) -> (Vec<HeatmapCell>, usize) {
    let (cells, dropped, _) = project_lane_heat_scaled(history, &timeline, prices, grouping, fold);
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
    for (case, cap, multiple, lane_ms) in [
        ("uncapped native", 12_000, 1, LANE_MS),
        ("uncapped two levels", 12_000, 2, LANE_MS),
        ("capped native", 400, 1, LANE_MS),
        ("a cap below one band a chunk", 2, 1, 2 * LANE_MS),
    ] {
        let history = book(cap);
        let mut kept = LaneFold::default();
        let (mut sealed_any, mut dropped_any) = (false, false);
        for now_ms in (20_000..=240_000).step_by(3_700) {
            let ask = (prices(0), grouping(multiple));
            let at = || timeline_over(now_ms, lane_ms);
            let (cells, dropped) = lane_over(&history, &mut kept, at(), ask);
            let fresh = lane_over(&history, &mut LaneFold::default(), at(), ask);
            assert_eq!(bits(&cells), bits(&fresh.0), "{case} {now_ms}: cells");
            assert_eq!(dropped, fresh.1, "{case} {now_ms}: dropped");
            assert!(cells.len() <= cap, "{case} {now_ms}: within the cap");
            assert!(
                !cells.is_empty(),
                "{case} {now_ms}: the lane shows the book"
            );
            sealed_any |= kept.tiles.built() > 0;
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
    assert_eq!(fold.tiles.built(), 2);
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
    let built = |fold: &LaneFold| fold.tiles.built();
    lane(&history, &mut fold, 100_000, prices(0), grouping(1));
    // 40-100 s of a book recorded to 240 s: 30-60 s, 60-90 s and 90-120 s.
    assert_eq!(built(&fold), 3);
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
    // What a pane never looked at keeps: the tiles of the view last read.
    fold.tiles.keep_last_read();
    assert_eq!(fold.tiles_held().0, 3);
    let before = built(&fold);
    lane(&history, &mut fold, 100_000, prices(0), grouping(1));
    assert_eq!(built(&fold), before);
}

/// A lane past its cap whose book grows under it: a band drawn while its
/// chunk was open is still drawn once the chunk seals, with no floor, and
/// with a retention floor in the chunk before the open one, whose stretch
/// is swept fresh with the open chunk.
#[test]
fn sealing_a_chunk_changes_nothing_drawn() {
    for (case, retention_ms) in [
        ("no floor", crate::config::DEFAULT_RETENTION_MS),
        ("a floor before the open chunk", 50_000),
    ] {
        seals_change_nothing(case, retention_ms);
    }
}

fn seals_change_nothing(case: &str, retention_ms: i64) {
    let mut history = snapshot_kept(1_600, retention_ms);
    let timeline = timeline_over(120_000, 120_000);
    let mut fold = LaneFold::default();
    let x = |time_ms: i64| timeline.locate_in_lane_clamped(time_ms).unwrap().normalized;
    let mut before: Option<(i64, Vec<HeatmapCell>)> = None;
    let mut seals = 0;
    for now_ms in (250..=110_000).step_by(250) {
        feed(&mut history, now_ms, now_ms);
        let (cells, dropped, _) =
            project_lane_heat_scaled(&history, &timeline, prices(0), grouping(1), &mut fold);
        assert!(
            dropped > 0 || now_ms < 30_000,
            "{case} {now_ms}: past the cap"
        );
        if let Some((then_ms, drawn)) = before.as_ref()
            && then_ms.div_euclid(CHUNK_MS) != now_ms.div_euclid(CHUNK_MS)
        {
            seals += 1;
            let mut compared = 0;
            let sealed_ms = now_ms.div_euclid(CHUNK_MS) * CHUNK_MS;
            // Bands of the chunk now sealed, up to its last column, where
            // the book stood.
            let column_ms = (fold.tiles.chunks.get(&(sealed_ms - CHUNK_MS)))
                .and_then(|tiles| tiles[0].drawn.as_ref()?.column_ms)
                .unwrap_or(CHUNK_MS / 64);
            let closed_ms = sealed_ms - column_ms;
            for cell in drawn.iter().filter(|cell| {
                cell.x0 >= x(sealed_ms - CHUNK_MS) && cell.x1 <= x(closed_ms) && !cell.current_book
            }) {
                compared += 1;
                assert!(
                    cells.contains(cell),
                    "{case} {now_ms}: {cell:?} left at the seal"
                );
            }
            assert!(compared > 0, "{case} {now_ms}: no closed column");
        }
        before = Some((now_ms, cells));
    }
    assert_eq!(seals, 3, "{case}");
}

/// The same window reads byte-equal bands, colours included, whether the
/// live lane drew it when it was now or a tape held there reads it later,
/// from one store: native or grouped rows, and past the cap where the
/// window ends with a chunk.
#[test]
fn a_past_window_is_the_same_live_and_held() {
    use crate::projection::past_book::read_book;
    let end_all_ms = 240_000;
    for (case, cap, multiple, step_ms) in [
        ("native", 12_000, 1, 7_750),
        ("two levels", 12_000, 2, 7_750),
        ("capped", 400, 1, CHUNK_MS),
        ("capped, two levels", 200, 2, CHUNK_MS),
    ] {
        let mut history = snapshot(cap);
        let mut fold = LaneFold::default();
        let on = (prices(0), grouping(multiple));
        let mut live = Vec::new();
        for now_ms in (250..=end_all_ms).step_by(250) {
            feed(&mut history, now_ms, now_ms);
            if now_ms > LANE_MS && now_ms % step_ms == 0 {
                live.push((now_ms, lane(&history, &mut fold, now_ms, on.0, on.1).0));
            }
        }
        assert!(live.len() > 3, "{case}: {} windows", live.len());
        let slots = timeline(end_all_ms).region_count();
        for (end_ms, drawn) in live.into_iter().rev() {
            let blocks = (end_ms - LANE_MS - 13_000, end_ms + 19_000);
            let mut tiles = [std::mem::take(&mut fold.tiles), Default::default()];
            for (store, tiles) in ["shared", "fresh"].iter().zip(&mut tiles) {
                let heat = read_book(&history, tiles, blocks, (0, false), LANE_MS, on);
                let held = heat.placed(end_ms, LANE_MS, slots);
                let sorted = |cells: &[HeatmapCell]| {
                    let mut cells = bits(cells);
                    cells.sort_by_key(|(cell, ..)| {
                        let x = |x: f64| x.to_bits();
                        (x(cell.x0), x(cell.x1), cell.price_bucket)
                    });
                    cells
                };
                assert!(!drawn.is_empty());
                assert_eq!(
                    sorted(&held.cells),
                    sorted(&drawn),
                    "{case}, {store} store, window ending {end_ms}"
                );
            }
            [fold.tiles, _] = tiles;
        }
    }
}

/// The store keeps what was read last: past its size the tile read longest
/// ago goes first, a zoom left behind before a chunk still read, and never
/// one the newest read placed.
#[test]
fn the_store_drops_the_tile_read_longest_ago() {
    let history = book(12_000);
    let mut fold = LaneFold::default();
    let opens = |fold: &LaneFold| fold.tiles.chunks.keys().copied().collect::<Vec<_>>();
    let read = |fold: &mut LaneFold, now_ms, multiple| {
        lane(&history, fold, now_ms, prices(0), grouping(multiple));
    };
    // Two chunks under another grouping, then six under one, the first again.
    read(&mut fold, 90_000, 2);
    for now_ms in [90_000, 150_000, 210_000, 90_000] {
        read(&mut fold, now_ms, 1);
    }
    let all = opens(&fold);
    assert_eq!((all.len(), fold.tiles.held().0), (6, 8));
    let bands = |fold: &LaneFold| -> usize {
        (fold.tiles.chunks.values().flatten())
            .map(|tile| tile.bands.len())
            .sum()
    };
    let kept = bands(&fold);
    fold.tiles.evict(kept - 1);
    assert_eq!((opens(&fold), fold.tiles.held().0), (all.clone(), 7));
    fold.tiles.evict(0);
    assert_eq!(opens(&fold), all[..2], "only the newest read's tiles stay");
    assert_eq!(fold.tiles.held().0, 2);
}

/// A thin book that changes all the time around the touch, between walls a
/// thousand times its size that change as often.
fn thin_between_walls(max_visible_cells: usize, until_ms: i64) -> LiquidityHistory {
    let mut history = snapshot(max_visible_cells);
    for at_ms in (100..=until_ms).step_by(100) {
        let id = u64::try_from(at_ms / 100 + 1).unwrap();
        let step = at_ms / 100;
        let thin = (step % 4, 1 + step % 3);
        let wall = (10 + step % 16, 1_000 + 100 * (step % 7));
        let level = |price: i64, size: i64| BookLevel::new(price.into(), size.into()).unwrap();
        let bids = [thin, wall].map(|(row, size)| level(WIN_TOUCH - 5 * row, size));
        let asks = [thin, wall].map(|(row, size)| level(WIN_TOUCH + 5 + 5 * row, size));
        history
            .apply_delta(at_ms, &BookDelta::new(id, id, bids.to_vec(), asks.to_vec()))
            .unwrap();
    }
    history
}

/// Past its cap a tape is drawn coarser, never emptier: wherever the book
/// held a level, thin or not, its row is drawn, as strong or stronger, and
/// nothing is drawn that no run of that row was.
#[test]
fn a_tape_past_its_cap_leaves_no_row_out() {
    let until_ms = 130_000;
    let read = |cap| {
        let history = thin_between_walls(cap, until_ms);
        let mut fold = LaneFold::default();
        let (cells, dropped) = lane(&history, &mut fold, until_ms, prices(0), grouping(1));
        let cells: Vec<_> = (cells.into_iter())
            .filter(|cell| !cell.current_book)
            .collect();
        (cells, dropped, fold.column_ms)
    };
    let (every, none, as_it_was) = read(1_000_000);
    let (drawn, dropped, column_ms) = read(400);
    assert_eq!((none, as_it_was), (0, None));
    assert!(column_ms.is_some_and(|ms| (468..=30_000).contains(&ms)));
    assert!(dropped > 0 && drawn.len() <= 400, "{} drawn", drawn.len());
    let same_row = |a: &HeatmapCell, b: &HeatmapCell| {
        (a.price_bucket, a.side, a.generation, a.y0, a.y1)
            == (b.price_bucket, b.side, b.generation, b.y0, b.y1)
    };
    for run in &every {
        for at in [run.x0, (run.x0 + run.x1) / 2.0] {
            assert!(
                drawn.iter().any(|band| same_row(band, run)
                    && band.x0 <= at
                    && at < band.x1
                    && band.quantity >= run.quantity),
                "bare ground at {at} over {run:?}"
            );
        }
    }
    for band in &drawn {
        assert!(
            every.iter().any(|run| same_row(band, run)
                && run.quantity == band.quantity
                && run.intensity.to_bits() == band.intensity.to_bits()),
            "no run was {band:?}"
        );
    }
}

/// While a book keeps its pace, a chunk past its share is drawn as coarse as
/// it ends from its first band: what stands in a column that has closed is
/// the same at every later book, through the seal.
#[test]
fn an_open_chunk_does_not_turn_coarser_as_it_fills() {
    let mut history = snapshot(400);
    let timeline = timeline_over(150_000, 150_000);
    let x = |time_ms: i64| timeline.locate_in_lane_clamped(time_ms).unwrap().normalized;
    let mut fold = LaneFold::default();
    let mut before: Vec<HeatmapCell> = Vec::new();
    let mut compared = 0;
    for now_ms in (250..=120_000).step_by(250) {
        feed(&mut history, now_ms, now_ms);
        let (cells, ..) =
            project_lane_heat_scaled(&history, &timeline, prices(0), grouping(1), &mut fold);
        // The first chunk has none before it.
        if now_ms > 2 * CHUNK_MS {
            let sealed = fold.tiles.chunks[&CHUNK_MS][0].drawn.as_ref().unwrap();
            let column_ms = sealed.column_ms.expect("past its share");
            let closed_ms = (now_ms - 250).div_euclid(column_ms) * column_ms;
            for cell in before.iter().filter(|cell| {
                cell.x0 >= x(2 * CHUNK_MS) && cell.x1 <= x(closed_ms) && !cell.current_book
            }) {
                compared += 1;
                assert!(cells.contains(cell), "{now_ms}: {cell:?} changed");
            }
        }
        before = cells;
    }
    assert!(compared > 0);
}

fn piece(row: i64, generation: u64, quantity: i64, from: u16, to: u16) -> Piece {
    Piece {
        row: (row.into(), false, generation),
        quantity: quantity.into(),
        from,
        to,
    }
}

/// A quiet chunk is drawn as coarse as it is asked, not as it fits.
#[test]
fn a_chunk_is_cut_no_finer_than_asked() {
    let quiet = [piece(1, 1, 5, 0, 1_000), piece(1, 1, 9, 1_000, 2_000)];
    let (columns, drawn) = cut_to_fit(&quiet, 100, Fineness(4));
    assert_eq!(columns, Fineness(4));
    let whole = Stretch {
        index: 1,
        from: 0,
        to: 2_000,
    };
    assert_eq!(drawn, Some(vec![whole]));
    let exact = cut_to_fit(&quiet, 100, Fineness::EXACT);
    assert_eq!(exact, (Fineness::EXACT, None));
}

/// Rows a sealed chunk drew stay as they were, whatever is left for the ones
/// it did not; past its share it is cut whole.
#[test]
fn rows_drawn_before_keep_their_columns_while_they_fit() {
    let drawn = super::DrawnRows {
        low: 1.into(),
        high: 1.into(),
        columns: Fineness::EXACT,
    };
    let row = |row| [0, 100, 200].map(|at| piece(row, 1, 5 + i64::from(at), at, at + 100));
    let pieces: Vec<Piece> = row(1).into_iter().chain(row(2)).collect();
    let cut = |cap| super::cut_as_drawn(&pieces, cap, &[drawn], Fineness::EXACT);
    let ((all, merged), first) = cut(6).unwrap();
    assert_eq!((all, merged), (None, None), "all fit as they were");
    assert_eq!(first.map(|rows| rows.columns), Some(Fineness::EXACT));
    let ((all, merged), first) = cut(4).unwrap();
    let of = |row: i64, all: &[Stretch]| {
        (all.iter())
            .filter(|stretch| pieces[stretch.index].row.0 == row.into())
            .count()
    };
    let all = all.unwrap();
    assert_eq!((of(1, &all), of(2, &all)), (3, 1));
    assert_eq!(merged, first.map(|rows| CHUNK_MS / rows.columns.0 as i64));
    assert!(cut(3).is_none(), "no room for the second row");
}

/// A sealed chunk whose rows do not fit as first drawn is cut whole: no row
/// bare, the same at each read, and as at first once its rows fit again.
#[test]
fn a_sealed_chunk_past_its_share_is_coarser_only_while_it_is() {
    let row = |row| [0, 10_000, 20_000].map(|at| piece(row, 1, 5, at, at + 10_000));
    let first = row(1);
    let both: Vec<Piece> = row(1).into_iter().chain(row(2)).collect();
    let mut lengths = super::Lengths {
        asked: (3, Fineness::EXACT, grouping(1)),
        height: 400.into(),
        began: 1,
        sealed: BTreeMap::new(),
        coarsest: Fineness::EXACT,
        newest_ms: i64::MIN,
        open_ms: CHUNK_MS,
    };
    assert_eq!(lengths.cut(0, &first, 3), (None, None));
    for _ in 0..2 {
        let (drawn, merged) = lengths.cut(0, &both, 3);
        let rows: Vec<_> = (drawn.unwrap().iter())
            .map(|stretch| both[stretch.index].row.0)
            .collect();
        assert_eq!(rows, [Decimal::ONE, Decimal::TWO]);
        assert_eq!(merged, Some(CHUNK_MS));
        assert_eq!(lengths.coarsest, Fineness::EXACT);
    }
    assert_eq!(lengths.cut(0, &first, 3), (None, None));
}

/// A long tape starts in columns of at least its span over 128, a short one
/// exact.
#[test]
fn a_long_tape_starts_merged_by_its_span_alone() {
    for (minutes, starting) in [(4, Fineness::EXACT), (5, Fineness(8)), (14, Fineness(4))] {
        assert_eq!(Fineness::starting(minutes * 60_000), starting, "{minutes}");
    }
    assert_eq!(Fineness::starting(1_800_000), Fineness(2));
}

/// Cut straight into any number of columns, a chunk is what a finer cut of
/// it is once halved to as many.
#[test]
fn a_coarse_cut_is_a_finer_one_halved() {
    let pieces: Vec<Piece> = (0..600_u16)
        .map(|at| {
            piece(
                i64::from(at) % 7,
                1,
                1 + i64::from(at) * 13 % 17,
                at * 49,
                at * 49 + 43,
            )
        })
        .collect();
    let mut halved = super::Columns::of(&pieces, super::FINEST);
    while halved.count > 1 {
        halved.halve(&pieces);
        let straight = super::Columns::of(&pieces, halved.count);
        assert_eq!(straight.stretches(), halved.stretches(), "{}", halved.count);
    }
}

/// Growing, a chunk only gets coarser, and no cut joins two bands across a
/// book that was synchronized again.
#[test]
fn a_growing_chunk_only_gets_coarser_and_no_cut_crosses_a_resync() {
    let pieces: Vec<Piece> = (0..600_u16)
        .map(|at| {
            let row = i64::from(at) * 7 % 11;
            piece(row, 1, 1 + i64::from(at) * 13 % 17, at * 50, at * 50 + 50)
        })
        .collect();
    let mut held = Fineness::EXACT;
    for end in 1..=pieces.len() {
        let (fits, drawn) = cut_to_fit(&pieces[..end], 40, Fineness::EXACT);
        assert!(fits <= held, "{end} pieces: finer again");
        assert!(drawn.is_none_or(|drawn| drawn.len() <= 40), "{end} pieces");
        held = fits;
    }
    assert!(held < Fineness::EXACT);
    let resynced = [piece(1, 1, 5, 0, 1_000), piece(1, 2, 9, 1_500, 2_000)];
    let (_, drawn) = cut_to_fit(&resynced, 100, Fineness(1));
    assert_eq!(drawn.map(|drawn| drawn.len()), Some(2));
}

/// A wall pulled in the open column is not drawn where the book stands: the
/// row shows the size it holds, from when it holds it, whether the book just
/// updated or is carried on to now.
#[test]
fn a_pulled_wall_does_not_stand_at_the_edge() {
    let until_ms = 130_000;
    let mut history = thin_between_walls(400, until_ms);
    let price = WIN_TOUCH - 45;
    let mut id = u64::try_from(until_ms / 100 + 1).unwrap();
    for (at_ms, size) in [(130_100, 90_000), (130_200, 3), (130_900, 40), (131_500, 7)] {
        id += 1;
        let bids = vec![BookLevel::new(price.into(), size.into()).unwrap()];
        let delta = BookDelta::new(id, id, bids, vec![]);
        history.apply_delta(at_ms, &delta).unwrap();
    }
    // Now at the last update, carried past it, and past the chunk's end.
    for now_ms in [131_500, 131_800, 150_400] {
        let mut fold = LaneFold::default();
        let (cells, dropped) = lane(&history, &mut fold, now_ms, prices(0), grouping(1));
        assert!(dropped > 0);
        let edge = timeline(now_ms).locate_in_lane_clamped(131_500).unwrap();
        let mut standing: Vec<Decimal> = (cells.iter())
            .filter(|cell| {
                cell.price_bucket == Decimal::from(price)
                    && !cell.current_book
                    && cell.x1 > edge.normalized
            })
            .map(|cell| cell.quantity)
            .collect();
        standing.dedup();
        let expected = if now_ms > 131_500 {
            vec![7.into()]
        } else {
            vec![]
        };
        assert_eq!(standing, expected, "{now_ms}");
    }
    let row = [
        piece(1, 1, 900, 0, 1_000),
        piece(1, 1, 5, 1_000, 11_000),
        piece(1, 1, 7, 11_000, 12_000),
    ];
    let mut drawn = cut_to_fit(&row, 100, Fineness(1)).1.unwrap();
    assert_eq!(super::merged_ms(&row, &drawn, Fineness(1)), Some(30_000));
    let alone = cut_to_fit(&row[..1], 100, Fineness(8)).1.unwrap();
    assert_eq!(super::merged_ms(&row[..1], &alone, Fineness(8)), None);
    super::stand_at_edge(&row, &mut drawn, 12_000);
    let stretch = |index, from, to| Stretch { index, from, to };
    assert_eq!(drawn, [stretch(0, 0, 11_000), stretch(2, 11_000, 12_000)]);
}

/// With more rows than a chunk's share, the ones nearest the middle of the
/// prices read, where the screen is, stay.
#[test]
fn more_rows_than_the_share_keep_the_middle() {
    let mut rows: Vec<Decimal> = (0..=40)
        .map(|row| (WIN_TOUCH - 200 + 10 * row).into())
        .collect();
    super::keep_middle(&mut rows, 5, prices(0), |row| *row);
    let kept = (-2..=2).map(|row| Decimal::from(WIN_TOUCH + 10 * row));
    assert_eq!(rows, kept.collect::<Vec<_>>());
}
