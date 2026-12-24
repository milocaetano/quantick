//! The live lane's marks: the divider, the live-time line, the price path,
//! the held tape's edge and the feed gaps it crosses.

use quantick_appearance::scene::ScenePrim;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{
    BboPath, MarketTransform, PriceWindow, TapeHorizontalGeometry,
};
use quantick_orderflow::{
    DisplayGrouping, EffectiveGrouping, HeatmapCell, HeatmapProjection, LiveEdge, LiveLaneStyle,
    RestingSide,
};
use rust_decimal::Decimal;
use std::sync::Arc;

use super::bbo_lines::{BboFade, BboView, bbo_lines};
use super::context::RenderContext;
use super::heatmap::FlowFrame;
use super::lane::{
    FEED_GAP_LABEL, averaged_book_label, feed_gap_marks, live_lane_marks, past_tape_edge, tape_path,
};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::viewport::Viewport;

fn chart(width: f32, height: f32) -> FlowRect {
    FlowRect::from_corners((0.0, 0.0), (width, height))
}

fn projection() -> HeatmapProjection {
    HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    )
}

fn segments(prims: &[ScenePrim]) -> usize {
    prims
        .iter()
        .filter(|prim| matches!(prim, ScenePrim::Segment(..)))
        .count()
}

/// Averaged levels are named on the tape; exact ones, and a tape drawing no
/// book, say nothing.
#[test]
fn only_a_tape_drawing_averaged_levels_says_so() {
    let viewport = Viewport::new();
    let band = HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::from(99),
        quantity: Decimal::from(5),
        x0: 0.8,
        x1: 1.0,
        y0: 0.4,
        y1: 0.5,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: true,
        current_book: false,
        lead_span: None,
    };
    for (averaging, depth, bands, says) in [
        (true, true, vec![band.clone()], true),
        (true, true, vec![], false),
        (false, true, vec![band.clone()], false),
        (true, false, vec![band], false),
    ] {
        let mut projection = projection();
        projection.cells = Arc::new(bands);
        let style = OrderflowRenderStyle {
            lane_depth_layer: depth,
            live_lane: LiveLaneStyle {
                depth_time_averaging: averaging,
                ..LiveLaneStyle::default()
            },
            ..OrderflowRenderStyle::default()
        };
        let said = averaged_book_label(FlowFrame {
            projection: &projection,
            layout: ProjectedLayout::new(chart(1000.0, 100.0), &viewport, 4, 0, 4, 5.0),
            style: &style,
            now_ms: None,
        });
        assert_eq!(said.is_some(), says, "averaging {averaging}, book {depth}");
    }
}

/// A tape past its cell cap says how coarse its book is drawn, live and
/// held, while it draws it.
#[test]
fn a_tape_whose_book_was_merged_says_its_column() {
    let viewport = Viewport::new();
    let past = "past · double-click for live";
    let merged = "L2 largest per 3.8 s";
    let both = format!("{past} · {merged}");
    for (depth, column_ms, live, held) in [
        (true, Some(3_750), Some(merged), both.as_str()),
        (true, None, None, past),
        (false, Some(3_750), None, past),
    ] {
        let mut projection = projection();
        projection.heat_column_ms = column_ms;
        let style = OrderflowRenderStyle {
            lane_depth_layer: depth,
            ..OrderflowRenderStyle::default()
        };
        let frame = || FlowFrame {
            projection: &projection,
            layout: ProjectedLayout::new(chart(1000.0, 100.0), &viewport, 4, 0, 4, 5.0),
            style: &style,
            now_ms: None,
        };
        let text = |prims: Vec<ScenePrim>| match prims.into_iter().next() {
            Some(ScenePrim::Text(run)) => Some(run.text),
            _ => None,
        };
        let said = averaged_book_label(frame()).and_then(|layer| text(layer.prims));
        assert_eq!(said.as_deref(), live);
        let edge = past_tape_edge(frame(), Some(LiveEdge::new(60_000, 60_000)), Some(None));
        assert_eq!(
            edge.and_then(|layer| text(layer.prims)).as_deref(),
            Some(held)
        );
    }
}

/// Layout owns the boundary; only the time marker needs a live edge.
#[test]
fn the_lane_marks_need_a_lane_and_permission_but_keep_the_offline_boundary() {
    let viewport = Viewport::new();
    let area = chart(1000.0, 100.0);
    let style = OrderflowRenderStyle::default();
    let mut live = projection();
    live.live_now_x = Some(0.95);
    let marks = |projection: &HeatmapProjection, lane: f32, style: &OrderflowRenderStyle| {
        let layout = ProjectedLayout::new(area, &viewport, 4, 0, 4, lane);
        let frame = FlowFrame {
            projection,
            layout,
            style,
            now_ms: None,
        };
        live_lane_marks(frame).map_or(0, |scene| segments(&scene.prims))
    };
    let drawn = marks(&live, 5.0, &style);
    assert!(
        drawn >= 2,
        "both the boundary and the live-time line draw: {drawn}"
    );

    // No live edge: keep the requested boundary without inventing market time.
    let mut settled = live.clone();
    settled.live_now_x = None;
    assert_eq!(
        marks(&settled, 5.0, &style),
        1,
        "the offline boundary stays"
    );
    assert_eq!(marks(&live, 0.0, &style), 0, "no lane, nothing to divide");
    let hidden = OrderflowRenderStyle {
        live_lane: LiveLaneStyle {
            show_marks: false,
            ..LiveLaneStyle::default()
        },
        ..OrderflowRenderStyle::default()
    };
    assert_eq!(marks(&live, 5.0, &hidden), 0, "switched off by the user");
}

#[test]
fn the_price_path_joins_centres_left_to_right() {
    let path = tape_path([[30.0, 1.0], [10.0, 5.0], [20.0, 2.0]].into_iter(), &[]);
    let joined: Vec<_> = path
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment(points, _) => *points,
            other => panic!("a path is segments: {other:?}"),
        })
        .collect();
    assert_eq!(
        joined,
        [[[10.0, 5.0], [20.0, 2.0]], [[20.0, 2.0], [30.0, 1.0]]]
    );
    assert!(tape_path([[1.0, 1.0]].into_iter(), &[]).is_empty());
}

/// A straight line across a feed gap would draw prices nobody traded.
#[test]
fn the_price_path_never_joins_across_a_feed_gap() {
    let points = [[10.0, 5.0], [20.0, 2.0], [80.0, 4.0], [90.0, 3.0]];
    let path = tape_path(points.into_iter(), &[(25.0, 75.0)]);
    let joined: Vec<_> = path
        .iter()
        .map(|prim| match prim {
            ScenePrim::Segment(points, _) => *points,
            other => panic!("a path is segments: {other:?}"),
        })
        .collect();
    assert_eq!(
        joined,
        [[[10.0, 5.0], [20.0, 2.0]], [[80.0, 4.0], [90.0, 3.0]]]
    );
}

/// The tape over a stretch the feed never delivered: a minute's window on a
/// 400 px lane right of a 200 px history, a silence across its middle third.
fn feed_gap_scene(gaps: &[(i64, i64)], style: &OrderflowRenderStyle) -> Vec<ScenePrim> {
    let viewport = Viewport::new();
    let projection = projection();
    let layout = ProjectedLayout::new(chart(600.0, 400.0), &viewport, 1, 0, 2, 400.0);
    let edge = LiveEdge {
        now_ms: 60_000,
        window_ms: 60_000,
        reference_ms: 60_000,
        on_newest_bar: true,
    };
    let context = RenderContext::new(&projection, layout, style)
        .with_tape_time(edge, 60_000)
        .with_feed_gaps(gaps);
    feed_gap_marks(&context).map_or_else(Vec::new, |layer| layer.prims)
}

/// A feed gap the tape crosses is never bare: dashed where the silence began
/// and ended, on the dots' own clock, and captioned as missing data.
#[test]
fn a_feed_gap_inside_the_tape_window_is_marked_and_captioned() {
    let style = OrderflowRenderStyle::default();
    let prims = feed_gap_scene(&[(20_000, 40_000)], &style);
    let geometry = TapeHorizontalGeometry::resolve(400.0, 400.0, &style.bubbles);
    let edges = [200.0 + geometry.x(1.0 / 3.0), 200.0 + geometry.x(2.0 / 3.0)];
    for x in edges {
        let dashes = prims
            .iter()
            .filter(
                |prim| matches!(prim, ScenePrim::Segment([[a, _], _], _) if (a - x).abs() < 0.5),
            )
            .count();
        assert!(dashes > 1, "a dashed boundary at {x}: {prims:?}");
    }
    let caption = prims.iter().find_map(|prim| match prim {
        ScenePrim::Text(run) => Some(run),
        _ => None,
    });
    let caption = caption.expect("a wide gap says what it is");
    assert_eq!(caption.text, FEED_GAP_LABEL);
    assert!(
        (edges[0]..edges[1]).contains(&caption.at[0]),
        "the caption sits inside the gap: {caption:?}"
    );
}

/// Rows: what leaves the tape with no feed-gap marks.
#[test]
fn a_feed_gap_is_marked_only_where_the_tape_draws_it() {
    let hidden = OrderflowRenderStyle {
        lane_aggression_layer: false,
        ..OrderflowRenderStyle::default()
    };
    let shown = OrderflowRenderStyle::default();
    for (row, gaps, style) in [
        ("no gap", &[][..], &shown),
        ("before the window", &[(-30_000, -10_000)][..], &shown),
        ("empty interval", &[(30_000, 30_000)][..], &shown),
        ("tape prints hidden", &[(20_000, 40_000)][..], &hidden),
    ] {
        assert!(feed_gap_scene(gaps, style).is_empty(), "{row}");
    }
}

/// Zoomed in far past the lines' threshold.
fn close_up() -> BboView {
    let edge = Some(LiveEdge::new(6_000, 6_000));
    BboFade::default().step(400.0, edge).expect("a tape")
}

fn bbo_frame() -> HeatmapProjection {
    let mut projection = projection();
    projection.bbo_lines = Arc::new(vec![
        BboPath {
            side: RestingSide::Bid,
            carried: false,
            points: vec![[0.2, 0.6], [0.5, 0.6], [0.5, 0.55], [0.8, 0.55]],
        },
        BboPath {
            side: RestingSide::Ask,
            carried: true,
            points: vec![[0.8, 0.45], [0.9, 0.45]],
        },
    ]);
    projection
}

#[test]
fn the_tape_draws_its_bbo_lines_as_uncased_hairlines_in_the_side_colours() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(chart(600.0, 400.0), &viewport, 3, 0, 4, 600.0);
    let projection = bbo_frame();
    let style = OrderflowRenderStyle::default();
    let frame = FlowFrame {
        projection: &projection,
        layout,
        style: &style,
        now_ms: None,
    };
    let scene = bbo_lines(frame, close_up());
    let strokes: Vec<_> = (scene.prims.iter())
        .map(|prim| match prim {
            ScenePrim::Line(_, stroke) => *stroke,
            other => panic!("a line: {other:?}"),
        })
        .collect();
    assert_eq!(strokes.len(), 2, "one stroke a line, no casing");
    assert!(strokes.iter().all(|stroke| stroke.width == 1.0));
    assert_ne!(strokes[0].ink, strokes[1].ink, "bid and ask");
}

#[test]
fn a_line_from_the_tape_opening_stays_on_the_tape_with_the_candles_panned() {
    let mut viewport = Viewport::new();
    viewport.pan_pixels(400.0, 100);
    let layout = ProjectedLayout::new(chart(600.0, 400.0), &viewport, 100, 96, 4, 200.0);
    let lane = layout.lane_left_x().expect("a tape beside the candles");
    let mut projection = projection();
    projection.bbo_lines = Arc::new(vec![BboPath {
        side: RestingSide::Bid,
        carried: false,
        points: vec![[3.0 / 4.0, 0.5], [0.9, 0.5]],
    }]);
    let style = OrderflowRenderStyle::default();
    let frame = FlowFrame {
        projection: &projection,
        layout,
        style: &style,
        now_ms: None,
    };
    let scene = bbo_lines(frame, close_up());
    let xs: Vec<f32> = scene
        .prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Line(points, _) => Some(points.iter().map(|point| point[0])),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        (xs[0] - lane).abs() < 0.5 && xs.iter().all(|x| (lane - 0.5..=600.0).contains(x)),
        "the opening maps to the divider through the tape, not the candles: {xs:?} vs {lane}"
    );
}

/// A frame the worker built before a pan: its tape on market time `0..6_000`
/// and prices `100..200`, painted on a clock reading `1_500..7_500` and an
/// axis of `125..225`. Its best bid at `3_000` and `150` lands where the
/// bubbles place that print now, not where the frame was projected.
#[test]
fn a_stale_frames_best_bid_lands_on_the_clock_and_axis_painted_now() {
    let viewport = Viewport::new();
    let mut projection = projection();
    projection.lane_ms = Some((0, 6_000));
    projection.price_window = PriceWindow::new(Decimal::from(100), Decimal::from(200));
    projection.bbo_lines = Arc::new(vec![BboPath {
        side: RestingSide::Bid,
        carried: false,
        points: vec![[0.75, 0.5], [1.0, 0.5]],
    }]);
    let edge = LiveEdge {
        now_ms: 7_500,
        window_ms: 6_000,
        reference_ms: 6_000,
        on_newest_bar: true,
    };
    let layout =
        ProjectedLayout::new(chart(600.0, 400.0), &viewport, 1, 0, 2, 400.0).with_transform(
            MarketTransform::between(&projection, Some(edge), 2, Some((125.0, 225.0))),
        );
    let style = OrderflowRenderStyle::default();
    let frame = FlowFrame {
        projection: &projection,
        layout,
        style: &style,
        now_ms: None,
    };
    let scene = bbo_lines(frame, close_up());
    let Some(ScenePrim::Line(points, _)) = scene.prims.last() else {
        panic!("a line: {:?}", scene.prims);
    };
    let lift = quantick_orderflow::projection::bbo_outward_offset_px(
        RestingSide::Bid,
        quantick_orderflow::config::painting::BBO_LINE_WIDTH_PX,
        true,
    );
    // A quarter of the 400 px tape past the divider at 200; `150` on
    // `125..225` is three quarters down the 400 px axis.
    let [x, y] = points[0];
    assert!((x - 300.0).abs() < 0.5, "time: {x}");
    assert!((y - (300.0 + lift)).abs() < 0.5, "price: {y}");
}
