//! Regressions consuming a real worker publication without rebuilding it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

use std::sync::Arc;

use quantick_engine::Bar;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use rust_decimal::Decimal;

use crate::engine::{ProjectionRequest, VisibleOrderflow};
use crate::pane_tape::PaneTape;
use crate::projection::{
    CellHitContext, FlowCellHit, current_book_preview, depth_caption, project_live, project_settled,
};
use crate::{BarTimeline, HeatmapConfig, LiquidityHistory, LiveEdge, PriceWindow};

fn fixture(native: bool) -> (HeatmapConfig, LiquidityHistory, ProjectionRequest) {
    let mut config = HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        ..Default::default()
    };
    config.live_lane.enabled = true;
    config.live_lane.depth_time_averaging = true;
    config.live_lane.native_tape = native;
    config.volume_dots.enabled = true;
    let level = |price| BookLevel::new(price, Decimal::ONE).unwrap();
    let mut history = LiquidityHistory::new(config.clone());
    history
        .install_snapshot(
            0,
            1,
            BookSnapshot::new(
                10,
                vec![level(99.into())],
                vec![level(101.into())],
                BookCoverage::Limited { levels_per_side: 1 },
            ),
        )
        .unwrap();
    history
        .apply_delta(900, &BookDelta::new(11, 11, vec![], vec![]))
        .unwrap();
    let bar = Bar {
        open_time: 0,
        close_time: 1_000,
        open: 100.into(),
        high: 101.into(),
        low: 99.into(),
        close: 100.into(),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    };
    let request = ProjectionRequest {
        timeline_revision: 1,
        first_bar_index: 0,
        closed: vec![bar],
        partial: None,
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: Some(50),
        lane_now_ms: Some(1_000),
        lane_end_cap_ms: None,
        price_range: (94.0, 102.0),
        dot_zoom: Some(crate::projection::DotZoom {
            native_tape: native,
            tape_window_ms: crate::projection::DOT_WINDOW_LADDER_MS[0],
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: Vec::new(),
            tape_lead_share: 0.0,
        }),
    };
    (config, history, request)
}

fn publish(history: &LiquidityHistory, request: &ProjectionRequest) -> Arc<VisibleOrderflow> {
    let edge = LiveEdge {
        now_ms: 1_000,
        window_ms: 1_000,
        reference_ms: 50,
        on_newest_bar: true,
    };
    let timeline =
        BarTimeline::from_bars(0, &request.closed, None, Some(edge)).with_full_lane_coverage();
    let prices = PriceWindow::new(94.into(), 102.into()).unwrap();
    let dots = crate::projection::VolumeDots::resolve(
        request.dot_zoom.as_ref().unwrap(),
        &request.closed,
        None,
    );
    let settled = project_settled(history, &timeline, prices, Some(&dots));
    let live = project_live(history, &timeline, prices, &settled, Some(&dots));
    let mut projection = settled.with_live(live, history.config());
    if let Some(facts) = projection.tape_facts.as_mut() {
        crate::projection::seal_tape(
            Arc::make_mut(facts),
            None,
            crate::projection::SealInputs {
                revision: 1,
                window_ms: dots.tape_window_ms,
                native_width: Decimal::ONE,
                seal_from_ms: Some(900),
                lane_from_ms: timeline.lane_start_ms(),
                recorded: 0,
            },
        );
    }
    Arc::new(VisibleOrderflow {
        projection: Arc::new(projection),
        first_bar_index: 0,
        slot_count: timeline.region_count(),
        live_edge: Some(edge),
        on_newest_bar: true,
        volume_dots: None,
        tape_overlay: None,
        current_book_live: true,
    })
}

#[test]
fn delayed_publication_expires_shared_preview_policy_at_market_clock_boundary() {
    for pending in [false, true] {
        let (config, history, mut request) = fixture(true);
        let published = publish(&history, &request);
        let mut pane = PaneTape::default();
        if pending {
            pane.record(
                &quantick_engine::Trade {
                    agg_id: 1,
                    timestamp_ms: 1_000,
                    price: 100.into(),
                    quantity: Decimal::ONE,
                    side: quantick_engine::Side::Buy,
                },
                &config,
            );
        }
        for (now_ms, fresh) in [(1_400, true), (1_401, false), (2_000, false), (1_400, true)] {
            request.lane_now_ms = Some(now_ms);
            let frame = pane
                .complete_frame(&config, &request, Some(&published))
                .unwrap();
            if pending {
                assert!(
                    frame.tape_overlay.is_some(),
                    "exercise the cached overlay fast path"
                );
            }
            assert_eq!(previews(&frame), fresh);
            assert_eq!(
                depth_caption(&frame.projection.cells, frame.current_book_live)
                    .is_some_and(|caption| caption.contains("current book preview")
                        || caption.contains("Current book preview")),
                fresh
            );
            assert_eq!(
                frame.projection.current_book, published.projection.current_book,
                "the source survives expiry"
            );
            for original in published
                .projection
                .cells
                .iter()
                .filter(|cell| cell.current_book)
            {
                let cell = frame
                    .projection
                    .cells
                    .iter()
                    .find(|cell| cell.current_book && cell.price_bucket == original.price_bucket)
                    .unwrap();
                assert_eq!(cell, original, "expiry never touches a cell");
                let hit = FlowCellHit::from_cell(
                    cell,
                    Decimal::ONE,
                    CellHitContext {
                        first_bar_index: 0,
                        slot_count: frame.slot_count,
                        has_lane: true,
                        held_tape_end_ms: None,
                        held: false,
                        current_book_preview: current_book_preview(cell, frame.current_book_live),
                        current_book_source: frame.projection.current_book,
                    },
                )
                .unwrap();
                assert_eq!(hit.current_book_preview, fresh);
                assert_eq!(hit.current_book_source, published.projection.current_book);
            }
            for cell in published
                .projection
                .cells
                .iter()
                .filter(|cell| !cell.current_book)
            {
                assert!(
                    frame.projection.cells.contains(cell),
                    "observed history survives expiry"
                );
            }
        }
    }
}

#[test]
fn gap_publication_replaces_cached_preview_without_relabelling_its_source() {
    let (config, mut history, mut request) = fixture(true);
    let published = publish(&history, &request);
    let mut pane = PaneTape::default();
    assert!(previews(
        &pane
            .complete_frame(&config, &request, Some(&published))
            .unwrap()
    ));
    history.mark_gap(950, "sequence_gap").unwrap();
    let gapped = publish(&history, &request);
    request.lane_now_ms = Some(1_100);
    let frame = pane
        .complete_frame(&config, &request, Some(&gapped))
        .unwrap();
    assert!(!previews(&frame));
    assert_eq!(frame.projection.current_book, None, "a gap reads no book");
    assert!(!frame.projection.gaps.is_empty());
}

#[test]
fn supplied_monotonic_clock_expires_and_reuses_the_cached_read_model() {
    let (config, history, mut request) = fixture(true);
    let published = publish(&history, &request);
    let mut pane = PaneTape::default();
    request.lane_now_ms = None;
    pane.follow_live(true, Some(900), 10_000);
    pane.follow_live(true, Some(900), 10_501);
    let expired = pane
        .complete_frame(&config, &request, Some(&published))
        .unwrap();
    assert!(!expired.current_book_live);
    assert!(!previews(&expired));
    let again = pane
        .complete_frame(&config, &request, Some(&published))
        .unwrap();
    assert!(
        Arc::ptr_eq(&expired, &again),
        "a publication is relabelled once"
    );
    assert!(
        published.current_book_live && previews(&published),
        "the worker publication stays immutable"
    );
}

#[test]
fn ordinary_preview_expires_on_market_and_elapsed_time_without_moving_lane_geometry() {
    for pending in [false, true] {
        let (config, history, mut request) = fixture(false);
        request.lane_now_ms = None;
        request.dot_zoom.as_mut().unwrap().native_tape = false;
        let published = publish(&history, &request);
        let mut pane = PaneTape::default();
        if pending {
            pane.record(
                &quantick_engine::Trade {
                    agg_id: 1,
                    timestamp_ms: 1_000,
                    price: 100.into(),
                    quantity: Decimal::ONE,
                    side: quantick_engine::Side::Buy,
                },
                &config,
            );
        }
        for (applied, monotonic, fresh) in [
            (1_000, 10_000, true),
            (1_000, 10_400, true),
            (1_000, 10_401, false),
            (2_000, 10_401, false),
        ] {
            request.closed[0].close_time = applied;
            pane.follow_live(false, Some(applied), monotonic);
            assert_eq!(pane.lane_now_ms(false), None);
            let frame = pane
                .complete_frame(&config, &request, Some(&published))
                .unwrap();
            assert_eq!(previews(&frame), fresh);
            assert!(
                Arc::ptr_eq(&frame.projection, &published.projection),
                "only current eligibility changes"
            );
            let again = pane
                .complete_frame(&config, &request, Some(&published))
                .unwrap();
            assert!(
                Arc::ptr_eq(&frame, &again),
                "ordinary cached frames are reused"
            );
        }
    }
}

#[test]
fn ordinary_preview_replay_clamps_rewinds_and_resets_source_clock() {
    let (config, history, mut request) = fixture(false);
    request.lane_now_ms = None;
    let published = publish(&history, &request);
    let mut pane = PaneTape::default();
    for (position, applied, next, fresh) in [
        (2_000, 1_000, Some(1_400), true),
        (2_000, 1_000, Some(1_401), false),
        (1_400, 1_000, None, true),
        (1_000, 2_000, None, false),
    ] {
        pane.follow_replay(false, position, Some(applied), next);
        assert_eq!(pane.lane_now_ms(false), None);
        let frame = pane
            .complete_frame(&config, &request, Some(&published))
            .unwrap();
        assert_eq!(previews(&frame), fresh);
    }
    pane.reset_clock();
    pane.follow_live(false, Some(1_000), 50_000);
    assert!(Arc::ptr_eq(
        &published,
        &pane
            .complete_frame(&config, &request, Some(&published))
            .unwrap()
    ));
    pane.follow_live(false, None, 60_000);
    pane.follow_live(false, Some(1_000), 70_000);
    assert!(Arc::ptr_eq(
        &published,
        &pane
            .complete_frame(&config, &request, Some(&published))
            .unwrap()
    ));
}

/// Whether `frame` previews the book in the strip between the last candle
/// and the tape.
fn previews(frame: &VisibleOrderflow) -> bool {
    frame
        .projection
        .cells
        .iter()
        .any(|cell| current_book_preview(cell, frame.current_book_live))
}

/// A book stamped ahead of the pane's trade-anchored clock is the newest
/// book there is: current, never expired, however far the clock trails it.
#[test]
fn a_book_stamped_ahead_of_the_clock_is_current() {
    let (config, history, mut request) = fixture(true);
    let published = publish(&history, &request);
    let mut pane = PaneTape::default();
    for (now_ms, current) in [
        (895, true),
        (0, true),
        (900, true),
        (1_400, true),
        (1_401, false),
    ] {
        request.lane_now_ms = Some(now_ms);
        let frame = pane
            .complete_frame(&config, &request, Some(&published))
            .unwrap();
        assert_eq!(previews(&frame), current, "pane clock {now_ms}");
    }
}

/// Expiring the preview is a verdict on the frame, never a copy of it: the
/// pane's frame shares the publication's projection, cells and all.
#[test]
fn an_expired_preview_shares_the_published_projection() {
    let (config, history, mut request) = fixture(true);
    let published = publish(&history, &request);
    let mut pane = PaneTape::default();
    request.lane_now_ms = Some(2_000);
    let frame = pane
        .complete_frame(&config, &request, Some(&published))
        .unwrap();
    assert!(!previews(&frame), "the book stopped confirming");
    assert!(
        Arc::ptr_eq(&frame.projection, &published.projection),
        "nothing of the publication is copied"
    );
}

fn trade(agg_id: u64, timestamp_ms: i64, price: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id,
        timestamp_ms,
        price: price.into(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

/// What the worker publishes for `fixture(native)` after prints at 99, 101 and 100 (850 to 950 ms), its tape held
/// at `tape_end_ms`.
fn worker_publication(native: bool, tape_end_ms: Option<i64>) -> crate::engine::BookPublished {
    let (mut config, _, request) = fixture(native);
    config.show_aggressions = true;
    config.live_lane.show_aggressions = true;
    let mut engine = crate::engine::BookEngine::new("TEST");
    engine.apply_visual_config(config);
    for (agg_id, price) in [(1, 99), (2, 101), (3, 100)] {
        engine.record_trade(&trade(
            agg_id,
            800 + i64::try_from(agg_id).unwrap() * 50,
            price,
        ));
    }
    engine.set_tape_end(tape_end_ms);
    engine.project_at(&request, std::time::Instant::now());
    engine.published()
}

fn receipt(epoch: u64, through_ordinal: u64) -> Option<crate::book_worker::TapeFrameReceipt> {
    Some(crate::book_worker::TapeFrameReceipt {
        epoch,
        through_ordinal,
        protected_from_ms: None,
    })
}

fn publication(
    tape_receipt: Option<crate::book_worker::TapeFrameReceipt>,
) -> crate::book_worker::BookPublication {
    let (_, history, request) = fixture(true);
    let mut book = worker_publication(true, Some(950));
    book.frame = Some(publish(&history, &request));
    crate::book_worker::BookPublication { book, tape_receipt }
}

#[test]
fn a_receipt_for_this_epoch_acknowledges_its_prints_and_keeps_the_frame() {
    let (config, ..) = fixture(true);
    let mut pane = PaneTape::default();
    let first = pane.record(&trade(1, 900, 100), &config);
    pane.record(&trade(2, 950, 100), &config);
    let epoch = pane.pending().epoch();
    let book = pane.admit(publication(receipt(epoch, first.ordinal)));
    assert!(book.frame.is_some());
    assert!(book.past_tape.is_some());
    assert_eq!(pane.pending().len(), 1, "the print after the receipt stays");
}

#[test]
fn a_receipt_from_another_epoch_or_none_drops_frame_and_past_tape() {
    let (config, ..) = fixture(true);
    for (row, other_epoch) in [("none", None), ("another epoch", Some(1))] {
        let mut pane = PaneTape::default();
        let print = pane.record(&trade(1, 900, 100), &config);
        let tape_receipt =
            other_epoch.and_then(|offset| receipt(pane.pending().epoch() + offset, print.ordinal));
        let book = pane.admit(publication(tape_receipt));
        assert!(book.frame.is_none(), "{row}");
        assert!(book.past_tape.is_none(), "{row}");
        assert_eq!(pane.pending().len(), 1, "{row}: nothing is acknowledged");
    }
}

#[test]
fn the_lane_end_is_the_native_clock_else_the_published_edge_under_the_hold_cap() {
    const HOLD: crate::tape_clock::TapeHold = crate::tape_clock::TapeHold {
        last_print_ms: 100_000,
        window_ms: 15_000,
    };
    let rows = [
        ("native clock", true, None, Some(200_000), Some(160_000)),
        ("no native tape", false, None, Some(200_000), Some(200_000)),
        ("held edge", false, Some(HOLD), Some(200_000), Some(106_750)),
        (
            "edge under the cap",
            false,
            Some(HOLD),
            Some(105_000),
            Some(105_000),
        ),
        ("nothing published", false, None, None, None),
    ];
    for (row, native, hold, published, expected) in rows {
        let mut pane = PaneTape::default();
        pane.follow_live(native, Some(100_000), 0);
        pane.follow_live(native, Some(100_000), 60_000);
        pane.set_hold(hold);
        assert_eq!(pane.live_end_ms(native, published), expected, "{row}");
    }
}

#[test]
fn an_immediate_tape_ranges_over_pending_and_retained_prints() {
    let (config, ..) = fixture(true);
    assert!(config.immediate_tape());
    let mut pane = PaneTape::default();
    pane.record(&trade(1, 900, 99), &config);
    pane.record(&trade(2, 950, 103), &config);
    pane.follow_live(true, Some(950), 0);
    pane.follow_live(true, Some(950), 50);
    let window_ms = config.lane_window_ms(crate::engine::PENDING_LANE_REFERENCE_MS);
    let mut asked = Vec::new();
    let range = pane.price_range(&config, None, None, |now_ms, window| {
        asked.push((now_ms, window));
        Some((90.0, 95.0))
    });
    assert_eq!(range, Some((90.0, 103.0)));
    assert_eq!(
        asked,
        [(1_000, window_ms)],
        "asked once, on the lane's clock"
    );
}

#[test]
fn the_retained_range_is_not_asked_without_a_lane_clock() {
    let (config, ..) = fixture(true);
    let mut pane = PaneTape::default();
    pane.record(&trade(1, 900, 99), &config);
    pane.record(&trade(2, 950, 103), &config);
    let mut asked = 0;
    let range = pane.price_range(&config, None, None, |_, _| {
        asked += 1;
        Some((90.0, 95.0))
    });
    assert_eq!(range, Some((99.0, 103.0)));
    assert_eq!(asked, 0);
}

#[test]
fn a_worker_tape_ranges_over_the_published_aggressions() {
    let (config, ..) = fixture(false);
    assert!(!config.immediate_tape());
    let book = worker_publication(false, None);
    let frame = book.frame.expect("the worker projected");
    let range = PaneTape::default().price_range(&config, None, Some(&frame), |_, _| {
        unreachable!("a worker tape keeps no retained prints here")
    });
    assert_eq!(
        range,
        Some((100.0, 101.0)),
        "the lane's marks: the 850 ms print is not on the tape"
    );
}

#[test]
fn a_held_past_tape_ranges_alone() {
    let (config, ..) = fixture(true);
    let past = worker_publication(true, Some(950))
        .past_tape
        .expect("a past window was asked for");
    let mut pane = PaneTape::default();
    pane.record(&trade(1, 900, 120), &config);
    pane.follow_live(true, Some(950), 50);
    let range = pane.price_range(&config, Some(&past), None, |_, _| {
        unreachable!("a held tape decides alone")
    });
    assert_eq!(range, Some((99.0, 101.0)));
}
