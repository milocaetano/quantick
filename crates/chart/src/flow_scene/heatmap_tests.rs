//! The depth layers' scenes: which marks a coverage gap draws, where the
//! book's current row previews, and what each pane's switch lets through.

use std::collections::BTreeMap;
use std::sync::Arc;

use quantick_appearance::scene::{ScenePrim, texts};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{GapMarks, MarketTransform, PriceWindow};
use quantick_orderflow::{
    DisplayGrouping, EffectiveGrouping, GapPrimitive, HeatmapCell, HeatmapProjection,
    LiquidityEventPrimitive, LiquidityEvidence, LiveEdge, RestingSide,
};
use rust_decimal::Decimal;

use super::heatmap::{FlowFrame, gap_marks, heatmap_background};
use super::liquidity_events::{
    DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S, DEPTH_ONLY_SHOWN_FROM_PT_PER_S, DepthOnlyMarks,
    DepthOnlyZoom, liquidity_events, tape_pt_per_s,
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
) -> FlowFrame<'a> {
    FlowFrame {
        projection,
        layout,
        style,
        now_ms: None,
        strip: None,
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
fn paint_one_current_row(style: &OrderflowRenderStyle) -> (bool, bool, bool) {
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    let (scene, layout) = current_row_scene(&viewport, style, None);
    let strip = layout.current_book_preview_rect(0.2, 0.3);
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

/// The scene of that row, read on the prices 100 to 200 and painted on `axis`,
/// or where it was read.
fn current_row_scene<'a>(
    viewport: &'a Viewport,
    style: &OrderflowRenderStyle,
    axis: Option<(f64, f64)>,
) -> (SceneLayer, ProjectedLayout<'a>) {
    let chart = rect(0.0, 0.0, 1000.0, 100.0);
    let layout = ProjectedLayout::new(chart, viewport, 60, 56, 5, 300.0);
    let strip = layout.current_book_preview_rect(0.2, 0.3);
    assert!(strip.is_positive());
    let mut projection = projection();
    projection.cells = Arc::new(vec![cell([1.0, 1.0], [0.2, 0.3], true)]);
    projection.current_book = Some(quantick_orderflow::projection::BookSource {
        update_id: Some(1),
        event_ms: 1_000,
    });
    projection.price_window = PriceWindow::new(Decimal::from(100), Decimal::from(200));
    let layout = axis.map_or(layout, |axis| {
        layout.with_transform(MarketTransform::IDENTITY.onto_axis(&projection, axis))
    });
    let scene =
        heatmap_background(frame(&projection, layout, style), None).expect("a pane draws a layer");
    (scene, layout)
}

/// Opened or moved past the rows read, the preview's strip is shaded there as
/// the bars and the lane are.
#[test]
fn the_strip_is_never_bare_past_the_rows_read() {
    let mut style = OrderflowRenderStyle {
        depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    style.live_lane.forward_book_preview = true;
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    for (axis, name) in [((100.0, 500.0), "opened"), ((400.0, 500.0), "moved")] {
        let (scene, layout) = current_row_scene(&viewport, &style, Some(axis));
        let strip = layout.current_book_preview_rect(0.0, 1.0);
        let top = |rect: &[f32; 4]| rect[1] <= 0.0 && rect[2] >= layout.history_rect().right - 1.0;
        assert!(quad_rects(&scene).iter().any(top), "{name}: {strip:?}");
    }
}

#[test]
fn the_strip_previews_the_last_known_book_through_a_lull() {
    for averaging in [false, true] {
        let mut style = OrderflowRenderStyle {
            depth_layer: true,
            lane_depth_layer: true,
            edge_glow: 0.0,
            ..OrderflowRenderStyle::default()
        };
        style.live_lane.depth_time_averaging = averaging;
        style.live_lane.forward_book_preview = true;
        let (filled, claims_lane, caption) = paint_one_current_row(&style);
        assert!(filled, "averaging {averaging}");
        assert!(
            !claims_lane,
            "averaging {averaging}: a row at the live edge claims no lane time"
        );
        assert!(
            caption,
            "averaging {averaging}: the caption follows the strip"
        );
    }
}

/// A strip kept through a long silence says how old its book is, under its
/// caption; under five seconds it says nothing more than before.
#[test]
fn a_kept_book_says_how_old_it_is_on_the_strip_and_on_the_tape() {
    let mut style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        edge_glow: 0.0,
        ..OrderflowRenderStyle::default()
    };
    style.live_lane.forward_book_preview = true;
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1000.0, 100.0), &viewport, 60, 56, 5, 300.0);
    let mut projection = projection();
    projection.cells = Arc::new(vec![cell([1.0, 1.0], [0.2, 0.3], true)]);
    projection.current_book = Some(quantick_orderflow::projection::BookSource {
        update_id: Some(1),
        event_ms: 1_000,
    });
    let ages = [
        (None, None),
        (Some(1_400), None),
        (Some(5_999), None),
        (Some(9_500), Some("Book 8 s old")),
    ];
    // The tape holds the same book to its edge, so it says the same with
    // the strip's preview off.
    for previews in [true, false] {
        style.live_lane.forward_book_preview = previews;
        for (now_ms, said) in ages {
            let asked = FlowFrame {
                now_ms,
                ..frame(&projection, layout, &style)
            };
            let scene = heatmap_background(asked, None).expect("a pane draws a layer");
            let lines = || texts(&scene.prims).flat_map(str::lines);
            assert_eq!(
                lines().any(|line| line.contains("Current book preview")),
                previews
            );
            let age = lines().find(|line| line.starts_with("Book "));
            assert_eq!(age, said, "preview {previews}, clock {now_ms:?}");
        }
    }
}

/// Every shaded box of a layer with its colours, in one order whatever
/// order the layer painted them in.
fn quads(scene: &SceneLayer) -> Vec<quantick_appearance::scene::Quad> {
    let mut quads: Vec<_> = (scene.prims.iter())
        .filter_map(|prim| match prim {
            ScenePrim::Quads(quads) => Some(quads.0.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    quads.sort_by(|a, b| a.rect.partial_cmp(&b.rect).expect("finite rects"));
    quads
}

/// The pane's glide changes nothing of a book at rest: frame after frame it
/// paints the boxes and the colours a pane without one paints, the tape's
/// band beside the strip included. After the row's strength steps it is on
/// its way for a few frames, then rests on exactly the new colour.
#[test]
fn a_gliding_strip_rests_on_the_colour_a_plain_strip_paints() {
    let mut style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        edge_glow: 0.0,
        ..OrderflowRenderStyle::default()
    };
    style.live_lane.forward_book_preview = true;
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-160.0, 60);
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1000.0, 100.0), &viewport, 60, 56, 5, 300.0);
    let book = |strength| {
        let band = HeatmapCell {
            intensity: strength,
            alpha: strength,
            ..cell([0.9, 1.0], [0.2, 0.3], false)
        };
        let row = HeatmapCell {
            intensity: strength,
            alpha: strength,
            ..cell([1.0, 1.0], [0.2, 0.3], true)
        };
        let mut projection = projection();
        projection.cells = Arc::new(vec![band, row]);
        projection
    };
    let plain = |projection: &HeatmapProjection| {
        let scene = heatmap_background(frame(projection, layout, &style), None);
        quads(&scene.expect("a pane draws a layer"))
    };
    let glide = super::strip_glide::StripGlide::default();
    let glided = |projection: &HeatmapProjection| {
        let asked = FlowFrame {
            strip: Some(&glide),
            ..frame(projection, layout, &style)
        };
        quads(&heatmap_background(asked, None).expect("a pane draws a layer"))
    };

    let strong = book(0.8);
    assert!(plain(&strong).len() >= 2, "a band and a strip row");
    for pass in 0..3 {
        assert_eq!(glided(&strong), plain(&strong), "at rest, pass {pass}");
    }

    // The scale steps: the same row, weaker.
    let weak = book(0.3);
    assert_ne!(plain(&weak), plain(&strong), "the step changes the colour");
    let first = glided(&weak);
    assert_ne!(first, plain(&weak), "the row is on its way");
    let rects = |quads: &[quantick_appearance::scene::Quad]| -> Vec<[f32; 4]> {
        quads.iter().map(|quad| quad.rect).collect()
    };
    assert_eq!(
        rects(&first),
        rects(&plain(&weak)),
        "only the colour glides"
    );
    let arrived = (1..=40).find(|_| glided(&weak) == plain(&weak));
    assert!(
        arrived.is_some(),
        "the row never came to rest on the new colour"
    );
    // The same frame again, as a pane paints a reused one.
    for pass in 0..3 {
        assert_eq!(glided(&weak), plain(&weak), "resting again, pass {pass}");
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
        let (filled, _, caption) = paint_one_current_row(&style);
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
        heatmap_background(frame(&projection, layout, &style), pointer)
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
            fills, 1,
            "only the pending stretch is filled: before the book the canvas shows"
        );
        let starts = rest.prims.iter().filter(|prim| {
            matches!(prim, ScenePrim::Segment([[x0, top], [x1, bottom]], _)
                if x0 == x1 && (x0 - layout.x(0.95)).abs() < 0.01
                    && (*top, *bottom) == (chart.top, chart.bottom))
        });
        assert_eq!(starts.count(), 1, "one solid line where the book starts");
        // Its reason comes out anywhere over it, and nowhere else.
        let reasons = (0..=chart.width() as i32)
            .filter(|x| {
                let scene = draw(layout, Some([*x as f32, 200.0]));
                texts(&scene.prims).any(|text| text == "No book recorded yet")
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
        on_candles: Some(evidence),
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
        let scene = liquidity_events(frame(&projection, layout, style), &[], ZOOMED_IN);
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

/// Depth-only marks on both sides, at one pixel per point.
const ZOOMED_IN: DepthOnlyMarks = DepthOnlyMarks {
    tape_pt_per_s: Some(DEPTH_ONLY_SHOWN_FROM_PT_PER_S),
    on_candles: true,
    on_tape: true,
    pixels_per_point: 1.0,
};

/// A depth-only pull is a zoomed-in detail: each side shows it while a
/// second spans [`DEPTH_ONLY_SHOWN_FROM_PT_PER_S`] and drops it below
/// [`DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S`]; between the two it keeps what the
/// last frame did, so a zoom resting there never flickers it.
#[test]
fn depth_only_marks_show_only_zoomed_in_with_hysteresis() {
    let (shown, hidden) = (
        DEPTH_ONLY_SHOWN_FROM_PT_PER_S,
        DEPTH_ONLY_HIDDEN_BELOW_PT_PER_S,
    );
    // Two-second bars beside a one-minute tape: a bar `2 * pt_per_s` wide,
    // the lane `60 * pt_per_s`.
    let edge = Some(LiveEdge {
        reference_ms: 2_000,
        ..LiveEdge::new(0, 60_000)
    });
    let at = |pt_per_s: f32| (2.0 * pt_per_s, 60.0 * pt_per_s);
    // (row, points a second frame by frame, both sides shown on the last)
    let rows: [(&str, &[f32], bool); 7] = [
        ("just under shown", &[shown - 0.01], false),
        ("at shown", &[shown], true),
        ("a 30-minute tape, a dense trail", &[0.6], false),
        ("shown, narrowed to the hidden edge", &[shown, hidden], true),
        ("shown, narrowed past it", &[shown, hidden - 0.01], false),
        (
            "hidden, widened short of shown",
            &[0.6, shown - 0.01],
            false,
        ),
        ("hidden, then widened to shown", &[0.6, shown], true),
    ];
    for (row, frames, expected) in rows {
        let zoom = DepthOnlyZoom::default();
        let last = frames
            .iter()
            .map(|&pt_per_s| {
                let (bar, lane) = at(pt_per_s);
                zoom.shows(bar, lane, edge)
            })
            .last();
        assert_eq!(last, Some((expected, expected)), "{row}");
    }
    let zoom = DepthOnlyZoom::default();
    assert_eq!(
        zoom.shows(shown, 600.0, None),
        (true, false),
        "no edge: one-second bars, no tape"
    );
    assert_eq!(
        zoom.shows(f32::NAN, 0.0, None),
        (false, false),
        "no width, no mark"
    );
}

/// A side its zoom hides drops every depth-only pull on it, never fading
/// one; an aligned bite keeps its hole there.
#[test]
fn a_hidden_side_paints_no_depth_only_pull() {
    let style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let viewport = Viewport::new();
    // Two slots: the bar, then the lane from x = 0.5.
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 800.0, 400.0), &viewport, 1, 0, 2, 400.0);
    let hidden = DepthOnlyMarks {
        on_candles: false,
        on_tape: false,
        ..ZOOMED_IN
    };
    // (row, x, evidence, marks, paints)
    let rows = [
        (
            "candles shown",
            0.2,
            LiquidityEvidence::DepthOnly,
            ZOOMED_IN,
            true,
        ),
        (
            "candles hidden",
            0.2,
            LiquidityEvidence::DepthOnly,
            hidden,
            false,
        ),
        (
            "tape shown",
            0.8,
            LiquidityEvidence::DepthOnly,
            ZOOMED_IN,
            true,
        ),
        (
            "tape hidden",
            0.8,
            LiquidityEvidence::DepthOnly,
            hidden,
            false,
        ),
        (
            "aligned, hidden zoom",
            0.2,
            LiquidityEvidence::AggressionAligned,
            hidden,
            true,
        ),
    ];
    for (row, x, evidence, marks, paints) in rows {
        let mut projection = projection();
        projection.liquidity_events = vec![event(1, x, evidence)].into();
        let painted = meshes(&liquidity_events(
            frame(&projection, layout, &style),
            &[],
            marks,
        ));
        assert_eq!(painted > 0, paints, "{row}: painted {painted}");
    }
}

/// The marks of a tape `minutes` long and `lane_px` wide beside candles 8 px
/// a bar.
fn marks_on_a_tape(minutes: u32, lane_px: f32) -> DepthOnlyMarks {
    let edge = Some(LiveEdge::new(0, i64::from(minutes) * 60_000));
    let (on_candles, on_tape) = DepthOnlyZoom::default().shows(8.0, lane_px, edge);
    DepthOnlyMarks {
        tape_pt_per_s: tape_pt_per_s(lane_px, edge),
        on_candles,
        on_tape,
        pixels_per_point: 1.0,
    }
}

/// A hole `fraction` of a level leaves, at `x` of a chart whose right 600 px
/// are the tape, as wide as painted beside candles `px_per_bar` wide; `None`
/// for none.
fn hole_width(x: f64, fraction: f32, px_per_bar: f32, marks: DepthOnlyMarks) -> Option<f32> {
    let style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(px_per_bar);
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1_200.0, 400.0), &viewport, 1, 0, 2, 600.0);
    let mut projection = projection();
    projection.liquidity_events = vec![LiquidityEventPrimitive {
        fraction,
        full_removal: fraction >= 1.0,
        ..event(1, x, LiquidityEvidence::AggressionAligned)
    }]
    .into();
    let scene = liquidity_events(frame(&projection, layout, &style), &[], marks);
    let [left, _, right, _] = *quad_rects(&scene).first()?;
    Some(right - left)
}

fn assert_width(row: &str, painted: Option<f32>, expected: Option<f32>) {
    let close = match (painted, expected) {
        (Some(painted), Some(expected)) => (painted - expected).abs() < 0.01,
        (painted, expected) => painted == expected,
    };
    assert!(close, "{row}: painted {painted:?}, expected {expected:?}");
}

/// An aligned bite on the Trail keeps its hole, 6 to 14 px wide, whatever
/// the tape beside it shows.
#[test]
fn an_aligned_bite_on_the_trail_keeps_its_hole_at_every_zoom() {
    for (minutes, px_per_bar) in [(1, 20.0), (5, 40.0), (14, 20.0), (30, 20.0), (30, 80.0)] {
        for (fraction, expected) in [(0.25, 8.0), (0.5, 10.0), (1.0, 14.0)] {
            let marks = marks_on_a_tape(minutes, 600.0);
            // Early in the bar, so the pane's edge cuts no hole.
            let painted = hole_width(0.1, fraction, px_per_bar, marks);
            let row = format!("{minutes} min, {px_per_bar} px a bar, {fraction} eaten");
            assert_width(&row, painted, Some(expected));
        }
    }
}

/// A bite the closed bars beside the tape do not keep cuts its hole on the
/// tape alone, wherever the clock slid it.
#[test]
fn a_bite_only_the_tape_keeps_cuts_no_hole_on_the_candles() {
    let style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1_200.0, 400.0), &viewport, 1, 0, 2, 600.0);
    for (x, holes) in [(0.1, 0), (0.7, 1)] {
        let mut projection = projection();
        projection.liquidity_events = vec![LiquidityEventPrimitive {
            on_candles: None,
            ..event(1, x, LiquidityEvidence::AggressionAligned)
        }]
        .into();
        let marks = marks_on_a_tape(1, 600.0);
        let scene = liquidity_events(frame(&projection, layout, &style), &[], marks);
        assert_eq!(quad_rects(&scene).len(), holes, "at {x}");
    }
}

/// On the tape a hole covers at most 1.5 s of the market: whole on a one
/// minute tape, narrower on a longer one, none where it would be a sliver.
#[test]
fn an_aligned_bite_on_the_tape_narrows_with_its_zoom() {
    for (minutes, lane_px, fraction, expected) in [
        (1, 600.0, 1.0, Some(14.0)),
        (1, 560.0, 1.0, Some(14.0)),
        (1, 600.0, 0.25, Some(8.0)),
        (1, 400.0, 1.0, Some(10.0)),
        (5, 600.0, 1.0, Some(3.0)),
        (5, 600.0, 0.25, Some(3.0)),
        (14, 600.0, 1.0, None),
        (30, 600.0, 1.0, None),
    ] {
        let painted = hole_width(0.7, fraction, 8.0, marks_on_a_tape(minutes, lane_px));
        let row = format!("{minutes} min, {lane_px} px, {fraction} eaten");
        assert_width(&row, painted, expected);
    }
    let unclocked = DepthOnlyMarks {
        tape_pt_per_s: None,
        ..ZOOMED_IN
    };
    assert_width("no clock", hole_width(0.7, 1.0, 8.0, unclocked), Some(14.0));
}

/// Price walks up a row a second through a book at rest on every row, eating
/// each level it meets: no ground is painted over a 30-minute tape, and at
/// most 1.5 s of each row of a shorter one.
#[test]
fn a_walking_price_paints_no_band_of_ground_over_the_tape() {
    const ROWS: u32 = 20;
    const LANE_PX: f32 = 800.0;
    let style = OrderflowRenderStyle {
        depth_layer: true,
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let viewport = Viewport::new();
    let chart = rect(0.0, 0.0, 2.0 * LANE_PX, 400.0);
    let layout = ProjectedLayout::new(chart, &viewport, 1, 0, 2, LANE_PX);
    for (minutes, holes) in [(30, 0), (5, ROWS as usize), (1, ROWS as usize)] {
        let seconds = f64::from(minutes * 60);
        let mut projection = projection();
        let rows = (0..ROWS).map(|row| {
            let y = |edge: u32| f64::from(edge) / f64::from(ROWS);
            LiquidityEventPrimitive {
                y0: y(row),
                y1: y(row + 1),
                // The tape is the right half.
                ..event(
                    u64::from(row),
                    0.75 + 0.5 * f64::from(row) / seconds,
                    LiquidityEvidence::AggressionAligned,
                )
            }
        });
        projection.liquidity_events = rows.collect::<Vec<_>>().into();
        let marks = marks_on_a_tape(minutes, LANE_PX);
        let scene = liquidity_events(frame(&projection, layout, &style), &[], marks);
        let ground = quad_rects(&scene);
        assert_eq!(ground.len(), holes, "{minutes} min");
        for [left, _, right, _] in ground {
            let covered_s = f64::from((right - left) / LANE_PX) * seconds;
            assert!(covered_s < 1.51, "{minutes} min: {covered_s} s of a row");
        }
    }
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
        let scene = heatmap_background(frame(&projection, layout, &style), None)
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
        summary: false,
        cells: Arc::new(vec![
            cell([0.2, 0.6], [0.2, 0.3], false),
            cell([0.6, 0.9], [0.4, 0.5], false),
        ]),
    }]);
    let mut placed = projection();
    placed.cells = Arc::new(vec![
        cell([0.3125, 0.4375], [0.2, 0.3], false),
        cell([0.4375, 0.5], [0.4, 0.5], false),
    ]);
    let paint = |projection: &HeatmapProjection| {
        quad_rects(
            &heatmap_background(frame(projection, layout, &style), None)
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

/// Skipping the bars and rows outside the pane skips nothing it shows:
/// tiled bands, joined or not, cover each row of the pane as the same bands do
/// placed on the window, which are never skipped.
#[test]
fn skipped_bands_never_show() {
    const BARS: u32 = 40;
    const ROWS: u32 = 100;
    let chart = rect(50.0, 20.0, 350.0, 220.0);
    let mut viewport = Viewport::new();
    viewport.pan_pixels(-37.0, 60);
    for (name, inverted, axis, least) in [
        ("at rest", false, (100.0, 200.0), 0.5),
        ("zoomed in", false, (120.3, 151.7), 0.5),
        (
            "rows taller than the pane's half",
            false,
            (120.3, 121.9),
            12.0,
        ),
        ("panned, the tallest least row", false, (163.1, 230.0), 12.0),
        ("inverted", true, (120.3, 151.7), 12.0),
    ] {
        let style = OrderflowRenderStyle {
            depth_layer: true,
            min_cell_height: least,
            edge_glow: 1.0,
            ..OrderflowRenderStyle::default()
        };
        let slot = |bar: u32| {
            let at = |edge: u32| f64::from(edge) / f64::from(BARS);
            (at(bar), at(bar + 1))
        };
        let row = |x, row: u32| {
            let y = |edge: u32| f64::from(edge) / f64::from(ROWS);
            cell(x, [y(row), y(row + 1)], false)
        };
        let mut tiled = projection();
        tiled.price_window = PriceWindow::new(Decimal::from(100), Decimal::from(200));
        let mut placed = tiled.clone();
        let bars = |summary| {
            (0..BARS).map(move |bar| quantick_orderflow::projection::HeatTile {
                slot: slot(bar),
                stretch: 1.0,
                summary,
                // Up the prices, as a summary lists them.
                cells: Arc::new((0..ROWS).rev().map(|at| row([0.0, 1.0], at)).collect()),
            })
        };
        tiled.tiles = Arc::new(bars(false).collect());
        let mut joined = tiled.clone();
        joined.tiles = Arc::new(bars(true).collect());
        let bars = (0..BARS).map(slot);
        let cells = bars.flat_map(|(x0, x1)| (0..ROWS).map(move |at| row([x0, x1], at)));
        placed.cells = Arc::new(cells.collect());
        let shown = |projection: &HeatmapProjection| {
            let layout = ProjectedLayout::new(chart, &viewport, 60, 20, BARS as usize, 0.0)
                .with_inverted(inverted);
            let moved = MarketTransform::IDENTITY.onto_axis(projection, axis);
            let layout = layout.with_transform(moved);
            let scene = heatmap_background(frame(projection, layout, &style), None);
            let mut covered = BTreeMap::new();
            for [left, top, right, bottom] in quad_rects(&scene.expect("a pane draws a layer")) {
                let width = right.min(chart.right) - left.max(chart.left);
                if width > 0.0 && top < chart.bottom && bottom > chart.top {
                    let row = [top, bottom].map(|edge| (edge * 100.0).round() as i32);
                    *covered.entry(row).or_insert(0.0) += width;
                }
            }
            covered
        };
        let placed = shown(&placed);
        assert!(!placed.is_empty(), "{name}: the bands paint");
        for (form, tiled) in [("apart", shown(&tiled)), ("joined", shown(&joined))] {
            assert!(tiled.keys().eq(placed.keys()), "{name}, {form}: the rows");
            for (row, width) in &tiled {
                let gap: f32 = width - placed[row];
                assert!(gap.abs() < 0.05, "{name}, {form}: {gap} px of row {row:?}");
            }
        }
    }
}

/// Device pixels whose centre a box covers, as a GPU samples an
/// unsmoothed mesh: `(columns, rows)`.
fn covered_pixels([x0, y0, x1, y1]: [f32; 4], pixels_per_point: f32) -> (i32, i32) {
    let centres = |from: f32, to: f32| {
        let (from, to) = (from * pixels_per_point, to * pixels_per_point);
        ((to - 0.5).ceil() - (from - 0.5).ceil()) as i32
    };
    (centres(x0, x1), centres(y0, y1))
}

/// A depth-only front slid by the tape's clock a fraction of a pixel per
/// frame. Painted where it falls, a 1.1 point line covered one device
/// column on some frames and two on others, and its 1.5 point minimum band
/// one row or two: the purple marks trembled. On whole pixels every frame
/// covers the same columns and rows.
#[test]
fn a_sliding_depth_only_front_keeps_its_pixel_size() {
    let style = OrderflowRenderStyle {
        depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(12.0);
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 800.0, 400.0), &viewport, 2, 0, 2, 0.0);

    for pixels_per_point in [1.0_f32, 1.25, 1.5] {
        for (fraction, full) in [(0.2, false), (1.0, true)] {
            let mut sizes = Vec::new();
            for step in 0..40 {
                let mut pull = event(
                    1,
                    0.25 + f64::from(step) * 0.00017,
                    LiquidityEvidence::DepthOnly,
                );
                pull.fraction = fraction;
                pull.full_removal = full;
                pull.y0 = 0.4 + f64::from(step) * 0.00013;
                pull.y1 = pull.y0 + 0.001;
                let mut projection = projection();
                projection.liquidity_events = vec![pull].into();
                let marks = DepthOnlyMarks {
                    pixels_per_point,
                    ..ZOOMED_IN
                };
                let scene = liquidity_events(frame(&projection, layout, &style), &[], marks);
                let front = *quad_rects(&scene).last().expect("a front");
                sizes.push(covered_pixels(front, pixels_per_point));
            }
            let trembles = sizes.windows(2).filter(|pair| pair[0] != pair[1]).count();

            assert_eq!(
                trembles, 0,
                "{pixels_per_point} px/pt, full={full}: the front changed size between frames: {sizes:?}"
            );
        }
    }
}

/// A frame ranked in one look's cuts paints on that look's ramp after the
/// switch, until the worker's next frame says otherwise.
#[test]
fn a_frame_paints_in_the_colours_it_was_ranked_for() {
    use quantick_orderflow::HeatColours;
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(0.0, 0.0, 1000.0, 100.0), &viewport, 60, 56, 5, 300.0);
    let mut drawn = projection();
    drawn.cells = Arc::new(vec![cell([0.2, 0.4], [0.4, 0.5], false)]);
    let paint = |projection: &HeatmapProjection, chosen: HeatColours| {
        let style = OrderflowRenderStyle {
            heat_profile: chosen.profile(),
            depth_layer: true,
            ..Default::default()
        };
        let scene = heatmap_background(frame(projection, layout, &style), None);
        format!("{:?}", scene.expect("a band").prims)
    };
    let before = paint(&drawn, HeatColours::Bluish);
    assert_ne!(before, paint(&drawn, HeatColours::Classic));
    drawn.heat_profile = Some(HeatColours::Bluish.profile());
    assert_eq!(before, paint(&drawn, HeatColours::Classic));
}

/// Rehearsal 2026-12-25: a venue that sends its book as whole images opened
/// a generation with each, 16,600 gaps in 33 minutes; a trail on one-minute
/// bars drew 4.6 million primitives a frame and fell to one frame a second.
#[test]
fn gaps_too_narrow_to_read_cost_the_pane_its_width_not_their_count() {
    let chart = rect(0.0, 0.0, 1300.0, 1250.0);
    let style = OrderflowRenderStyle::default();
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(chart, &viewport, 60, 0, 5, 300.0);
    let fill = super::heatmap::palette_of(&style).gap_fill;
    let count = 16_600;
    let step = 0.75 / f64::from(count);
    // Every stretch a gap, then every other one.
    for (covered, name) in [(0.0, "end to end"), (0.5, "apart")] {
        let mut projection = projection();
        projection.gaps = Arc::new(
            (0..count)
                .map(|at| f64::from(at) * step)
                .map(|x0| gap(x0, x0 + step * (1.0 - covered), "snapshot_replaced"))
                .collect(),
        );
        let scene = heatmap_background(frame(&projection, layout, &style), None).expect("a layer");
        let fills: Vec<[f32; 4]> = (scene.prims.iter())
            .filter_map(|prim| match prim {
                ScenePrim::Rect(corners, _, ink) if *ink == fill.into() => Some(*corners),
                _ => None,
            })
            .collect();
        assert!(
            scene.prims.len() as f32 <= 2.0 * chart.width(),
            "{name}: {} primitives",
            scene.prims.len()
        );
        let (first, last) = (
            fills.first().expect("a fill"),
            fills.last().expect("a fill"),
        );
        let end = layout.x(0.75 - step * covered);
        assert!(
            (first[0] - layout.x(0.0)).abs() < 0.01 && (last[2] - end).abs() < 0.01,
            "{name}: the fills run from the first gap to the last: {first:?} {last:?}"
        );
    }
}

/// A gap wide enough to read keeps a dashed boundary each side, also beside
/// narrow ones.
#[test]
fn a_gap_wide_enough_to_read_keeps_its_boundaries_beside_narrow_ones() {
    let chart = rect(0.0, 0.0, 1300.0, 1250.0);
    let style = OrderflowRenderStyle::default();
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(chart, &viewport, 60, 0, 5, 300.0);
    let segments = |gaps: Vec<GapPrimitive>| {
        let mut projection = projection();
        projection.gaps = Arc::new(gaps);
        let scene = heatmap_background(frame(&projection, layout, &style), None).expect("a layer");
        (scene.prims.iter())
            .filter(|prim| matches!(prim, ScenePrim::Segment(..)))
            .count()
    };
    let wide = || gap(0.25, 0.55, "sequence_gap");
    let narrow = || {
        (0..40)
            .map(|at| 0.05 + f64::from(at) * 0.0002)
            .map(|x0| gap(x0, x0 + 0.0001, "snapshot_replaced"))
    };
    assert!(
        layout.x(0.55) - layout.x(0.25) >= 3.0,
        "the wide gap is wide"
    );
    assert!(
        layout.x(0.0501) - layout.x(0.05) < 3.0,
        "the narrow gaps are narrow"
    );
    let alone = segments(vec![wide()]);
    assert!(alone > 200, "two dashed boundaries down the pane: {alone}");
    assert_eq!(segments(narrow().chain([wide()]).collect()), 2 * alone);
    assert_eq!(segments(narrow().collect()), alone, "one boundary each end");
    let lone = vec![gap(0.05, 0.0501, "snapshot_replaced")];
    assert_eq!(segments(lone), alone, "a narrow gap alone keeps both");
}

/// Each gap keeps its own fill: one a point away is not joined over covered
/// book, and one given after a gap to its right is not swallowed by it.
#[test]
fn a_narrow_gap_keeps_its_fill_apart_from_or_left_of_another() {
    let chart = rect(0.0, 0.0, 1300.0, 1250.0);
    let style = OrderflowRenderStyle::default();
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(chart, &viewport, 60, 0, 5, 300.0);
    let fill = super::heatmap::palette_of(&style).gap_fill;
    let marks = |gaps: Vec<GapPrimitive>| {
        let mut projection = projection();
        projection.gaps = Arc::new(gaps);
        let scene = heatmap_background(frame(&projection, layout, &style), None).expect("a layer");
        let count =
            |wanted: fn(&ScenePrim) -> bool| scene.prims.iter().filter(|prim| wanted(prim)).count();
        let fills: Vec<[f32; 4]> = (scene.prims.iter())
            .filter_map(|prim| match prim {
                ScenePrim::Rect(corners, _, ink) if *ink == fill.into() => Some(*corners),
                _ => None,
            })
            .collect();
        (fills, count(|prim| matches!(prim, ScenePrim::Segment(..))))
    };
    let (left, right) = (
        gap(0.0500, 0.0501, "snapshot_replaced"),
        gap(0.0876, 0.0877, "snapshot_replaced"),
    );
    let apart = layout.x(0.0876) - layout.x(0.0501);
    assert!(
        (0.5..3.0).contains(&apart),
        "a cluster, not one fill: {apart}"
    );
    let (alone, boundaries) = marks(vec![left.clone()]);
    let (ordered, shared) = marks(vec![left.clone(), right.clone()]);
    assert_eq!(ordered.len(), 2, "covered book between them stays unfilled");
    assert_eq!(ordered[0], alone[0]);
    assert_eq!(shared, boundaries, "one boundary each end of the cluster");
    let (reversed, own) = marks(vec![right, left]);
    assert_eq!(reversed.len(), 2, "the gap on the left keeps its fill");
    assert_eq!(reversed[1], alone[0]);
    assert_eq!(own, 2 * boundaries, "and its boundaries");
}
