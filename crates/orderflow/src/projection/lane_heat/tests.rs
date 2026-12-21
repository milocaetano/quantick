use super::*;
use crate::{DisplayGrouping, LiveEdge};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(price.into(), quantity.into()).unwrap()
}

fn fixture() -> LiquidityHistory {
    let mut history = LiquidityHistory::new(crate::HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        max_visible_cells: 3,
        ..crate::HeatmapConfig::default()
    });
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(
                10,
                vec![level(95, 100), level(99, 1)],
                vec![level(101, 1)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    for (id, time, quantity) in [(11, 1_100, 110), (12, 1_200, 120), (13, 1_900, 130)] {
        history
            .apply_delta(
                time,
                &BookDelta::new(id, id, vec![level(95, quantity)], vec![]),
            )
            .unwrap();
    }
    history
}

fn projection(history: &LiquidityHistory) -> (Vec<HeatmapCell>, usize) {
    projection_at(history, 2_000)
}

fn projection_at(history: &LiquidityHistory, now_ms: i64) -> (Vec<HeatmapCell>, usize) {
    let (cells, dropped, _) = lane_at(history, now_ms);
    (cells, dropped)
}

fn lane_at(
    history: &LiquidityHistory,
    now_ms: i64,
) -> (
    Vec<HeatmapCell>,
    usize,
    Option<crate::projection::BookSource>,
) {
    let timeline = BarTimeline::from_bars(
        0,
        &[bar()],
        None,
        Some(LiveEdge {
            reference_ms: 50,
            ..LiveEdge::new(now_ms, 1_000)
        }),
    )
    .with_full_lane_coverage();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, 8.into());
    project_lane_heat(
        history,
        &timeline,
        PriceWindow::new(94.into(), 102.into()).unwrap(),
        grouping,
    )
}

#[test]
fn strongest_wall_cap_omits_confirmed_near_spread_depth_without_a_feed_gap() {
    let history = fixture();
    assert!(history.is_synchronized());
    assert_eq!(history.latest_book_ms(), Some(1_900));
    assert_eq!(history.coverage_gaps().count(), 0);
    let (cells, dropped) = projection(&history);
    assert!(dropped > 0);
    assert!(
        cells
            .iter()
            .all(|cell| cell.price_bucket == Decimal::from(95))
    );
    assert!(
        history
            .runs_intersecting(1_500, 1_900)
            .any(|run| run.price_bucket == Decimal::from(99) && run.quantity == Decimal::ONE)
    );
}

fn bar() -> quantick_engine::Bar {
    quantick_engine::Bar {
        open_time: 1_000,
        close_time: 2_000,
        open: 100.into(),
        high: 101.into(),
        low: 99.into(),
        close: 100.into(),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

#[test]
fn averaged_lane_retains_current_near_spread_depth_and_its_provenance() {
    let mut history = fixture();
    let mut config = history.config().clone();
    config.live_lane.depth_time_averaging = true;
    history.update_config(config).unwrap();
    let (cells, dropped) = projection(&history);
    assert!(dropped > 0, "the cap reports unavoidable omitted history");
    for (side, price) in [
        (crate::RestingSide::Bid, 99),
        (crate::RestingSide::Ask, 101),
    ] {
        let cell = cells
            .iter()
            .find(|cell| cell.side == side && cell.price_bucket == Decimal::from(price))
            .unwrap();
        assert_eq!(cell.quantity, Decimal::ONE);
        assert!(!cell.time_averaged);
        assert!(
            !cell.carried,
            "a book still confirming is the current book, not a carry of it"
        );
    }
}

#[test]
fn current_preview_reads_latest_coherent_quantity_and_excludes_deleted_rows() {
    let mut history = fixture();
    let mut config = history.config().clone();
    config.live_lane.depth_time_averaging = true;
    config.max_visible_cells = 8;
    history.update_config(config).unwrap();
    history
        .apply_delta(
            1_950,
            &BookDelta::new(14, 14, vec![level(99, 0)], vec![level(101, 7)]),
        )
        .unwrap();
    let (cells, _) = projection(&history);
    let preview: Vec<_> = cells
        .iter()
        .filter(|cell| super::super::current_book_preview(cell, true))
        .collect();
    assert!(
        !preview
            .iter()
            .any(|cell| cell.price_bucket == Decimal::from(99))
    );
    let ask = preview
        .iter()
        .find(|cell| cell.price_bucket == Decimal::from(101))
        .unwrap();
    assert_eq!(ask.side, crate::RestingSide::Ask);
    assert_eq!(ask.quantity, Decimal::from(7));
    assert_eq!(history.latest_book_ms(), Some(1_950));
    history.mark_gap(1_975, "transport_closed").unwrap();
    assert!(
        projection(&history)
            .0
            .iter()
            .all(|cell| !super::super::current_book_preview(cell, true))
    );
}

#[test]
fn current_book_ignores_rle_churn_tolerance_and_survives_exact_confirmation() {
    let mut history = fixture();
    let mut config = history.config().clone();
    config.live_lane.depth_time_averaging = true;
    config.max_visible_cells = 32;
    history.update_config(config).unwrap();
    history
        .apply_delta(
            1_950,
            &BookDelta::new(14, 14, vec![level(95, 131)], vec![level(101, 0)]),
        )
        .unwrap();
    assert_eq!(history.book().last_update_id(), Some(14));
    assert_eq!(history.latest_book_ms(), Some(1_950));
    for now_ms in [1_950, 2_000, 2_450] {
        let (cells, _, source) = lane_at(&history, now_ms);
        let current: Vec<_> = cells
            .iter()
            .filter(|cell| super::super::current_book_preview(cell, true))
            .collect();
        let bid = current
            .iter()
            .find(|cell| cell.price_bucket == Decimal::from(95))
            .unwrap();
        assert_eq!(bid.quantity, Decimal::from(131));
        assert_eq!(bid.side, crate::RestingSide::Bid);
        assert_eq!(bid.generation, 1);
        assert_eq!(
            source,
            Some(crate::projection::BookSource {
                generation: 1,
                update_id: Some(14),
                event_ms: 1_950
            })
        );
        assert!(!bid.carried, "{now_ms}: current, never carried");
        assert!(
            !current
                .iter()
                .any(|cell| cell.price_bucket == Decimal::from(101))
        );
    }
    assert!(
        projection_at(&history, 2_451)
            .0
            .iter()
            .all(|cell| !cell.current_book)
    );
    history.mark_gap(2_000, "sequence_gap").unwrap();
    assert!(
        projection_at(&history, 2_050)
            .0
            .iter()
            .all(|cell| !cell.current_book)
    );
}

#[test]
fn first_seen_rows_exclude_unknown_initial_time_for_real_snapshot_coverage_and_grouping() {
    for coverage in [
        BookCoverage::Limited { levels_per_side: 1 },
        BookCoverage::Full,
    ] {
        for multiple in [1, 2] {
            let mut config = crate::HeatmapConfig {
                enabled: true,
                price_grouping: Decimal::ONE,
                max_visible_cells: 8,
                ..Default::default()
            };
            config.live_lane.depth_time_averaging = true;
            let mut history = LiquidityHistory::new(config);
            history
                .install_snapshot(
                    0,
                    1,
                    BookSnapshot::new(10, vec![level(99, 1)], vec![level(101, 1)], coverage),
                )
                .unwrap();
            for i in 0..31 {
                let id = 11 + i as u64;
                history
                    .apply_delta(
                        600 + i * 10,
                        &BookDelta::new(
                            id,
                            id,
                            vec![level(95, if i % 2 == 0 { 10 } else { 20 })],
                            vec![],
                        ),
                    )
                    .unwrap();
            }
            let mut candle = bar();
            candle.open_time = 0;
            candle.close_time = 1_000;
            let timeline = BarTimeline::from_bars(
                0,
                &[candle],
                None,
                Some(LiveEdge {
                    reference_ms: 50,
                    ..LiveEdge::new(1_000, 1_000)
                }),
            )
            .with_full_lane_coverage();
            let grouping = EffectiveGrouping::resolve(
                DisplayGrouping::Multiple(multiple),
                Decimal::ONE,
                8.into(),
            );
            let price = crate::grouping::bucket_for_price(95.into(), grouping);
            let (cells, _, source) = project_lane_heat(
                &history,
                &timeline,
                PriceWindow::new(94.into(), 102.into()).unwrap(),
                grouping,
            );
            assert!(cells.len() <= 8);
            let first = cells
                .iter()
                .filter(|cell| cell.price_bucket == price && cell.time_averaged)
                .min_by(|a, b| a.x0.total_cmp(&b.x0))
                .unwrap();
            assert!(
                (first.x0 - 0.8).abs() < 1e-10,
                "coverage starts at t600: {first:?}"
            );
            assert_eq!(first.quantity, Decimal::from(15));
            let current = cells
                .iter()
                .find(|cell| cell.price_bucket == price && cell.current_book)
                .unwrap();
            assert_eq!(current.quantity, Decimal::from(10));
            assert_eq!(source.unwrap().event_ms, 900);
            assert_eq!(source.unwrap().update_id, Some(41));
        }
    }
}

fn current_rows(cells: &[HeatmapCell]) -> Vec<&HeatmapCell> {
    cells
        .iter()
        .filter(|cell| super::super::current_book_preview(cell, true))
        .collect()
}

/// Symptom 2: a live book reads current in every publication. Its rows'
/// alpha never flips between the confirmation instant and the frames after
/// it, so the strip between the last candle and the tape holds steady.
#[test]
fn a_live_book_holds_one_alpha_between_publications() {
    for averaging in [true, false] {
        let mut history = fixture();
        let mut config = history.config().clone();
        config.live_lane.depth_time_averaging = averaging;
        // Without averaging only the forward preview reads the current book.
        config.live_lane.forward_book_preview = true;
        config.max_visible_cells = 32;
        history.update_config(config).unwrap();
        history
            .apply_delta(1_950, &BookDelta::new(14, 14, vec![level(95, 131)], vec![]))
            .unwrap();
        let mut alphas = Vec::new();
        for now_ms in [1_950, 1_966, 2_000, 2_449] {
            let cells = projection_at(&history, now_ms).0;
            let rows = current_rows(&cells);
            let bid = rows
                .iter()
                .find(|cell| cell.price_bucket == Decimal::from(95))
                .unwrap_or_else(|| panic!("averaging {averaging}, {now_ms}: no current row"));
            assert!(
                !bid.carried,
                "averaging {averaging}, {now_ms}: a current book is not a carry"
            );
            alphas.push(bid.alpha);
        }
        assert!(
            alphas.windows(2).all(|pair| pair[0] == pair[1]),
            "averaging {averaging}: the alpha flipped {alphas:?}"
        );
    }
}

/// A lane that neither averages its depth nor asks for the forward preview
/// reads no current book: the strip between the last candle and the tape
/// stays empty, as the approved WIN tape has it, and the lane keeps its runs.
#[test]
fn a_lane_without_the_forward_preview_reads_no_current_book() {
    let mut history = fixture();
    let mut config = history.config().clone();
    config.max_visible_cells = 32;
    history.update_config(config).unwrap();
    history
        .apply_delta(1_950, &BookDelta::new(14, 14, vec![level(95, 131)], vec![]))
        .unwrap();
    for now_ms in [1_950, 2_000, 2_449] {
        let (cells, _, source) = lane_at(&history, now_ms);
        assert_eq!(source, None, "{now_ms}: a current book source");
        assert!(
            cells.iter().all(|cell| !cell.current_book),
            "{now_ms}: a current row"
        );
        assert!(!cells.is_empty(), "{now_ms}: the lane keeps its runs");
    }
}

/// The current book's top row sums its whole bucket, as the grouped runs
/// beside it do, even when the window's high edge cuts through that bucket.
#[test]
fn the_current_row_sums_its_whole_top_bucket() {
    let mut config = crate::HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        max_visible_cells: 32,
        ..crate::HeatmapConfig::default()
    };
    config.live_lane.depth_time_averaging = true;
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(
                10,
                vec![level(96, 2)],
                vec![level(100, 3), level(101, 4)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    history
        .apply_delta(1_900, &BookDelta::new(11, 11, vec![], vec![]))
        .unwrap();
    let timeline = BarTimeline::from_bars(
        0,
        &[bar()],
        None,
        Some(LiveEdge {
            reference_ms: 50,
            ..LiveEdge::new(2_000, 1_000)
        }),
    )
    .with_full_lane_coverage();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Multiple(2), Decimal::ONE, 8.into());
    assert_eq!(grouping.bucket_width, Decimal::TWO);
    // The high edge, 101, falls inside the top bucket [100, 102).
    let (cells, _, _) = project_lane_heat(
        &history,
        &timeline,
        PriceWindow::new(94.into(), 101.into()).unwrap(),
        grouping,
    );
    let top = current_rows(&cells)
        .into_iter()
        .find(|cell| cell.price_bucket == Decimal::from(100))
        .expect("the top bucket has a current row");
    assert_eq!(top.quantity, Decimal::from(7), "both levels of [100, 102)");
    let lane = cells
        .iter()
        .find(|cell| !cell.current_book && cell.price_bucket == Decimal::from(100))
        .expect("the lane draws the same bucket");
    assert_eq!(lane.quantity, top.quantity, "the strip and the lane agree");
}

/// On a lane that asks for the forward preview, the strip between the last
/// candle and the tape previews the current book with depth averaging off
/// too. Its rows claim no lane time — the lane's own runs carry the book to
/// the live edge — so they stand at the live edge, for the preview alone.
#[test]
fn the_current_book_is_previewed_without_averaging() {
    let mut history = fixture();
    let mut config = history.config().clone();
    config.live_lane.forward_book_preview = true;
    config.max_visible_cells = 32;
    history.update_config(config).unwrap();
    history
        .apply_delta(
            1_950,
            &BookDelta::new(14, 14, vec![level(95, 131)], vec![level(101, 0)]),
        )
        .unwrap();
    let cells = projection_at(&history, 2_000).0;
    let rows = current_rows(&cells);
    let bid = rows
        .iter()
        .find(|cell| cell.price_bucket == Decimal::from(95))
        .expect("the current book is previewed");
    assert_eq!(bid.quantity, Decimal::from(131));
    assert!(!bid.time_averaged);
    assert!((bid.x0 - 1.0).abs() < 1e-12 && (bid.x1 - 1.0).abs() < 1e-12);
    assert!(
        !rows
            .iter()
            .any(|cell| cell.price_bucket == Decimal::from(101)),
        "a deleted level has no current row"
    );
    assert!(
        cells
            .iter()
            .any(|cell| cell.carried && cell.price_bucket == Decimal::from(95)),
        "the lane still carries its own runs to the edge"
    );
}

/// #6: with depth averaging on and a book that has stopped changing, the
/// requests of consecutive frames average the same history into the same
/// cells as the clock advances: no bin edge moves with `now`.
#[test]
fn a_static_book_averages_identically_as_the_clock_advances() {
    let mut config = crate::HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        max_visible_cells: 24,
        ..crate::HeatmapConfig::default()
    };
    config.live_lane.depth_time_averaging = true;
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            0,
            1,
            BookSnapshot::new(
                10,
                vec![level(95, 10), level(96, 10), level(97, 10)],
                vec![level(101, 10), level(102, 10)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    // Every level flips between two sizes on its own beat for a minute, so
    // the lane holds far more runs than the cap and must average.
    for step in 1..600_i64 {
        let id = 10 + u64::try_from(step).unwrap();
        let size = |price: i64| {
            level(
                price,
                if (step / (price % 5 + 1)) % 2 == 0 {
                    10
                } else {
                    40
                },
            )
        };
        history
            .apply_delta(
                step * 100,
                &BookDelta::new(
                    id,
                    id,
                    vec![size(95), size(96), size(97)],
                    vec![size(101), size(102)],
                ),
            )
            .unwrap();
    }
    assert_eq!(history.latest_book_ms(), Some(59_900));
    let averaged = |now_ms: i64| {
        let timeline = BarTimeline::from_bars(
            0,
            &[quantick_engine::Bar {
                open_time: 0,
                close_time: 60_000,
                ..bar()
            }],
            None,
            Some(LiveEdge {
                reference_ms: 50,
                ..LiveEdge::new(now_ms, 60_000)
            }),
        )
        .with_full_lane_coverage();
        let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, 8.into());
        let (cells, _, _) = project_lane_heat(
            &history,
            &timeline,
            PriceWindow::new(94.into(), 103.into()).unwrap(),
            grouping,
        );
        let mut averaged: Vec<_> = cells
            .iter()
            .filter(|cell| cell.time_averaged)
            .map(|cell| (cell.side, cell.price_bucket, cell.quantity))
            .collect();
        averaged.sort();
        averaged
    };
    // The lane's oldest instant walks from 1 ms to 81 ms: inside one bin of
    // any width, so the same bins must come back with the same means.
    let first = averaged(60_001);
    assert!(!first.is_empty(), "the lane averages its history");
    for frame in 1..=5 {
        assert_eq!(
            averaged(60_001 + frame * 16),
            first,
            "frame {frame}: the averaged depth shimmered"
        );
    }
}

/// Review round 1 #8: the current rows are read from the book once per book
/// update, grouping and price window, not on every request: a frame over an
/// unchanged book scans nothing.
#[test]
fn an_unchanged_book_is_read_once() {
    let mut config = crate::HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        ..crate::HeatmapConfig::default()
    };
    config.live_lane.forward_book_preview = true;
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(
                10,
                vec![level(95, 100), level(99, 1)],
                vec![level(101, 1)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    let timeline = BarTimeline::from_bars(
        0,
        &[bar()],
        None,
        Some(LiveEdge {
            reference_ms: 50,
            ..LiveEdge::new(1_100, 1_000)
        }),
    )
    .with_full_lane_coverage();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, 8.into());
    let wide = PriceWindow::new(94.into(), 102.into()).unwrap();
    let lane = |history: &LiquidityHistory, fold: &mut LaneFold, prices| {
        let (cells, _, _) = project_lane_heat_scaled(history, &timeline, prices, grouping, fold);
        cells
            .into_iter()
            .filter(|cell| cell.current_book)
            .map(|cell| (cell.price_bucket, cell.quantity))
            .collect::<Vec<_>>()
    };
    let mut fold = LaneFold::default();
    let first = lane(&history, &mut fold, wide);
    assert!(first.contains(&(Decimal::from(95), Decimal::from(100))));
    assert_eq!(lane(&history, &mut fold, wide), first);
    assert_eq!(fold.current_scans(), 1, "an unchanged book is read once");

    history
        .apply_delta(
            1_050,
            &BookDelta::new(11, 11, vec![level(95, 7)], Vec::new()),
        )
        .unwrap();
    let updated = lane(&history, &mut fold, wide);
    assert_eq!(fold.current_scans(), 2, "an update is read");
    assert!(updated.contains(&(Decimal::from(95), Decimal::from(7))));
    let narrow = PriceWindow::new(96.into(), 102.into()).unwrap();
    let narrowed = lane(&history, &mut fold, narrow);
    assert_eq!(fold.current_scans(), 3, "another window is read");
    assert!(
        !narrowed
            .iter()
            .any(|(bucket, _)| *bucket == Decimal::from(95))
    );
}

/// The averaged lane slides with the clock: a level that only rested keeps
/// the colour of the scale in force when it began, however far its window's
/// start has moved past a change of the scale, and a lane folded once and
/// kept colours as one folded afresh from the window's start. Rows are the
/// lane, averaged or exact, and the grouping: native, and two levels a row,
/// where a wall that left dates the row by the level still standing.
#[test]
fn a_sliding_lane_never_recolours_a_level_that_only_rested() {
    use crate::history::fixtures::{WIN_ASKS, WIN_BIDS, WIN_TOUCH, win_snapshot};
    // Forty seconds on, twenty bid levels hold sixteen times their size and
    // leave twenty seconds later; the first is odd, so two rows of two
    // levels hold a wall and a level that stays. The book ticks every second.
    let walls = |times: u32| -> Vec<BookLevel> {
        (21..41)
            .map(|index| {
                level(
                    WIN_TOUCH - 5 * index as i64,
                    i64::from(WIN_BIDS[index] * times),
                )
            })
            .collect()
    };
    let book = |averaging: bool| {
        let mut config = crate::HeatmapConfig {
            enabled: true,
            price_grouping: 5.into(),
            ..crate::HeatmapConfig::default()
        };
        config.live_lane.depth_time_averaging = averaging;
        let mut history = LiquidityHistory::new(config);
        history
            .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
            .unwrap();
        for (id, at_ms) in (2_u64..).zip((40_000..=100_000).step_by(1_000)) {
            let bids = match at_ms {
                40_000 => walls(16),
                60_000 => walls(0),
                _ => vec![],
            };
            history
                .apply_delta(at_ms, &BookDelta::new(id, id, bids, vec![]))
                .unwrap();
        }
        history
    };
    let history = book(true);
    let before = history.heat_scale_at(0).unwrap();
    assert_ne!(
        history.heat_scale_at(100_000),
        Some(before),
        "the walls move the scale"
    );
    let walled =
        |price: Decimal| (21..41).any(|index| price == Decimal::from(WIN_TOUCH - 5 * index));
    for (rows, averaging, multiple) in [
        ("averaged native", true, 1),
        ("averaged two levels", true, 2),
        ("exact native", false, 1),
        ("exact two levels", false, 2),
    ] {
        let history = book(averaging);
        let grouping =
            EffectiveGrouping::resolve(DisplayGrouping::Multiple(multiple), 5.into(), 800.into());
        let mut kept = LaneFold::default();
        for now_ms in (50_000..=100_000).step_by(2_500) {
            let timeline = BarTimeline::from_bars(
                0,
                &[quantick_engine::Bar {
                    open_time: 0,
                    close_time: 100_000,
                    ..bar()
                }],
                None,
                Some(LiveEdge {
                    reference_ms: 50,
                    ..LiveEdge::new(now_ms, 30_000)
                }),
            )
            .with_full_lane_coverage();
            let lane = |fold: &mut LaneFold| {
                project_lane_heat_scaled(
                    &history,
                    &timeline,
                    PriceWindow::new(99_600.into(), 100_400.into()).unwrap(),
                    grouping,
                    fold,
                )
                .0
            };
            let cells = lane(&mut kept);
            assert_eq!(
                cells,
                lane(&mut LaneFold::default()),
                "{rows} {now_ms}: refolded"
            );
            assert!(
                !cells.is_empty(),
                "{rows} {now_ms}: the lane shows the book"
            );
            if multiple > 1 {
                continue;
            }
            for cell in cells.iter().filter(|cell| {
                !cell.current_book && !(cell.side == BookSide::Bid && walled(cell.price_bucket))
            }) {
                let peak = rust_decimal::prelude::ToPrimitive::to_f64(&cell.quantity).unwrap();
                assert_eq!(
                    cell.intensity,
                    before.intensity(peak),
                    "{now_ms}: {cell:?} recoloured by the sliding window"
                );
            }
        }
    }
}

/// Past the cap, a held run keeps its rows and colour from the last pass
/// only while what they are read from stands: a pass over another window
/// places them again, as a fresh lane does.
#[test]
fn a_capped_lane_places_its_runs_again_when_their_rows_or_colour_move() {
    let history = fixture();
    let timeline = BarTimeline::from_bars(
        0,
        &[bar()],
        None,
        Some(LiveEdge {
            reference_ms: 50,
            ..LiveEdge::new(2_000, 1_000)
        }),
    )
    .with_full_lane_coverage();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, 8.into());
    let lane = |fold: &mut LaneFold, low: i64| {
        let prices = PriceWindow::new(low.into(), 102.into()).unwrap();
        project_lane_heat_scaled(&history, &timeline, prices, grouping, fold)
    };
    let first = 94;
    for (case, next) in [("the same pass", first), ("another price window", 98)] {
        let mut kept = LaneFold::default();
        let before = lane(&mut kept, first);
        let (cells, dropped, _) = lane(&mut kept, next);
        assert!(dropped > 0, "{case}: the lane is past its cap");
        let (fresh, fresh_dropped, _) = lane(&mut LaneFold::default(), next);
        assert_eq!(
            (&cells, dropped),
            (&fresh, fresh_dropped),
            "{case}: the kept fold places what a fresh one does"
        );
        assert_eq!(
            cells == before.0,
            next == first,
            "{case}: whether the bands moved"
        );
    }
}

/// A book stamped at the lane's edge has no carry of its own: its open
/// levels carry a band of no width at the edge, which the painter runs on to
/// NOW, while a level that update closed carries nothing.
#[test]
fn a_book_stamped_at_the_edge_carries_only_its_open_levels() {
    let mut history = fixture();
    history
        .apply_delta(2_000, &BookDelta::new(14, 14, vec![level(99, 0)], vec![]))
        .unwrap();
    let (cells, _) = projection_at(&history, 2_000);
    let carried: Vec<Decimal> = cells
        .iter()
        .filter(|cell| cell.carried)
        .inspect(|cell| assert_eq!((cell.x0, cell.x1), (1.0, 1.0), "at the edge: {cell:?}"))
        .map(|cell| cell.price_bucket)
        .collect();
    assert_eq!(
        carried,
        [Decimal::from(95), Decimal::from(101)],
        "the open levels"
    );
}
