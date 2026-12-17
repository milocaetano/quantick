//! The bubble pass: which prints each pane paints, where, under which clip,
//! and the tape-only pane that keeps only the tape's marks.

use super::bubble_support::{
    cheap_dots, circles, empty_projection, mark, projection, radii, rect, shapes, style_for,
    tape_config,
};
use super::context::RenderContext;
use crate::flow_geometry::ProjectedLayout;
use crate::viewport::Viewport;
use quantick_appearance::scene::ScenePrim;
use quantick_engine::Side;
use quantick_orderbook::BookSide;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::TapeDotMemory;
use quantick_orderflow::{AggressionPrimitive, HeatmapProjection, LiveEdge, LiveLaneStyle};
use rust_decimal::Decimal;
use std::cell::RefCell;

/// Orientation flips the price fraction and nothing else: y mirrors
/// around the canvas's middle, x — time — never moves.
#[test]
fn an_inverted_layout_mirrors_normalized_y() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(800.0, 400.0), &viewport, 2, 0, 2, 0.0);
    let flipped = layout.with_inverted(true);
    assert_eq!(layout.y(0.25), 100.0);
    assert_eq!(flipped.y(0.25), 300.0);
    assert_eq!(flipped.x(0.5), layout.x(0.5), "time never turns over");
}

/// A frame holding one buy of one contract at `x`, on `live`'s pane.
fn single_print(x: f64, live: bool) -> HeatmapProjection {
    let mut projection = empty_projection();
    projection.aggressions.push(mark(1, live, 1, x, 0.5));
    projection
}

/// The lane's radius multiplier has to survive all the way to the circle
/// that gets drawn, and it must touch nothing outside the lane.
#[test]
fn the_lane_scale_reaches_the_bubbles_and_stops_at_the_boundary() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 4, 0, 4, 5.0);
    let style = OrderflowRenderStyle {
        bubbles: cheap_dots(2.0, 10.0),
        live_lane: LiveLaneStyle {
            radius_scale: 2.0,
            ..LiveLaneStyle::default()
        },
        ..OrderflowRenderStyle::default()
    };
    let radius = |live: bool| {
        let mut projection = single_print(0.5, live);
        projection.aggressions[0].size = 1.0;
        radii(&RenderContext::new(&projection, layout, &style))
    };
    // At full size the radius is the configured maximum, doubled inside
    // the lane and untouched outside it.
    assert_eq!(radius(false), [10.0], "history radius");
    assert_eq!(radius(true), [20.0], "lane radius");
}

/// A bubble is a disc: keeping its centre in its pane is not enough, since
/// a fat radius beside the divider still spills across it. Each print is
/// clipped to the pane it belongs to, so the two charts never draw into
/// each other.
#[test]
fn a_bubble_beside_the_divider_is_clipped_to_its_own_pane() {
    let viewport = Viewport::new();
    // Three bar slots plus a 300 px lane: the divider lands on x = 700.
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    let divider = layout.lane_left_x().expect("a lane has a boundary");
    let style = OrderflowRenderStyle {
        bubbles: cheap_dots(20.0, 20.0),
        ..OrderflowRenderStyle::default()
    };
    let clip_of = |x: f64, live: bool| {
        let projection = single_print(x, live);
        let drawn = shapes(&RenderContext::new(&projection, layout, &style));
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        drawn[0].0
    };
    // The last instant before the lane opens: a print of the candles, drawn
    // hard against the divider with a radius that would reach well past it.
    assert_eq!(clip_of(0.749, false), layout.history_rect());
    assert_ne!(clip_of(0.749, false), layout.chart_rect);
    // ...and the tape's first print is clipped the other way.
    assert_eq!(clip_of(0.751, true), layout.lane_rect());
    assert!(layout.history_rect().right <= divider);
    assert!(layout.lane_rect().left >= divider);
}

/// The bubble pass paints what each pane's switch lets through
/// (`quantick_orderflow::projection::draws_bubble` decides which), each print
/// in its own pane, and a pass with both panes off paints nothing.
#[test]
fn the_bubble_pass_paints_what_each_panes_switch_lets_through() {
    let viewport = Viewport::new();
    // Three bar slots plus a 300 px lane: the divider lands on x = 700.
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    // One print on each pane, from the same projection, so the only thing
    // that can separate them is the switch under test.
    let mut projection = empty_projection();
    for (x, live) in [(0.4_f64, false), (0.9_f64, true)] {
        projection.aggressions.push(mark(1, live, 1, x, 0.5));
    }
    let drawn = |chart: bool, lane: bool| {
        let style = OrderflowRenderStyle {
            aggression_layer: chart,
            lane_aggression_layer: lane,
            bubbles: cheap_dots(20.0, 20.0),
            ..OrderflowRenderStyle::default()
        };
        shapes(&RenderContext::new(&projection, layout, &style))
    };

    // The candles are cleared: the tape's print alone is painted, in its pane.
    let marks = drawn(false, true);
    assert_eq!(circles(&marks).len(), 1, "{marks:?}");
    assert_eq!(marks[0].0, layout.lane_rect());
    // And the other way round.
    let marks = drawn(true, false);
    assert_eq!(circles(&marks).len(), 1, "{marks:?}");
    assert_eq!(marks[0].0, layout.history_rect());
    assert!(drawn(false, false).is_empty(), "both off paints nothing");
}

/// The tape-only pane draws no candle mark and no candle dot; its tape
/// marks preserve their quantities, with area exactly proportional to volume.
#[test]
fn a_tape_only_pane_draws_the_tape_and_no_candle_marks() {
    let viewport = Viewport::new();
    let chart = rect(1000.0, 400.0);
    let mut projection = projection(vec![
        mark(1, false, 2, 0.3, 0.3),
        mark(2, false, 8, 0.3, 0.7),
        mark(3, true, 5, 0.85, 0.3),
        mark(4, true, 20, 0.85, 0.7),
    ]);
    projection.volume_dots = true;
    let mut config = tape_config(false);
    config.show_aggressions = true;
    let normal = style_for(&config);
    config.live_lane.tape_only = true;
    let tape_only = style_for(&config);
    assert!(!tape_only.aggression_layer, "no candle marks in tape only");
    assert!(!tape_only.depth_layer, "and no depth behind candles");
    assert!(tape_only.lane_aggression_layer, "the tape still draws");

    let normal_layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    // Tape only: the lane is the whole chart.
    let tape_layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, chart.width());
    assert_eq!(tape_layout.lane_left_x(), Some(chart.left));

    let listed = |style: &OrderflowRenderStyle, layout| {
        RenderContext::new(&projection, layout, style)
            .bubbles()
            .map(|mark| (mark.agg_id, mark.live))
            .collect::<Vec<_>>()
    };
    let normal_live: Vec<_> = listed(&normal, normal_layout)
        .into_iter()
        .filter(|(_, live)| *live)
        .collect();
    assert_eq!(listed(&tape_only, tape_layout), normal_live);
    assert_eq!(normal_live, vec![(3, true), (4, true)]);

    let paint = |style: &OrderflowRenderStyle, layout| {
        radii(&RenderContext::new(&projection, layout, style))
    };
    let normal_radii = paint(&normal, normal_layout);
    let tape_radii = paint(&tape_only, tape_layout);
    assert_eq!(normal_radii.len(), 4, "{normal_radii:?}");
    assert_eq!(
        tape_radii,
        vec![5.0, 10.0],
        "four times the volume has twice the radius"
    );
}

/// A native tape's marks on a `retained`-or-not tape clock at 5 s.
fn timed_context<'a>(
    projection: &'a HeatmapProjection,
    layout: ProjectedLayout<'a>,
    style: &'a OrderflowRenderStyle,
    memory: &'a RefCell<TapeDotMemory>,
) -> RenderContext<'a> {
    let edge = LiveEdge {
        now_ms: 5_000,
        window_ms: 30_000,
        reference_ms: 30_000,
        on_newest_bar: true,
    };
    RenderContext::new(projection, layout, style)
        .with_tape_time(edge, 100)
        .with_tape_price_range((90.0, 170.0))
        .with_tape_memory(memory, None)
}

/// One native-tape mark: `id` decides price, side and share as the cases
/// below list them.
fn native_mark(id: u64) -> AggressionPrimitive {
    let prices = [100, 120, 140, 160];
    let mut source = mark(id, id != 4, 4, 0.9, 0.5);
    source.price = Decimal::from(prices[id as usize - 1]);
    source.price_bucket = source.price;
    source.buy_share = [1.0, 0.0, 0.5, 1.0][id as usize - 1];
    source.buy_quantity = Decimal::from([4, 0, 2, 4][id as usize - 1]);
    if id == 2 {
        source.side = Side::Sell;
        source.consumed_side = BookSide::Bid;
    }
    source.first_timestamp_ms = 3_011 + id as i64 * 200;
    source.last_timestamp_ms = source.first_timestamp_ms;
    source.timestamp_quantity = Decimal::from(source.first_timestamp_ms) * source.quantity;
    source
}

#[test]
fn borrowing_all_visible_marks_and_copying_filtered_marks_obey_the_same_visibility_policy() {
    let viewport = Viewport::new();
    let chart = rect(1_000.0, 400.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, chart.width());
    let config = {
        let mut config = tape_config(true);
        config.show_aggressions = true;
        config
    };
    for include_hidden_candle in [false, true] {
        let mut projection = empty_projection();
        projection.volume_dots = true;
        projection.aggressions = (1..=4)
            .filter(|id| *id != 4 || include_hidden_candle)
            .map(native_mark)
            .collect();
        let original = projection.aggressions.clone();
        for (buy, sell, lane, expected) in [
            (true, true, true, vec![1, 2, 3]),
            (true, false, true, vec![1]),
            (false, true, true, vec![2]),
            (false, false, true, vec![]),
            (true, true, false, vec![]),
        ] {
            let mut style = style_for(&config);
            style.show_buy = buy;
            style.show_sell = sell;
            style.lane_aggression_layer = lane;
            let memory = RefCell::new(TapeDotMemory::default());
            let context = timed_context(&projection, layout, &style, &memory);
            let listed: Vec<_> = context.bubbles().map(|mark| mark.agg_id).collect();
            assert_eq!(listed, expected);
            assert_eq!(
                radii(&context).len(),
                expected.len(),
                "mixed and hidden-pane marks stay filtered"
            );
            assert_eq!(memory.borrow().retained_group_count(), expected.len());
            assert_eq!(
                projection.aggressions, original,
                "the source frame remains available to other layers"
            );
        }
    }
}

/// The mini-index tape joins factual dot centres with a quiet price path,
/// behind the dots, and only on a tape-only pane.
#[test]
fn the_tape_price_path_is_behind_the_dots_and_opt_in() {
    let viewport = Viewport::new();
    let chart = rect(600.0, 400.0);
    let projection = projection(vec![
        mark(1, true, 5, 0.82, 0.4),
        mark(2, true, 20, 0.92, 0.6),
    ]);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, chart.width());
    let style = style_for(&tape_config(true));
    let shown = shapes(&RenderContext::new(&projection, layout, &style));
    let position = |is: fn(&ScenePrim) -> bool| shown.iter().position(|(_, prim)| is(prim));
    let path = position(|prim| matches!(prim, ScenePrim::Segment(..)))
        .expect("a subtle line joins the tape dots");
    let dot =
        position(|prim| matches!(prim, ScenePrim::Circle(..))).expect("the dots remain visible");
    assert!(path < dot, "paint the price path behind the volume dots");

    let legacy = style_for(&tape_config(false));
    let shown = shapes(&RenderContext::new(&projection, layout, &legacy));
    assert!(
        !shown
            .iter()
            .any(|(_, prim)| matches!(prim, ScenePrim::Segment(..))),
        "the existing BTC tape is unchanged"
    );
}

#[test]
fn a_tape_path_clips_an_offscreen_excursion_without_reconnecting_visible_dots() {
    for retained in [false, true] {
        for inverted in [false, true] {
            for outside_price in [80, 140] {
                let viewport = Viewport::new();
                let chart = rect(600.0, 400.0);
                let mut projection = projection(vec![]);
                projection.aggressions = [
                    (500, 110, 4),
                    (1_500, outside_price, 10_000),
                    (2_500, 110, 1),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (time, price, quantity))| {
                    let mut mark = mark(index as u64 + 1, true, quantity, 0.5, 0.5);
                    mark.price = Decimal::from(price);
                    mark.price_bucket = mark.price;
                    mark.first_timestamp_ms = time;
                    mark.last_timestamp_ms = time;
                    mark.timestamp_quantity = Decimal::from(time) * mark.quantity;
                    mark
                })
                .collect();
                let style = style_for(&tape_config(true));
                let layout = ProjectedLayout::new(chart, &viewport, 0, 0, 1, chart.width())
                    .with_inverted(inverted);
                let memory = RefCell::new(TapeDotMemory::default());
                let edge = LiveEdge {
                    now_ms: 3_000,
                    window_ms: 3_000,
                    reference_ms: 3_000,
                    on_newest_bar: true,
                };
                let context = RenderContext::new(&projection, layout, &style)
                    .with_tape_price_range((100.0, 120.0))
                    .with_tape_time(edge, 100);
                let context = if retained {
                    context.with_tape_memory(&memory, None)
                } else {
                    context
                };
                let drawn = shapes(&context);
                let segments: Vec<_> = drawn
                    .iter()
                    .filter_map(|(clip, prim)| match prim {
                        ScenePrim::Segment(points, _) => {
                            assert_eq!(*clip, chart, "the actual painter clips to the tape");
                            Some(*points)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    segments.len(),
                    2,
                    "retain both factual segments across the excursion: retained={retained}, inverted={inverted}, outside={outside_price}"
                );
                let raw_y = (120.0 - f64::from(outside_price)) / 20.0;
                let outside_y =
                    (if inverted { 1.0 - raw_y } else { raw_y }) as f32 * chart.height();
                for segment in &segments {
                    assert!(
                        segment
                            .iter()
                            .any(|point| (point[1] - outside_y).abs() < 0.01),
                        "each segment keeps the raw offscreen endpoint, never a bridge along the boundary: {segment:?}"
                    );
                    assert!(segment.iter().any(|point| (point[1] - 200.0).abs() < 0.01));
                }
                let mut radii = radii(&context);
                assert_eq!(radii.len(), 2, "the offscreen endpoint adds no phantom dot");
                radii.sort_by(f32::total_cmp);
                assert_eq!(radii[0], 5.0);
                assert_eq!(
                    radii[1], 10.0,
                    "offscreen volume cannot set the visible reference"
                );
            }
        }
    }
}

/// Without a native tape the bubbles are the frame's own marks: placed on
/// prices `100..200` and painted on an axis of `125..225`, one at `150`
/// lands where the book's `150` row is painted now, not where it was built.
#[test]
fn a_stale_frames_own_bubble_moves_with_its_book_onto_the_axis() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(800.0, 400.0), &viewport, 2, 0, 2, 0.0);
    let style = OrderflowRenderStyle {
        bubbles: cheap_dots(4.0, 4.0),
        ..OrderflowRenderStyle::default()
    };
    let mut projection = single_print(0.25, false);
    projection.price_window =
        quantick_orderflow::projection::PriceWindow::new(Decimal::from(100), Decimal::from(200));
    let painted = |axis: (f64, f64)| {
        let context = RenderContext::new(&projection, layout, &style).with_tape_price_range(axis);
        circles(&shapes(&context))[0].0[1]
    };
    // `150` goes from half to three quarters down the 400 px axis; the
    // side's offset is the same on both.
    let moved = painted((125.0, 225.0)) - painted((100.0, 200.0));
    assert!((moved - 100.0).abs() < 1e-3, "moved with the axis: {moved}");
}
