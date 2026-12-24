//! The order-flow pane's passes: which layers each draws, in which order and
//! under which clip, as the pane's tape and FLOW decide.

use std::cell::RefCell;
use std::sync::Arc;

use quantick_orderflow::kept_screen::KeptScreen;
use quantick_orderflow::projection::{
    CARRIED_BOOK_ALPHA, FadingHeat, HeldHeat, MarketTransform, PastHeat, PastTape, PriceWindow,
};

use quantick_appearance::scene::{ScenePrim, texts};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::VisibleOrderflow;
use quantick_orderflow::projection::{TapeDotFrame, TapeDotMemory, TapeFrameInputs};
use quantick_orderflow::{BubbleRenderMode, DotRungMemory, HeatmapCell, LiveEdge, RestingSide};
use rust_decimal::Decimal;

use super::bubble_support::{
    cheap_dots, circles, empty_projection, kept_only, mark, native_config, rect, shapes, style_for,
};
use super::context::RenderContext;
use super::context::TapeProjector;
use super::heatmap::FlowFrame;
use super::lane::past_tape_edge;
use super::pane::{
    BubblePass, DepthPass, KeptFlow, KeyPass, Outgoing, OutgoingTape, TapeMemory, bubble_layers,
    depth_layers, flow_key, painted_bubbles,
};
use super::uncovered::PENDING_DEPTH_LABEL;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;
use crate::viewport::Viewport;
use quantick_appearance::scene::testkit::FixedMeasure;

/// A pane whose tape rebuilds never answer, so the bubbles draw from the frame.
struct NoRebuilds;

impl TapeProjector for NoRebuilds {
    fn project(&self, _: &RefCell<TapeDotMemory>, _: TapeFrameInputs<'_>) -> Option<TapeDotFrame> {
        None
    }
}

fn kind(prim: &ScenePrim) -> &'static str {
    match prim {
        ScenePrim::Rect(..) => "rect",
        ScenePrim::RectStroke(..) => "outline",
        ScenePrim::Plate(..) => "plate",
        ScenePrim::Text(_) => "text",
        ScenePrim::Spans(_) => "spans",
        ScenePrim::SpanRun(_) => "span run",
        ScenePrim::Line(..) => "line",
        ScenePrim::Segment(..) => "segment",
        ScenePrim::Circle(..) => "circle",
        ScenePrim::Ring(..) => "ring",
        ScenePrim::Mesh(_) => "mesh",
        ScenePrim::Quads(_) => "quads",
        ScenePrim::Polygon(..) => "polygon",
        ScenePrim::OutlinedPolygon(..) => "outlined polygon",
        ScenePrim::Dashed(..) => "dashed",
        ScenePrim::FittedText(..) => "fitted text",
        ScenePrim::BlurredRect(..) => "blurred rect",
        ScenePrim::OutlinedCircle(..) => "outlined circle",
        ScenePrim::FixedText(_) => "fixed text",
        ScenePrim::RotatedText(..) => "rotated text",
    }
}

/// One line per layer: its clip, then its prims' kinds in paint order, each
/// run of one kind counted.
fn describe(layers: &[SceneLayer]) -> Vec<String> {
    let clip = |clip: Option<FlowRect>| {
        clip.map_or("none".to_owned(), |c| {
            format!("{},{} {},{}", c.left, c.top, c.right, c.bottom)
        })
    };
    layers
        .iter()
        .map(|layer| {
            let mut runs: Vec<(&str, usize)> = Vec::new();
            for prim in &layer.prims {
                match runs.last_mut() {
                    Some((last, count)) if *last == kind(prim) => *count += 1,
                    _ => runs.push((kind(prim), 1)),
                }
            }
            let runs: Vec<_> = runs
                .iter()
                .map(|(kind, n)| format!("{kind} x{n}"))
                .collect();
            format!("clip {} [{}]", clip(layer.clip), runs.join(", "))
        })
        .collect()
}

/// A frame of four bars and a lane, its book resting one bid in the history
/// and one on the tape, with the time line live.
fn frame() -> VisibleOrderflow {
    let mut projection = empty_projection();
    let cell = |x0: f64, x1: f64| HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::from(99),
        quantity: Decimal::from(5),
        x0,
        x1,
        y0: 0.2,
        y1: 0.3,
        intensity: 0.8,
        alpha: 0.8,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    };
    projection.cells = Arc::new(vec![cell(0.1, 0.3), cell(0.85, 0.95)]);
    projection.live_now_x = Some(0.95);
    VisibleOrderflow::fixture(Arc::new(projection), 4)
}

/// The book under a live tape covers the lane; held, the frame's book stops at
/// the divider and the tape's own past book draws on the lane, uncut.
#[test]
fn a_held_tape_keeps_the_frame_book_off_its_lane_and_draws_its_own() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let style = OrderflowRenderStyle::default();
    let frame = frame();
    let held = HeldHeat {
        projection: frame.projection.clone(),
        transform: quantick_orderflow::projection::MarketTransform::IDENTITY,
        fading: None,
    };
    let pass = |held: Option<&HeldHeat>, tape_live| {
        describe(&depth_layers(
            &DepthPass {
                frame: &frame,
                layout,
                style: &style,
                kept: KeptFlow {
                    held,
                    ..kept_only(&KeptScreen::default())
                },
                tape_live,
                pointer: None,
                bbo_lines: true,
                price_range: (0.0, 1.0),
                bubbles: None,
                pixels_per_point: 1.0,
            },
            &mut (),
        ))
    };
    assert_eq!(
        pass(None, true),
        [
            "clip 0,0 400,200 [quads x1]",
            "clip 0,0 300,200 [rect x1, segment x23, text x2]",
            "clip 0,0 400,200 [segment x24]",
            "clip 0,0 400,200 []",
        ]
    );
    assert_eq!(
        pass(Some(&held), false),
        [
            "clip 0,0 300,200 [quads x1]",
            "clip 0,0 300,200 [rect x1, segment x23, text x2]",
            "clip 300,0 400,200 [quads x1]",
            "clip 0,0 400,200 [segment x24]",
            "clip 0,0 300,200 []",
        ]
    );
}

/// Seen in the app 2026-12-22: the carried bands of a replaced read, painted
/// over the new ones, lit the stretch brighter than either for a few frames.
/// It now comes up under a canvas veil from as faint as the carried bands.
#[test]
fn a_stretch_a_read_just_added_never_paints_brighter_than_it_settles() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let style = OrderflowRenderStyle::default();
    let frame = frame();
    let on_clock = |fading| HeldHeat {
        projection: frame.projection.clone(),
        transform: MarketTransform::IDENTITY,
        fading,
    };
    let quads = |fading| {
        let held = on_clock(fading);
        let layers = depth_layers(
            &DepthPass {
                frame: &frame,
                layout,
                style: &style,
                kept: KeptFlow {
                    held: Some(&held),
                    ..kept_only(&KeptScreen::default())
                },
                tape_live: false,
                pointer: None,
                bbo_lines: true,
                price_range: (0.0, 1.0),
                bubbles: None,
                pixels_per_point: 1.0,
            },
            &mut (),
        );
        let prims = layers.into_iter().flat_map(|layer| layer.prims);
        prims
            .filter_map(|prim| match prim {
                ScenePrim::Quads(quads) => Some(quads.0),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let settled = quads(None);
    let arriving = quads(Some(Arc::new(FadingHeat {
        heat: on_clock(None),
        weight: 0.9,
        regrouped: false,
    })));
    let (veil, bands) = arriving.split_last().expect("a veil");
    assert_eq!(bands, settled, "the new bands paint as they settle");
    let [red, green, blue, _] = style.canvas_background;
    let ink = super::rgba([red, green, blue], (1.0 - CARRIED_BOOK_ALPHA) * 0.9);
    assert!(!veil.is_empty());
    assert!(
        veil.iter()
            .all(|quad| quad.left == ink && quad.right == ink)
    );
}

/// The depth pass marks where each layer's stage ends, with the primitives
/// it drew, so the shell can time every layer of a held tape's frame.
#[test]
fn the_depth_pass_marks_each_layer_with_its_primitives() {
    use quantick_orderflow::frame_stages::FrameStage;
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let style = OrderflowRenderStyle::default();
    let frame = frame();
    let mut marks: Vec<(FrameStage, Option<usize>)> = Vec::new();
    let layers = super::pane::depth_layers(
        &DepthPass {
            frame: &frame,
            layout,
            style: &style,
            kept: KeptFlow {
                held: Some(&HeldHeat {
                    projection: frame.projection.clone(),
                    transform: quantick_orderflow::projection::MarketTransform::IDENTITY,
                    fading: None,
                }),
                ..kept_only(&KeptScreen::default())
            },
            tape_live: false,
            pointer: None,
            bbo_lines: true,
            price_range: (0.0, 1.0),
            bubbles: None,
            pixels_per_point: 1.0,
        },
        &mut marks,
    );

    let stages: Vec<_> = marks.iter().map(|(stage, _)| *stage).collect();
    use FrameStage::{BboLines, Coverage, HeatCells, LaneMarks, LiquidityEvents};
    let order = [
        HeatCells,
        Coverage,
        Coverage,
        HeatCells,
        BboLines,
        BboLines,
        LaneMarks,
        LiquidityEvents,
    ];
    assert_eq!(
        stages, order,
        "the book, the held tape's own, then the marks"
    );
    let marked: usize = marks.iter().filter_map(|(_, primitives)| *primitives).sum();
    // A mesh counts its quads: the heat is one mesh of many.
    let drawn: usize = (layers.iter().flat_map(|layer| &layer.prims))
        .map(|prim| match prim {
            quantick_appearance::scene::ScenePrim::Quads(quads) => quads.0.len(),
            _ => 1,
        })
        .sum();
    assert_eq!(marked, drawn, "every drawn primitive is counted once");
}

/// Bars newer than the drawn frame's last slot — the worker still building
/// the depth behind them — are marked as pending, never left as bare canvas a
/// trader reads as an empty book. One bar past the frame is the ordinary lag
/// of a bar that just opened and stays unmarked.
#[test]
fn bars_newer_than_the_drawn_frame_read_as_pending_depth() {
    let viewport = Viewport::new();
    let style = OrderflowRenderStyle::default();
    let frame = frame();
    let pending = |total_bars: usize| {
        let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, total_bars, 0, 4, 0.0);
        let layers = depth_layers(
            &DepthPass {
                frame: &frame,
                layout,
                style: &style,
                tape_live: true,
                pointer: None,
                bbo_lines: false,
                price_range: (0.0, 1.0),
                bubbles: None,
                pixels_per_point: 1.0,
                kept: kept_only(&KeptScreen::default()),
            },
            &mut (),
        );
        layers
            .iter()
            .flat_map(|layer| texts(&layer.prims))
            .filter(|text| *text == PENDING_DEPTH_LABEL)
            .count()
    };
    assert_eq!(pending(4), 0, "the frame reaches the newest bar");
    assert_eq!(pending(5), 0, "one bar behind is a bar that just opened");
    assert!(pending(8) > 0, "four bars the frame never covered");
}

/// The bubbles of a live frame, of a held tape before its past arrives, and
/// with FLOW painting the history's executions in their place.
#[test]
fn the_bubble_pass_draws_what_the_tape_and_flow_leave_it() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let mut frame = frame();
    let mut projection = empty_projection();
    projection.aggressions.push(mark(1, false, 1, 0.2, 0.5));
    frame.projection = Arc::new(projection);
    let style = OrderflowRenderStyle {
        bubbles: cheap_dots(2.0, 10.0),
        ..OrderflowRenderStyle::default()
    };
    let (dots, rungs) = (RefCell::default(), DotRungMemory::default());
    let pass = |tape_live, flow_replaces_history| {
        let pass = BubblePass {
            frame: &frame,
            layout,
            style: style.clone(),
            price_range: (90.0, 110.0),
            tick_chart: true,
            flow_replaces_history,
            dot_rungs: &rungs,
            memory: TapeMemory {
                dots: &dots,
                rebuilds: &NoRebuilds,
            },
            native_tape: true,
            tape_live,
            past_tape: None,
            screen: &KeptScreen::default(),
            carried: None,
            tape_edge: None,
            feed_gaps: &[],
            outgoing: None,
        };
        let layers = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
        layers.iter().map(|layer| layer.prims.len()).sum::<usize>()
    };
    assert!(pass(true, false) > 0, "the live frame's print draws");
    assert_eq!(pass(false, false), 0, "a held tape waits for its past");
    assert_eq!(pass(true, true), 0, "FLOW owns the history's executions");
}

/// A held tape says what its own book was merged in, never the live frame's
/// under it, nor anything before its past arrives. Without volume dots that
/// is all it says; with them it follows the held tape's own label.
#[test]
fn a_held_tape_says_its_own_merged_column() {
    let viewport = Viewport::new();
    let mut live = empty_projection();
    live.heat_column_ms = Some(15_000);
    let frame = VisibleOrderflow::fixture(Arc::new(live), 4);
    let style = OrderflowRenderStyle {
        lane_depth_layer: true,
        ..OrderflowRenderStyle::default()
    };
    let past = |column_ms| {
        let prices = PriceWindow::from_f64_range((90.0, 110.0)).unwrap();
        let grouping = frame.projection.effective_grouping;
        let mut heat = PastHeat::empty(0, 60_000, prices, grouping);
        heat.column_ms = column_ms;
        PastTape {
            end_ms: 60_000,
            window_ms: 60_000,
            block_ms: 30_000,
            from_ms: 0,
            until_ms: 60_000,
            settled_through_ms: 60_000,
            retained_from_ms: None,
            rungs: (0, 0),
            projection: Arc::new(empty_projection()),
            heat: Arc::new(heat),
        }
    };
    let (dots, rungs) = (RefCell::default(), DotRungMemory::default());
    let says = |past: Option<&PastTape>| {
        let pass = BubblePass {
            frame: &frame,
            layout: ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0),
            style: style.clone(),
            price_range: (90.0, 110.0),
            tick_chart: true,
            flow_replaces_history: false,
            dot_rungs: &rungs,
            memory: TapeMemory {
                dots: &dots,
                rebuilds: &NoRebuilds,
            },
            native_tape: true,
            tape_live: false,
            past_tape: past,
            screen: &KeptScreen::default(),
            carried: None,
            tape_edge: Some(LiveEdge::new(60_000, 60_000)),
            feed_gaps: &[],
            outgoing: None,
        };
        let layers = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
        let texts = layers.iter().flat_map(|layer| texts(&layer.prims));
        texts.map(str::to_owned).collect::<Vec<_>>()
    };
    let (exact, merged) = (past(None), past(Some(3_750)));
    assert!(says(None).is_empty());
    assert!(says(Some(&exact)).is_empty());
    assert_eq!(says(Some(&merged)), ["L2 largest per 3.8 s"]);
    let with_dots = |past| {
        let flow = FlowFrame {
            projection: &frame.projection,
            layout: ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0),
            style: &style,
            now_ms: None,
            strip: None,
        };
        let edge = Some(LiveEdge::new(60_000, 60_000));
        let layer = past_tape_edge(flow, edge, past).expect("a held tape's label");
        let texts = texts(&layer.prims);
        texts.map(str::to_owned).collect::<Vec<_>>()
    };
    let label = "past · double-click for live";
    assert_eq!(with_dots(None), [label]);
    assert_eq!(with_dots(Some(&exact)), [label]);
    let both = format!("{label} · L2 largest per 3.8 s");
    assert_eq!(with_dots(Some(&merged)), [both]);
}

/// A look whose candles' bubbles FLOW still owes has none in its own frame:
/// the replaced look's stay, with a tape beside them or without.
#[test]
fn the_candles_keep_the_replaced_bubbles_while_flow_owes_them() {
    let viewport = Viewport::new();
    let style = OrderflowRenderStyle {
        bubbles: cheap_dots(2.0, 10.0),
        ..OrderflowRenderStyle::default()
    };
    let mut projection = empty_projection();
    projection.aggressions.push(mark(1, false, 1, 0.2, 0.5));
    let tape = OutgoingTape {
        frame: Arc::new(VisibleOrderflow::fixture(Arc::new(projection), 4)),
        style: style.clone(),
        native: false,
        until_ms: None,
        past: None,
        carried: None,
    };
    let bare = frame();
    let (dots, rungs) = (RefCell::default(), DotRungMemory::default());
    for lane_px in [0.0, 100.0] {
        let drawn = |candles| {
            let pass = BubblePass {
                frame: &bare,
                layout: ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, lane_px),
                style: style.clone(),
                price_range: (90.0, 110.0),
                tick_chart: true,
                flow_replaces_history: false,
                dot_rungs: &rungs,
                memory: TapeMemory {
                    dots: &dots,
                    rebuilds: &NoRebuilds,
                },
                native_tape: true,
                tape_live: true,
                past_tape: None,
                screen: &KeptScreen::default(),
                carried: None,
                tape_edge: None,
                feed_gaps: &[],
                outgoing: Some(Outgoing {
                    tape: &tape,
                    weight: 1.0,
                    candles,
                }),
            };
            let layers = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
            layers.iter().map(|layer| layer.prims.len()).sum::<usize>()
        };
        assert!(drawn(true) > 0, "lane {lane_px}: the candles went bare");
        assert_eq!(drawn(false), 0, "lane {lane_px}: the new look has them");
    }
}

/// Without volume dots a tape held before its past is projected draws the
/// live tape's marks at the held end, and none holding a print after it.
#[test]
fn a_tape_just_held_without_volume_dots_keeps_its_prints() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let mut style = style_for(&native_config(false));
    style.bubbles.render_mode = BubbleRenderMode::Flat;
    let mut projection = empty_projection();
    projection.aggressions = [(4_000, 4_000), (7_000, 9_000), (9_000, 9_000)]
        .into_iter()
        .map(|(at_ms, last_ms): (i64, i64)| {
            let mut print = mark(at_ms as u64, true, 10, 0.75 + at_ms as f64 / 40_000.0, 0.5);
            print.last_timestamp_ms = last_ms;
            print.timestamp_quantity = Decimal::from(at_ms) * print.quantity;
            print
        })
        .collect();
    let frame = VisibleOrderflow::fixture(Arc::new(projection), 4);
    let (dots, rungs) = Default::default();
    let drawn = |now_ms, tape_live| {
        let pass = BubblePass {
            frame: &frame,
            layout,
            style: style.clone(),
            price_range: (90.0, 110.0),
            tick_chart: true,
            flow_replaces_history: false,
            dot_rungs: &rungs,
            memory: TapeMemory {
                dots: &dots,
                rebuilds: &NoRebuilds,
            },
            native_tape: true,
            tape_live,
            past_tape: None,
            screen: &KeptScreen::default(),
            carried: None,
            tape_edge: Some(LiveEdge::new(now_ms, 10_000)),
            feed_gaps: &[],
            outgoing: None,
        };
        let layers = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
        let prims = layers.into_iter().flat_map(|layer| layer.prims);
        let centers: Vec<_> = prims
            .filter_map(|prim| match prim {
                ScenePrim::Circle(center, ..) => Some(center[0]),
                _ => None,
            })
            .collect();
        centers
    };
    let live = drawn(10_000, true);
    assert_eq!(live.len(), 3, "every mark draws live: {live:?}");
    let held = drawn(8_000, false);
    assert_eq!(
        held.len(),
        1,
        "only the mark wholly before the held end: {held:?}"
    );
    assert!(
        held[0] > live[0],
        "it moved with the clock: {held:?} {live:?}"
    );
}

/// The key is a pass of its own: it stands with the bubbles hidden, keeps to
/// the candles beside FLOW's tick regions and leaves FLOW's executions to
/// FLOW's own key, and the trader can silence it.
#[test]
fn the_key_stands_without_the_bubbles_and_silences_on_its_switch() {
    // The depth map on, the history's bubbles hidden.
    let shown = OrderflowRenderStyle {
        depth_layer: true,
        aggression_layer: false,
        ..OrderflowRenderStyle::default()
    };
    let key = |style: &OrderflowRenderStyle, tick_regions, flow_replaces_history| {
        flow_key(
            KeyPass {
                chart: rect(800.0, 400.0),
                lane_width_px: 200.0,
                style: style.clone(),
                grouping_multiple: 1,
                top_inset: 0.0,
                flow_replaces_history,
                tick_regions,
            },
            &FixedMeasure,
        )
    };
    let (scene, footprint) = key(&shown, None, false).expect("the key stands");
    assert_eq!(scene.clip, Some(rect(800.0, 400.0)));
    assert!(!scene.axes, "the key resolves in the pane's own palette");
    assert!(
        footprint.left >= 0.0 && footprint.top >= 0.0 && footprint.right <= 800.0,
        "the key lands inside its area: {footprint:?}"
    );
    let said: Vec<_> = texts(&scene.prims).collect();
    assert!(
        said.contains(&"liquidity") && said.contains(&"buy aggression"),
        "the key names the depth and the tape's bubbles: {said:?}"
    );
    let (scene, _) = key(&shown, Some(&[]), true).expect("the key stands beside FLOW");
    assert_eq!(
        scene.clip,
        Some(rect(600.0, 400.0)),
        "it keeps to the candles"
    );
    let said: Vec<_> = texts(&scene.prims).collect();
    assert!(
        said.contains(&"liquidity") && !said.contains(&"buy aggression"),
        "FLOW keys its own executions: {said:?}"
    );
    let silenced = OrderflowRenderStyle {
        show_legend: false,
        ..shown
    };
    assert!(
        key(&silenced, None, false).is_none(),
        "a silenced key draws nothing"
    );
}

/// The tape's clock moved since the book was projected (a pan, a zoom, NOW
/// running on): the book still paints under the dot of its own instant, in the
/// same frame, with no projection in between.
#[test]
fn a_book_projected_on_an_older_window_paints_under_the_dots_of_its_instant() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(400.0, 200.0), &viewport, 4, 0, 4, 100.0);
    let mut style = style_for(&native_config(true));
    style.bubbles.render_mode = BubbleRenderMode::Flat;
    style.lane_depth_layer = true;
    // Projected on 0..10_000: the lane cell's left edge, x 0.85, is 4_000.
    let mut book = (*frame().projection).clone();
    book.lane_ms = Some((0, 10_000));
    let mut print = mark(1, true, 10, 0.85, 0.75);
    print.first_timestamp_ms = 4_000;
    print.last_timestamp_ms = 4_000;
    print.timestamp_quantity = Decimal::from(4_000) * print.quantity;
    book.aggressions = vec![print];
    book.volume_dots = true;
    let book = Arc::new(book);
    for (row, now_ms, window_ms) in [
        ("as projected", 10_000, 10_000),
        ("panned on", 12_000, 10_000),
        ("zoomed in", 10_000, 8_000),
        ("zoomed out", 10_000, 15_000),
    ] {
        let edge = LiveEdge::new(now_ms, window_ms);
        let frame = VisibleOrderflow {
            projection: Arc::clone(&book),
            live_edge: Some(edge),
            ..frame()
        };
        let depth = depth_layers(
            &DepthPass {
                frame: &frame,
                layout,
                style: &style,
                tape_live: true,
                pointer: None,
                bbo_lines: false,
                price_range: (0.0, 1.0),
                bubbles: None,
                pixels_per_point: 1.0,
                kept: kept_only(&KeptScreen::default()),
            },
            &mut (),
        );
        let cell_left = depth
            .iter()
            .flat_map(|layer| &layer.prims)
            .filter_map(|prim| match prim {
                ScenePrim::Quads(quads) => Some(quads.0.iter().map(|quad| quad.rect[0])),
                _ => None,
            })
            .flatten()
            .filter(|left| *left >= 300.0)
            .fold(f32::INFINITY, f32::min);
        let memory = RefCell::default();
        let context = RenderContext::new(&book, layout, &style)
            .with_tape_time(edge, 100)
            .with_tape_memory(&memory, None);
        let dots = circles(&shapes(&context));
        assert_eq!(dots.len(), 1, "{row}: the print draws");
        assert!(
            (dots[0].0[0] - cell_left).abs() < 0.01,
            "{row}: the cell starts at {cell_left}, its instant's dot at {}",
            dots[0].0[0]
        );
    }
}
