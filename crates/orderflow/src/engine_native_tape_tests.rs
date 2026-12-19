//! The native tape beside the candles is built exactly as the tape-only pane
//! built it: processing follows the native switch, never the pane's width.
use super::*;
use crate::projection::AggressionPrimitive;
use quantick_engine::{Side, Trade};

fn print(agg_id: u64, timestamp_ms: i64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

/// `native_tape` and `tape_only` set as asked, everything else the WIN tape.
fn engine(native_tape: bool, tape_only: bool) -> BookEngine {
    let mut engine = BookEngine::new("WINV26");
    engine.apply_visual_config(HeatmapConfig {
        show_aggressions: true,
        live_lane: crate::LiveLaneStyle {
            enabled: true,
            show_depth: false,
            show_aggressions: true,
            native_tape,
            tape_only,
            window: crate::LaneWindow::Fixed { ms: 30_000 },
            ..Default::default()
        },
        volume_dots: crate::config::VolumeDotStyle {
            enabled: true,
            ..Default::default()
        },
        ..Default::default()
    });
    for (agg_id, timestamp_ms, price, quantity, side) in [
        (1, 1_000, 90, 1, Side::Buy),
        (2, 5_000, 110, 2, Side::Sell),
        (3, 25_000, 100, 3, Side::Buy),
        (4, 25_040, 100, 5, Side::Sell),
        (5, 30_000, 101, 4, Side::Buy),
    ] {
        engine.record_trade(&print(agg_id, timestamp_ms, price, quantity, side));
    }
    engine
}

/// The visible candles are `closed` and, when on screen, the forming bar.
fn request(closed: Vec<Bar>, partial: Option<Bar>, now_ms: i64) -> ProjectionRequest {
    let on_newest_bar = partial.is_some();
    ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        closed,
        partial,
        lane: true,
        on_newest_bar,
        lane_reference_ms: Some(6_000),
        lane_now_ms: Some(now_ms),
        lane_end_cap_ms: None,
        price_range: (85.0, 115.0),
        dot_zoom: Some(DotZoom {
            native_tape: true,
            tape_window_ms: 100,
            tape_level_ticks: 1,
            candle_level_ticks: 1,
            lane_bars: vec![(24_000, 30_000)],
            tape_lead_share: 0.0,
        }),
    }
}

fn forming() -> Bar {
    let mut partial = Bar::opened_by(&print(3, 24_000, 100, 3, Side::Buy));
    partial.close_time = 30_000;
    partial
}

fn closed() -> Vec<Bar> {
    let mut first = Bar::opened_by(&print(1, 1_000, 90, 1, Side::Buy));
    first.close_time = 4_999;
    let mut second = Bar::opened_by(&print(2, 5_000, 110, 2, Side::Sell));
    second.close_time = 23_999;
    vec![first, second]
}

fn live(frame: &VisibleOrderflow) -> Vec<AggressionPrimitive> {
    frame
        .tape_projection()
        .aggressions
        .iter()
        .filter(|mark| mark.live)
        .cloned()
        .collect()
}

#[test]
fn tick_style_changes_preserve_the_native_tape_seal_and_factual_groups() {
    let mut worker = engine(true, false);
    let input = request(closed(), Some(forming()), 30_000);
    let before = worker.project(&input, SettledAge::Due).unwrap();
    let revision = worker.config_revision;
    let tape = live(&before);
    assert!(!tape.is_empty());
    let mut changed = worker.config.clone();
    changed.volume_dots.tick_bubbles = Some(crate::TickBubbleStyle {
        max_radius: 25.0,
        opacity: 0.8,
        ..crate::TickBubbleStyle::fixed(30.0)
    });
    let mut visible = changed.clone();
    visible
        .volume_dots
        .tick_bubbles
        .as_mut()
        .unwrap()
        .reference_mode = crate::TickReferenceMode::VisibleMax;
    for style in [changed.clone(), visible, changed, worker.config.clone()] {
        worker.apply_visual_config(style);
        let after = worker.project(&input, SettledAge::Due).unwrap();
        assert_eq!(worker.config_revision, revision);
        let before_seal = before
            .projection
            .tape_facts
            .as_ref()
            .unwrap()
            .seal
            .as_ref()
            .unwrap();
        let after_seal = after
            .projection
            .tape_facts
            .as_ref()
            .unwrap()
            .seal
            .as_ref()
            .unwrap();
        assert!(Arc::ptr_eq(&before_seal.lineage, &after_seal.lineage));
        assert_eq!(live(&after), tape);
    }
}

#[test]
fn the_native_tape_beside_the_candles_projects_what_tape_only_projected() {
    let mut tape_only = engine(false, true);
    let mut beside = engine(true, false);
    for clock in [30_000, 30_016, 42_000] {
        let input = request(closed(), Some(forming()), clock);
        let expected = tape_only
            .project(&input, SettledAge::Due)
            .expect("the tape projects");
        let actual = beside
            .project(&input, SettledAge::Due)
            .expect("the tape projects");
        assert_eq!(
            actual.live_edge, expected.live_edge,
            "the native tape runs on the supplied clock"
        );
        assert_eq!(actual.live_edge.map(|edge| edge.now_ms), Some(clock));
        // Each seal names the settings its own tape was folded under.
        let unsealed = |frame: &VisibleOrderflow| {
            let mut projection = (*frame.projection).clone();
            if let Some(facts) = projection.tape_facts.as_mut() {
                Arc::make_mut(facts).seal = None;
            }
            projection
        };
        assert_eq!(unsealed(&actual), unsealed(&expected), "at {clock}");
        assert_eq!(actual.volume_dots, expected.volume_dots);
        assert_eq!(actual.slot_count, expected.slot_count);
    }
    assert!(
        beside
            .project(&request(closed(), Some(forming()), 30_000), SettledAge::Due)
            .unwrap()
            .projection
            .aggressions
            .iter()
            .all(|mark| mark.live),
        "the native tape keys no candle-slot mark"
    );
}

/// Panning the candles into history changes which bars are on screen, and
/// nothing on the tape: its prints, their memberships, their execution
/// coordinates and the prices the axis fits to.
#[test]
fn panning_the_candles_leaves_the_native_tape_unchanged() {
    let mut following = engine(true, false);
    let mut panned = engine(true, false);
    let at_live = following
        .project(&request(closed(), Some(forming()), 30_000), SettledAge::Due)
        .expect("the tape projects");
    let in_history = panned
        .project(
            &request(closed()[..1].to_vec(), None, 30_000),
            SettledAge::Due,
        )
        .expect("the tape projects while the candles look back");
    let tape = live(&at_live);
    assert!(!tape.is_empty());
    let panned_tape = live(&in_history);
    assert_eq!(
        panned_tape.len(),
        tape.len(),
        "no print leaves or joins the tape"
    );
    for (panned, following) in panned_tape.iter().zip(&tape) {
        assert_eq!(panned.agg_ids, following.agg_ids);
        assert_eq!(panned.quantity, following.quantity);
        assert_eq!(panned.buy_quantity, following.buy_quantity);
        assert_eq!(panned.price, following.price);
        assert_eq!(panned.timestamp_quantity, following.timestamp_quantity);
    }
    assert_eq!(
        crate::projection::tape_price_range(&in_history.projection.aggressions),
        crate::projection::tape_price_range(&at_live.projection.aggressions),
        "the shared axis keeps fitting the same tape"
    );
    assert_eq!(
        in_history.projection.tape_facts, at_live.projection.tape_facts,
        "the tape's facts do not depend on the candles on screen"
    );
}

/// However far back the candles are panned, the native tape is the same
/// tape: the live half is cut at the tape's own edge once the candles end
/// before it, so the prints it rebuilds every frame never grow with the pan.
#[test]
fn the_native_tape_does_not_depend_on_how_far_the_candles_pan() {
    for clock in [30_000, 42_000] {
        let mut following = engine(true, false);
        let at_live = following
            .project(&request(closed(), Some(forming()), clock), SettledAge::Due)
            .expect("the tape projects");
        for visible in [1, 2] {
            let mut panned = engine(true, false);
            let in_history = panned
                .project(
                    &request(closed()[..visible].to_vec(), None, clock),
                    SettledAge::Due,
                )
                .expect("the tape projects while the candles look back");
            assert_eq!(
                in_history.projection.tape_facts, at_live.projection.tape_facts,
                "{visible} bars on screen at {clock}"
            );
            let key = |mark: &AggressionPrimitive| {
                (
                    mark.agg_ids.clone(),
                    mark.quantity,
                    mark.buy_quantity,
                    mark.price,
                    mark.timestamp_quantity,
                )
            };
            assert_eq!(
                live(&in_history).iter().map(key).collect::<Vec<_>>(),
                live(&at_live).iter().map(key).collect::<Vec<_>>(),
                "{visible} bars on screen at {clock}"
            );
        }
    }
}

/// Between worker publications the pending tape completes the published
/// frame. That frame's depth map, liquidity events and candle marks are
/// normalized over the bar slice it was built on, so the completed frame
/// keeps that slice's geometry and puts the pending prints in its lane:
/// panning, zooming or a new bar cannot shift or stretch the map behind the
/// candles before the worker republishes, and the tape lands where it would
/// have landed anyway.
#[test]
fn a_pending_tape_keeps_the_published_frames_bar_geometry() {
    let mut worker = engine(true, false);
    let config = worker.config.clone();
    let published = worker
        .project(&request(closed(), Some(forming()), 30_000), SettledAge::Due)
        .expect("the worker publishes");
    let mut pending = crate::projection::PendingTape::default();
    pending.record(&print(6, 30_010, 102, 2, Side::Buy), &config);
    let complete = |request: &ProjectionRequest| {
        VisibleOrderflow::with_pending_tape(&pending, &config, request, Some(&published))
            .expect("the pending tape completes the frame")
    };
    let unchanged = complete(&request(closed(), Some(forming()), 30_016));
    let panned = complete(&request(closed()[..1].to_vec(), None, 30_016));
    let mut shifted = request(closed()[1..].to_vec(), Some(forming()), 30_016);
    shifted.first_bar_index = 1;
    let shifted = complete(&shifted);
    let place = |frame: &VisibleOrderflow| {
        let mut marks: Vec<_> = live(frame)
            .into_iter()
            .map(|mark| (mark.agg_ids.clone(), mark.x, mark.y))
            .collect();
        marks.sort_by(|a, b| a.0.cmp(&b.0));
        marks
    };
    let expected = place(&unchanged);
    assert!(
        expected.iter().any(|(ids, _, _)| ids.contains(&6)),
        "the pending print is on the tape"
    );
    for (frame, why) in [(&panned, "panned"), (&shifted, "shifted by a bar")] {
        assert_eq!(
            (frame.first_bar_index, frame.slot_count),
            (published.first_bar_index, published.slot_count),
            "{why}: the published cells keep the slice they were normalized over"
        );
        assert!(Arc::ptr_eq(
            &frame.projection.cells,
            &published.projection.cells
        ));
        let actual = place(frame);
        assert_eq!(actual.len(), expected.len(), "{why}");
        for ((ids, x, y), (expected_ids, expected_x, expected_y)) in actual.iter().zip(&expected) {
            assert_eq!(ids, expected_ids, "{why}");
            assert!(
                (x - expected_x).abs() < 1e-9,
                "{why}: {x} against {expected_x}"
            );
            assert_eq!(y, expected_y, "{why}");
        }
    }
}
