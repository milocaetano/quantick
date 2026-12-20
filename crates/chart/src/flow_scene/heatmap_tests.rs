//! The depth layers' scenes: which marks a coverage gap draws, where the
//! book's current row previews, and what each pane's switch lets through.

use std::sync::Arc;

use quantick_appearance::scene::{ScenePrim, texts};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::GapMarks;
use quantick_orderflow::{
    DisplayGrouping, EffectiveGrouping, GapPrimitive, HeatmapCell, HeatmapProjection,
    LiquidityEventPrimitive, LiquidityEvidence, RestingSide,
};
use rust_decimal::Decimal;

use super::heatmap::{FlowFrame, gap_marks, heatmap_background};
use super::liquidity_events::{
    DEPTH_ONLY_FULL_FROM_PX, DEPTH_ONLY_HIDDEN_BELOW_PX, depth_only_visibility, liquidity_events,
};
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;
use crate::viewport::Viewport;

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> FlowRect {
    FlowRect {
        left,
        top,
        right,
        bottom,
    }
}

fn projection() -> HeatmapProjection {
    HeatmapProjection::empty(
        true,
        EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::from(100)),
    )
}

fn frame<'a>(
    projection: &'a HeatmapProjection,
    layout: ProjectedLayout<'a>,
    style: &'a OrderflowRenderStyle,
    current_book_live: bool,
) -> FlowFrame<'a> {
    FlowFrame {
        projection,
        layout,
        style,
        current_book_live,
    }
}

/// A bid row of strength 0.8 over `x` and `y`, in the projection's units.
fn cell([x0, x1]: [f64; 2], [y0, y1]: [f64; 2], current_book: bool) -> HeatmapCell {
    HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::from(99),
        quantity: Decimal::from(5),
        x0,
        x1,
        y0,
        y1,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: false,
        current_book,
        lead_span: None,
    }
}

/// Every box the scene's meshes paint, in order.
fn quad_rects(scene: &SceneLayer) -> Vec<[f32; 4]> {
    let quads = scene.prims.iter().filter_map(|prim| match prim {
        ScenePrim::Quads(quads) => Some(quads.0.iter().map(|quad| quad.rect)),
        _ => None,
    });
    quads.flatten().collect()
}

fn meshes(scene: &SceneLayer) -> usize {
    scene
        .prims
        .iter()
        .filter(|prim| matches!(prim, ScenePrim::Quads(_)))
        .count()
}

fn gap(x0: f64, x1: f64, reason: &str) -> GapPrimitive {
    GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1,
        reason: reason.to_owned(),
        lead_span: None,
    }
}

/// Each row is a gap's box against a 400 x 200 chart, and the marks it draws.
#[test]
fn a_gap_draws_the_marks_its_position_calls_for() {
    let chart = rect(0.0, 0.0, 400.0, 200.0);
    let marks = |fill, left_boundary, right_boundary| GapMarks {
        fill,
        left_boundary,
        right_boundary,
    };
    let rows = [
        // The span older than the capture is filled, so it never reads as an
        // empty book, and marks only its capture boundary.
        (
            "leading",
            rect(0.0, 0.0, 120.0, 200.0),
            true,
            marks(true, false, true),
        ),
        // A chart the bars do not fill starts it at the oldest bar: still one line.
        (
            "inset",
            rect(60.0, 0.0, 120.0, 200.0),
            true,
            marks(true, false, true),
        ),
        // An interior gap is a few pixels wide: without a fill it reads as an empty book.
        (
            "interior",
            rect(180.0, 0.0, 186.0, 200.0),
            false,
            marks(true, true, true),
        ),
        // Nothing captured at all: filled, but framing the whole chart says
        // nothing the label does not.
        ("whole chart", chart, true, marks(true, false, false)),
    ];
    for (name, gap_rect, leading, expected) in rows {
        assert_eq!(gap_marks(gap_rect, chart, leading), expected, "{name}");
    }
}

/// One current-book row standing at the live edge, on a pane whose strip
/// between the last candle and the tape is open: whether the strip filled,
/// whether anything was painted in the lane, and whether the caption names
/// the preview.
fn paint_one_current_row(style: &OrderflowRenderStyle, live: bool) -> (bool, bool, bool) {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    let layout = ProjectedLayout::new(chart, &viewport, 60, 56, 5, 300.0);
    let strip = layout.current_book_preview_rect(0.2, 0.3);
    assert!(strip.is_positive());
    let mut projection = projection();
    projection.cells = Arc::new(vec![cell([1.0, 1.0], [0.2, 0.3], true)]);
    projection.current_book = Some(quantick_orderflow::projection::BookSource {
        update_id: Some(1),
        event_ms: 1_000,
    });
    let scene = heatmap_background(frame(&projection, layout, style, live), None)
        .expect("a pane draws a layer");
    let rects = quad_rects(&scene);
    let xs = |predicate: &dyn Fn(f32) -> bool| {
        rects
            .iter()
            .any(|rect| predicate(rect[0]) || predicate(rect[2]))
    };
    let divider = layout.lane_left_x().unwrap();
    let filled = xs(&|x| x >= strip.left - 0.01 && x <= strip.right + 0.01);
    let claims_lane = xs(&|x| x > divider + 0.01);
    let caption = texts(&scene.prims).any(|text| text.contains("Current book preview"));
    (filled, claims_lane, caption)
}

#[test]
fn the_strip_previews_a_live_current_book_and_drops_an_expired_one() {
    for averaging in [false, true] {
        let mut style = OrderflowRenderStyle {
            depth_layer: true,
            lane_depth_layer: true,
            edge_glow: 0.0,
            ..OrderflowRenderStyle::default()
        };
        style.live_lane.depth_time_averaging = averaging;
        style.live_lane.forward_book_preview = true;
        for live in [true, false] {
            let (filled, claims_lane, caption) = paint_one_current_row(&style, live);
            assert_eq!(filled, live, "averaging {averaging}, live {live}");
            assert!(
                !claims_lane,
                "averaging {averaging}: a row at the live edge claims no lane time"
            );
            assert_eq!(
                caption, live,
                "averaging {averaging}, live {live}: the caption follows the strip"
            );
        }
    }
}

/// A pane whose lane does not ask for the forward preview draws no preview
/// rows or caption in the strip between the last candle and the tape, even
/// while its frame holds a current book, with depth averaging on or off; the
/// book carried there is the uncovered layer's (`uncovered_tests.rs`).
#[test]
fn a_lane_without_the_forward_preview_keeps_the_strip_empty() {
    for averaging in [false, true] {
        let mut style = OrderflowRenderStyle {
            depth_layer: true,
            lane_depth_layer: true,
            edge_glow: 0.0,
            ..OrderflowRenderStyle::default()
        };
        style.live_lane.depth_time_averaging = averaging;
        let (filled, _, caption) = paint_one_current_row(&style, true);
        assert!(
            !filled && !caption,
            "averaging {averaging}: the strip previewed a book nobody asked for"
        );
    }
}

/// The book beside a held tape is placed on the tape alone, its edge clamped
/// to the lane's opening. That opening is the divider, however far the
/// candles are panned: a gap clamped there is drawn and labelled.
#[test]
fn a_held_book_clamped_to_the_lane_opening_is_drawn_from_the_divider() {
    let chart = rect(0.0, 0.0, 1000.0, 400.0);
    let mut panned = Viewport::new();
    panned.pan_pixels(240.0, 60);
    let opening = 4.0 / 5.0;
    let mut projection = projection();
    projection.gaps = Arc::new(vec![
        gap(opening, 0.95, quantick_orderflow::BEFORE_CAPTURE),
        gap(0.95, 1.0, quantick_orderflow::BOOK_PENDING),
    ]);
    let style = OrderflowRenderStyle {
        depth_layer: false,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let fill = super::heatmap::palette_of(&style).gap_fill;
    let draw = |layout, pointer| {
        heatmap_background(frame(&projection, layout, &style, true), pointer)
            .expect("the tape draws a layer")
    };
    for viewport in [&Viewport::new(), &panned] {
        let layout = ProjectedLayout::new(chart, viewport, 60, 0, 5, 300.0).with_lane_only();
        let divider = layout.lane_left_x().expect("a lane");
        assert!((layout.x(opening) - divider).abs() < 0.01);
        let band = layout.band(opening, 0.9, 0.4, 0.6, 1.0);
        assert!(
            (band.left - divider).abs() < 0.01 && band.right > band.left,
            "the band starts at the divider: {band:?}"
        );
        let rest = draw(layout, None);
        assert_eq!(texts(&rest.prims).count(), 0, "no words at rest");
        let fills = rest
            .prims
            .iter()
            .filter(|prim| matches!(prim, ScenePrim::Rect(_, _, ink) if *ink == fill.into()))
            .count();
        assert_eq!(
            fills, 2,
            "the stretch before capture and the pending one are filled"
        );
        // Filled like any gap, so its reason comes out anywhere over it, and
        // nowhere else.
        let reasons = (0..=chart.width() as i32)
            .filter(|x| {
                let scene = draw(layout, Some([*x as f32, 200.0]));
                texts(&scene.prims).any(|text| text == "L2 unavailable before capture")
            })
            .count();
        let stretch = layout.x(0.95) - divider;
        assert!(
            (reasons as f32 - stretch).abs() <= 2.0,
            "{reasons} px bring out the reason over a {stretch} px stretch"
        );
    }
}

fn event(event_id: u64, x: f64, evidence: LiquidityEvidence) -> LiquidityEventPrimitive {
    LiquidityEventPrimitive {
        event_id,
        generation: 1,
        side: quantick_orderflow::RestingSide::Bid,
        price_bucket: Decimal::from(100),
        timestamp_ms: 0,
        before: Decimal::from(10),
        after: Decimal::ZERO,
        removed: Decimal::from(10),
        fraction: 1.0,
        full_removal: true,
        matched_quantity: Decimal::ZERO,
        matched_fraction: 0.0,
        evidence,
        x,
        y0: 0.4,
        y1: 0.6,
    }
}

/// Switching the book off clears the marks that describe it, on the pane
/// that lost it, and switching one kind off clears that kind everywhere.
///
/// The projection filters reductions by threshold and never by the trader's
/// choice, so the scene is the only place left to ask. The pane half matters
/// just as much: the two maps switch apart, so "the book is off" is a
/// question per canvas.
#[test]
fn a_reduction_leaves_the_canvas_with_the_book_that_explains_it() {
    let viewport = Viewport::new();
    // A lane 200 px wide: everything past x = 600 belongs to the tape.
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 800.0, 400.0), &viewport, 2, 0, 2, 200.0);
    let mut projection = projection();
    // One of each kind on the candles, one of each on the tape.
    projection.liquidity_events = vec![
        event(1, 0.2, LiquidityEvidence::DepthOnly),
        event(2, 0.3, LiquidityEvidence::AggressionAligned),
        event(3, 0.9, LiquidityEvidence::DepthOnly),
        event(4, 0.95, LiquidityEvidence::AggressionAligned),
    ]
    .into();
    let both_maps = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let ink = |style: &OrderflowRenderStyle| {
        let scene = liquidity_events(frame(&projection, layout, style, true), &[]);
        let vertices: usize = scene
            .prims
            .iter()
            .map(|prim| match prim {
                ScenePrim::Quads(quads) => quads.0.len(),
                _ => 0,
            })
            .sum();
        (vertices, meshes(&scene))
    };
    let all = ink(&both_maps).0;
    assert!(all > 0, "the baseline has to actually paint");
    let no_candles = OrderflowRenderStyle {
        depth_layer: false,
        ..both_maps.clone()
    };
    assert!(ink(&no_candles).0 < all, "the candles' book removed no ink");
    let no_tape = OrderflowRenderStyle {
        lane_depth_layer: false,
        ..both_maps.clone()
    };
    assert!(ink(&no_tape).0 < all, "the tape's book removed no ink");
    let no_book = OrderflowRenderStyle {
        depth_layer: false,
        lane_depth_layer: false,
        ..both_maps.clone()
    };
    assert_eq!(
        ink(&no_book),
        (0, 0),
        "the book is off and something paints"
    );
    let no_unattributed = OrderflowRenderStyle {
        show_unattributed: false,
        ..both_maps.clone()
    };
    let (vertices, mesh_count) = ink(&no_unattributed);
    assert!(vertices < all, "the unattributed reductions painted anyway");
    // What is left is the aligned bites, and a bite is a hole and nothing
    // else: no line on the book.
    assert_eq!(mesh_count, 1, "an aligned bite painted more than its hole");
    let neither = OrderflowRenderStyle {
        show_unattributed: false,
        show_aligned: false,
        ..both_maps.clone()
    };
    assert_eq!(ink(&neither), (0, 0), "both kinds off and something paints");
}

/// A depth-only pull is a zoomed-in detail: zoomed out past
/// [`DEPTH_ONLY_HIDDEN_BELOW_PX`] it paints nothing, between the two widths
/// it fades in, and an aligned bite keeps its hole at every zoom.
#[test]
fn a_depth_only_pull_draws_only_on_wide_enough_columns() {
    let style = OrderflowRenderStyle {
        depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    // (px per bar, evidence, paints)
    let depth_only = LiquidityEvidence::DepthOnly;
    let rows = [
        (3.0, depth_only, false),
        (DEPTH_ONLY_HIDDEN_BELOW_PX, depth_only, false),
        (6.0, depth_only, true),
        (DEPTH_ONLY_FULL_FROM_PX, depth_only, true),
        (3.0, LiquidityEvidence::AggressionAligned, true),
    ];
    for (px, evidence, paints) in rows {
        let mut viewport = Viewport::new();
        viewport.set_px_per_bar(px);
        let layout = ProjectedLayout::new(rect(0.0, 0.0, 800.0, 400.0), &viewport, 2, 0, 2, 0.0);
        let mut projection = projection();
        projection.liquidity_events = vec![event(1, 0.2, evidence)].into();
        let scene = liquidity_events(frame(&projection, layout, &style, true), &[]);
        assert_eq!(
            meshes(&scene) > 0,
            paints,
            "{px} px per bar, {evidence:?}: painted {}",
            meshes(&scene)
        );
    }
    assert_eq!(depth_only_visibility(6.0), 0.5, "halfway fades to half");
    assert_eq!(depth_only_visibility(f32::NAN), 0.0, "no width, no mark");
}

/// Each row is a historical cell's price span on a 100 px tall chart: a row
/// of 4 px or more paints 1 px short with no glow, leaving a seam per price
/// level; a 2 px row keeps its full height and its glow.
#[test]
fn a_tall_heat_row_leaves_a_seam_and_a_short_one_paints_whole() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1000.0, 100.0), &viewport, 60, 56, 5, 300.0);
    let style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        edge_glow: 0.5,
        ..OrderflowRenderStyle::default()
    };
    for (name, y1, seamed) in [
        ("4 px", 0.44, true),
        ("10 px", 0.5, true),
        ("2 px", 0.42, false),
    ] {
        let row = cell([0.2, 0.4], [0.4, y1], false);
        let FlowRect {
            left,
            top,
            right,
            bottom,
        } = layout.heat_cell_rect(&row, style.min_cell_height, false);
        let mut projection = projection();
        projection.cells = Arc::new(vec![row]);
        let scene = heatmap_background(frame(&projection, layout, &style, false), None)
            .expect("a pane draws a layer");
        let quads = quad_rects(&scene);
        if seamed {
            assert_eq!(
                quads,
                [[left, top, right, bottom - 1.0]],
                "{name}: 1 px short, no glow"
            );
        } else {
            assert_eq!(quads.len(), 2, "{name}: the glow, then the fill");
            assert_eq!(
                quads[1],
                [left, top, right, bottom],
                "{name}: the fill keeps its height"
            );
            assert!(quads[0][1] < top, "{name}: the glow spreads past the row");
        }
    }
}

/// A sealed bar's band read from its tile paints, to a thousandth of a
/// pixel, the box the same band placed on the window paints, its edge cut at
/// the slot's end included.
#[test]
fn a_tiled_band_paints_where_the_band_placed_on_the_window_does() {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(chart, &viewport, 60, 50, 4, 0.0);
    let style = OrderflowRenderStyle::default();
    let mut tiled = projection();
    tiled.tiles = Arc::new(vec![quantick_orderflow::projection::HeatTile {
        slot: (0.25, 0.5),
        stretch: 1.25,
        cells: Arc::new(vec![
            cell([0.2, 0.6], [0.2, 0.3], false),
            cell([0.6, 0.9], [0.4, 0.5], false),
        ]),
        bar_ms: (0, 1),
    }]);
    let mut placed = projection();
    placed.cells = Arc::new(vec![
        cell([0.3125, 0.4375], [0.2, 0.3], false),
        cell([0.4375, 0.5], [0.4, 0.5], false),
    ]);
    let paint = |projection: &HeatmapProjection| {
        quad_rects(
            &heatmap_background(frame(projection, layout, &style, true), None)
                .expect("a pane draws a layer"),
        )
    };
    let (tiled, placed) = (paint(&tiled), paint(&placed));
    assert_eq!(tiled.len(), placed.len());
    assert!(!tiled.is_empty(), "the bands paint");
    for (tiled, placed) in tiled.iter().zip(&placed) {
        for (a, b) in tiled.iter().zip(placed) {
            assert!((a - b).abs() < 1e-3, "{tiled:?} != {placed:?}");
        }
    }
}
