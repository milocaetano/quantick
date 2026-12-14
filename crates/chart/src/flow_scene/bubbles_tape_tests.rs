//! The bubble pass's native-tape sizing and placement: each pane's biggest
//! dot, the display gains, the camera, the price axis and the time inset.

use super::bubble::bubble_radius;
use super::bubble_support::{
    cheap_dots, circles, mark, projection, radii, rect, rect_at, shapes, sizing, style_for,
    tape_config,
};
use super::context::RenderContext;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::viewport::Viewport;
use quantick_appearance::scene::ScenePrim;
use quantick_engine::Side;
use quantick_orderbook::BookSide;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{
    TapeBubbleDisplay, TapeDotGeometry, TapeDotMemory, TapeDotView, TapeHorizontalGeometry,
};
use quantick_orderflow::{
    AggressionPrimitive, BubbleDisplayScale, BubbleRenderMode, BubbleSizeReference, DotSizing,
    HeatmapConfig, LiveEdge, PriceWindow, ViewportBubbleScale,
};
use rust_decimal::Decimal;
use std::cell::RefCell;

fn dots_style(sizing: DotSizing) -> OrderflowRenderStyle {
    OrderflowRenderStyle {
        bubbles: cheap_dots(2.0, 10.0),
        dot_sizing: Some(sizing),
        ..OrderflowRenderStyle::default()
    }
}

fn inside(rect: FlowRect, [x, y]: [f32; 2]) -> bool {
    rect.left <= x && x <= rect.right && rect.top <= y && y <= rect.bottom
}

/// With the automatic scale the biggest dot of each pane is drawn at that
/// pane's largest radius — the tape's full radius, the candles' share of it —
/// and a dot a quarter of its volume visibly smaller. All four differ.
#[test]
fn the_biggest_dot_of_each_pane_is_clearly_the_biggest() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    let style = dots_style(sizing(false, None));
    let frame = projection(vec![
        mark(1, false, 2, 0.3, 0.3),
        mark(1, false, 8, 0.3, 0.7),
        mark(1, true, 5, 0.85, 0.3),
        mark(1, true, 20, 0.85, 0.7),
    ]);
    let drawn = radii(&RenderContext::new(&frame, layout, &style));
    // Candles: 2..4 px (0.4 of 10). Tape: 2..10 px. Area follows quantity.
    let expected = [7.0_f32.sqrt(), 4.0, 28.0_f32.sqrt(), 10.0];
    assert_eq!(drawn.len(), 4, "one circle a dot: {drawn:?}");
    for (drawn, expected) in drawn.iter().zip(expected) {
        assert!((drawn - expected).abs() < 1e-3, "{drawn} vs {expected}");
    }
}

fn stable_native_style(spheres: bool) -> OrderflowRenderStyle {
    let mut style = dots_style(sizing(true, Some(Decimal::ONE)));
    style.native_tape = true;
    style.live_lane.native_tape = true;
    style.live_lane.stable_size = true;
    style.bubbles.max_radius = 15.0;
    style.bubbles.outline_width = 0.0;
    style.bubbles.show_impact_ring = false;
    style.bubbles.size_reference = BubbleSizeReference::Fixed;
    style.bubbles.size_reference_quantity = 8.0;
    if spheres {
        style.bubbles.detail_min_radius = 0.0;
        style.bubbles.render_mode = BubbleRenderMode::Sphere;
    }
    style
}

const EDGE_6S: LiveEdge = LiveEdge {
    now_ms: 6_000,
    window_ms: 6_000,
    reference_ms: 6_000,
    on_newest_bar: true,
};

/// A timed native-tape print: `quantity` at `(x, y)` on `live`'s pane, sold
/// when `sell`.
fn timed(index: usize, live: bool, quantity: i64, (x, y): (f64, f64)) -> AggressionPrimitive {
    let mut print = mark(1, live, quantity, x, y);
    if live {
        print.agg_id = index as u64 + 1;
        print.price = Decimal::from(80 - index as i64 * 30);
        print.price_bucket = print.price;
        print.first_timestamp_ms = 1_000 + index as i64 * 2_000;
        print.last_timestamp_ms = print.first_timestamp_ms;
        print.timestamp_quantity = Decimal::from(print.first_timestamp_ms) * print.quantity;
    } else {
        print.agg_id = index as u64 + 10;
    }
    print.agg_ids = vec![print.agg_id];
    if index == 1 {
        print.side = Side::Sell;
        print.consumed_side = BookSide::Bid;
        print.buy_quantity = Decimal::ZERO;
        print.buy_share = 0.0;
    }
    print
}

/// Read actual circle fills or shaded mesh vertices emitted by the pass.
/// A sphere's separator gives its exact centre; the mesh's farthest vertex
/// gives its filled radius without depending on tessellation segment counts.
fn native_painted_radii(style: &OrderflowRenderStyle) -> (Vec<f32>, Vec<f32>) {
    let viewport = Viewport::new();
    let chart = rect(1000.0, 400.0);
    let layout = ProjectedLayout::new(chart, &viewport, 3, 0, 4, 300.0);
    let mut marks = Vec::new();
    for (index, quantity) in [1, 4, 8].into_iter().enumerate() {
        let y = 0.2 + index as f64 * 0.3;
        marks.push(timed(index, true, quantity, (0.8, y)));
        marks.push(timed(index, false, quantity, (0.3, y)));
    }
    let original = marks.clone();
    let frame = projection(marks);
    let memory = RefCell::new(TapeDotMemory::default());
    let context = RenderContext::new(&frame, layout, style)
        .with_tape_price_range((0.0, 100.0))
        .with_tape_time(EDGE_6S, 100)
        .with_tape_memory(&memory, None);
    let drawn = shapes(&context);
    assert_eq!(
        frame.aggressions, original,
        "rendering retains source facts"
    );
    assert_eq!(
        memory.borrow().retained_group_count(),
        3,
        "separated native groups"
    );
    let geometry = TapeHorizontalGeometry::resolve(300.0, 400.0, &style.bubbles);
    let retained = memory.borrow().draw_retained(
        &frame.aggressions,
        TapeDotView {
            now_ms: EDGE_6S.now_ms,
            window_ms: EDGE_6S.window_ms,
            dot_window_ms: 100,
            evicted_through_ms: None,
            prices: PriceWindow::new(Decimal::ZERO, Decimal::from(100)).unwrap(),
            geometry: TapeDotGeometry {
                left_x: 0.75,
                right_x: 1.0,
                width_px: geometry.span_px,
                height_px: 400.0,
            },
        },
        style.dot_sizing.unwrap(),
        &style.bubbles,
        &[],
    );
    assert_eq!(
        retained.full_quantity,
        Decimal::ONE,
        "grouping keeps its scale"
    );
    for source in original.iter().filter(|mark| mark.live) {
        let group = retained
            .marks
            .iter()
            .find(|mark| mark.agg_ids == source.agg_ids)
            .expect("each native membership remains separate");
        assert_eq!(group.quantity, source.quantity);
        assert_eq!(group.buy_quantity, source.buy_quantity);
        assert_eq!(group.side, source.side);
        assert_eq!(group.trade_count, source.trade_count);
    }
    let mut painted_style = style.bubbles.clone();
    painted_style.sanitize();
    let mut separator_center = None;
    let (mut tape, mut candles) = (Vec::new(), Vec::new());
    for (clip, prim) in drawn {
        let (center, radius) = match prim {
            ScenePrim::Circle(center, radius, _) => {
                assert!(
                    radius < painted_style.detail_min_radius
                        || painted_style.render_mode != BubbleRenderMode::Sphere,
                    "a filled circle follows the actual dressing threshold"
                );
                (center, radius)
            }
            ScenePrim::Ring(center, ..) => {
                separator_center = Some(center);
                continue;
            }
            ScenePrim::Mesh(mesh) => {
                let center = separator_center.take().expect("a sphere has its separator");
                let radius = mesh
                    .vertices
                    .iter()
                    .map(|(point, _)| (point[0] - center[0]).hypot(point[1] - center[1]))
                    .fold(0.0, f32::max);
                assert_eq!(painted_style.render_mode, BubbleRenderMode::Sphere);
                assert!(radius + 0.001 >= painted_style.detail_min_radius);
                (center, radius)
            }
            _ => continue,
        };
        assert!(inside(clip, center));
        if center[0] >= 700.0 {
            tape.push(radius);
        } else {
            candles.push(radius);
        }
    }
    tape.sort_by(f32::total_cmp);
    candles.sort_by(f32::total_cmp);
    assert_eq!(tape.len(), 3, "one drawn disc for each tape group");
    assert_eq!(candles.len(), 3, "one drawn disc for each candle mark");
    (tape, candles)
}

#[test]
fn stable_native_fixed_display_reference_reaches_circle_and_sphere_radii() {
    for spheres in [false, true] {
        let style = stable_native_style(spheres);
        let (tape, candles) = native_painted_radii(&style);
        for (radius, quantity) in tape.iter().zip([1.0_f32, 4.0, 8.0]) {
            let expected = bubble_radius((quantity / 8.0).sqrt(), 2.0, 15.0);
            assert!(
                (radius - expected).abs() < 0.001,
                "drawn={radius}, expected={expected}"
            );
            assert!(*radius >= style.bubbles.min_radius);
        }
        assert!(tape.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(candles.iter().all(|radius| (radius - 6.0).abs() < 0.001));
    }
}

#[test]
fn fixed_native_small_prints_keep_a_visible_radius_and_quantity_order() {
    let mut style = stable_native_style(false);
    style.bubbles.size_reference_quantity = 800_000.0;
    let (tape, _) = native_painted_radii(&style);
    assert!(tape[0] >= style.bubbles.min_radius);
    assert!(tape[2] < style.bubbles.min_radius + 0.01);
    assert!(tape.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn legacy_native_reference_policies_keep_their_painted_radii() {
    for spheres in [false, true] {
        for stable in [false, true] {
            let mut style = stable_native_style(spheres);
            style.live_lane.stable_size = stable;
            if stable {
                style.bubbles.size_reference = BubbleSizeReference::VisibleP99;
            }
            let (tape, candles) = native_painted_radii(&style);
            assert!(tape.iter().all(|radius| (radius - 15.0).abs() < 0.001));
            assert!(candles.iter().all(|radius| (radius - 6.0).abs() < 0.001));
        }
    }
}

/// The viewport camera's radius gain over the tape `native_painted_radii`
/// paints: its time span is the one the Tape gain's NOW inset leaves.
fn camera_gain(style: &OrderflowRenderStyle) -> f32 {
    style.bubbles.viewport_scale.map_or(1.0, |camera| {
        let geometry = TapeHorizontalGeometry::resolve(300.0, 400.0, &style.bubbles);
        camera.radius_gain(f64::from(geometry.span_px) / 6_000.0, 400.0 / 100.0)
    })
}

const CAMERA: ViewportBubbleScale = ViewportBubbleScale {
    x_units_per_pixel: 200.0,
    price_units_per_pixel: 1.0,
};

#[test]
fn manual_native_gains_scale_actual_meshes_and_circles_independently() {
    for spheres in [false, true] {
        for viewport in [false, true] {
            let mut style = stable_native_style(spheres);
            if viewport {
                style.bubbles.viewport_scale = Some(CAMERA);
            }
            let original = style.bubbles.clone();
            let (base_tape, base_candles) = native_painted_radii(&style);
            let base_camera = camera_gain(&style);
            for gain in [0.25, 3.0] {
                style.bubbles.display_scale = BubbleDisplayScale {
                    tape: gain,
                    candle: 1.0,
                };
                let (tape, candles) = native_painted_radii(&style);
                assert_eq!(candles, base_candles);
                // The gain widens the NOW inset, and a viewport camera reads
                // its density on the span that leaves: that is its only
                // other effect on the Tape's radii.
                let camera = camera_gain(&style) / base_camera;
                for (scaled, base) in tape.iter().zip(&base_tape) {
                    assert!((scaled - base * gain * camera).abs() < 0.001);
                }
                style.bubbles.display_scale = BubbleDisplayScale {
                    tape: 1.0,
                    candle: gain,
                };
                let (tape, candles) = native_painted_radii(&style);
                assert_eq!(tape, base_tape);
                for (scaled, base) in candles.iter().zip(&base_candles) {
                    assert!((scaled - base * gain).abs() < 0.001);
                }
            }
            style.bubbles.display_scale = BubbleDisplayScale::default();
            assert_eq!(style.bubbles, original);
            assert_eq!(native_painted_radii(&style), (base_tape, base_candles));
        }
    }
}

#[test]
fn manual_legacy_gain_does_not_move_edge_clamped_centers_or_require_volume_dots() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    let mut style = dots_style(sizing(false, None));
    let mut frame = projection(vec![
        mark(1, false, 8, 0.69, 0.3),
        mark(1, true, 20, 0.999, 0.7),
    ]);
    let original = frame.aggressions.clone();
    let paint = |style: &OrderflowRenderStyle, frame: &quantick_orderflow::HeatmapProjection| {
        circles(&shapes(&RenderContext::new(frame, layout, style)))
    };
    for dots in [true, false] {
        frame.volume_dots = dots;
        if !dots {
            style.dot_sizing = None;
        }
        style.bubbles.display_scale = BubbleDisplayScale::default();
        let before = paint(&style, &frame);
        assert_eq!(before.len(), 2);
        style.bubbles.display_scale = BubbleDisplayScale {
            tape: 3.0,
            candle: 0.25,
        };
        let after = paint(&style, &frame);
        assert_eq!(after.len(), before.len());
        for ((center, radius), (old_center, old_radius)) in after.iter().zip(&before) {
            assert_eq!(center, old_center);
            let gain = if center[0] >= 700.0 { 3.0 } else { 0.25 };
            assert!((radius - old_radius * gain).abs() < 0.001);
        }
    }
    assert_eq!(frame.aggressions, original);
}

/// The Tape gain magnifies the disc after sizing, so the inset at NOW has to
/// hold the magnified disc: the newest, biggest print stays whole against the
/// lane's right edge at the shipped BTC gain and at the slider's top, its
/// centre stepping left to make the room.
#[test]
fn the_newest_dot_stays_whole_at_now_under_the_tape_gain() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    let mut newest = mark(1, true, 8, 1.0, 0.5);
    newest.price = Decimal::from(50);
    newest.price_bucket = newest.price;
    newest.first_timestamp_ms = 6_000;
    newest.last_timestamp_ms = 6_000;
    newest.timestamp_quantity = Decimal::from(6_000) * newest.quantity;
    let frame = projection(vec![newest]);
    // The painted bounds of the one mark in the lane, dressing included: a
    // gain can carry a dot past the dressing radius, from a circle to a mesh.
    let painted_dot = |gain: f32| {
        let mut style = stable_native_style(false);
        style.bubbles.display_scale = BubbleDisplayScale {
            tape: gain,
            candle: 1.0,
        };
        let memory = RefCell::new(TapeDotMemory::default());
        let context = RenderContext::new(&frame, layout, &style)
            .with_tape_price_range((0.0, 100.0))
            .with_tape_time(EDGE_6S, 100)
            .with_tape_memory(&memory, None);
        let lane = layout.lane_rect();
        let mut bounds = FlowRect::NOTHING;
        for (_, prim) in shapes(&context).iter().filter(|(clip, _)| *clip == lane) {
            let (min, max) = match prim {
                ScenePrim::Circle([x, y], radius, _) => {
                    ([x - radius, y - radius], [x + radius, y + radius])
                }
                ScenePrim::Ring([x, y], radius, stroke) => {
                    let reach = radius + stroke.width / 2.0;
                    ([x - reach, y - reach], [x + reach, y + reach])
                }
                ScenePrim::Mesh(mesh) => mesh.vertices.iter().fold(
                    ([f32::MAX; 2], [f32::MIN; 2]),
                    |(min, max), ([x, y], _)| {
                        (
                            [min[0].min(*x), min[1].min(*y)],
                            [max[0].max(*x), max[1].max(*y)],
                        )
                    },
                ),
                _ => continue,
            };
            bounds = FlowRect {
                left: bounds.left.min(min[0]),
                top: bounds.top.min(min[1]),
                right: bounds.right.max(max[0]),
                bottom: bounds.bottom.max(max[1]),
            };
        }
        assert!(bounds.is_positive(), "a dot at NOW under gain {gain}");
        bounds
    };
    let plain = painted_dot(1.0);
    let lane_right = layout.lane_rect().right;
    let middle = |bounds: FlowRect| (bounds.left + bounds.right) / 2.0;
    for gain in [1.37, 3.0] {
        let dot = painted_dot(gain);
        assert!(
            dot.right <= lane_right + 0.001,
            "gain {gain}: the dot at NOW ends at {} past the lane's {lane_right}",
            dot.right
        );
        assert!(
            dot.height() > plain.height() * gain * 0.9,
            "gain {gain} magnifies the disc: {dot:?} against {plain:?}"
        );
        assert!(middle(dot) < middle(plain), "gain {gain} widens the inset");
    }
}

#[test]
fn visible_native_display_reaches_circle_and_sphere_radii_without_changing_candles() {
    for spheres in [false, true] {
        let mut style = stable_native_style(spheres);
        let (_, old_candles) = native_painted_radii(&style);
        style.bubbles.viewport_scale = Some(CAMERA);
        let geometry = TapeHorizontalGeometry::resolve(300.0, 400.0, &style.bubbles);
        let marks = [
            mark(1, true, 1, 0.8, 0.2),
            mark(1, true, 4, 0.8, 0.5),
            mark(1, true, 8, 0.8, 0.8),
        ];
        let display = TapeBubbleDisplay::resolve(
            &style.bubbles,
            &marks,
            f64::from(geometry.span_px) / 6_000.0,
            4.0,
            geometry.max_radius,
        )
        .unwrap();
        let (tape, candles) = native_painted_radii(&style);
        assert_eq!(
            candles, old_candles,
            "Tape presentation never changes candle marks"
        );
        for (radius, quantity) in tape.iter().zip([1, 4, 8]) {
            let expected = display.draw(quantity.into()).1;
            assert!(
                (radius - expected).abs() < 0.001,
                "painted={radius}, readback={expected}"
            );
        }
    }
}

#[test]
fn cached_native_frame_uses_current_camera_and_visible_groups_for_every_paint() {
    let mut style = stable_native_style(false);
    style.bubbles.viewport_scale = Some(CAMERA);
    let mut marks = Vec::new();
    for (index, (quantity, price)) in [(1, 80), (4, 50), (8, 20), (1000, 1000)]
        .into_iter()
        .enumerate()
    {
        let mut print = mark(index as u64 + 1, true, quantity, 0.8, 0.5);
        print.price = Decimal::from(price);
        print.price_bucket = print.price;
        print.first_timestamp_ms = 1_000 + index as i64 * 1_000;
        print.last_timestamp_ms = print.first_timestamp_ms;
        print.timestamp_quantity = Decimal::from(print.first_timestamp_ms) * print.quantity;
        marks.push(print);
    }
    let original = marks.clone();
    let frame = projection(marks);
    let memory = RefCell::new(TapeDotMemory::default());
    let viewport = Viewport::new();
    let paint = |window_ms, price_high, lane_width| {
        let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, lane_width);
        let edge = LiveEdge {
            window_ms,
            ..EDGE_6S
        };
        let context = RenderContext::new(&frame, layout, &style)
            .with_tape_price_range((0.0, price_high))
            .with_tape_time(edge, 100)
            .with_tape_memory(&memory, None);
        radii(&context)
    };
    let a = paint(6_000, 100.0, 300.0);
    assert_eq!(a.len(), 3, "the offscreen whale does not draw");
    assert_eq!(memory.borrow().retained_group_count(), 4);
    assert!((a[1] / a[0] - 2.0).abs() < 0.001);
    for b in [
        paint(12_000, 100.0, 300.0),
        paint(6_000, 200.0, 300.0),
        paint(6_000, 100.0, 150.0),
        paint(6_000, 100.0, 20.0),
    ] {
        assert_eq!(b.len(), 3);
        assert!(
            b[2] < a[2],
            "each camera compression shrinks the common radius"
        );
        for index in 0..3 {
            assert!((b[index] / a[index] - b[2] / a[2]).abs() < 0.001);
        }
        assert_eq!(
            paint(6_000, 100.0, 300.0),
            a,
            "same cached frame and camera restore exactly"
        );
    }
    assert!(
        paint(6_000, 100.0, 20.0)[2] <= 10.0,
        "one shared envelope fits a narrow Tape"
    );
    let with_whale = paint(6_000, 1100.0, 300.0);
    assert_eq!(with_whale.len(), 4);
    assert!(
        with_whale[2] / with_whale[3] < 0.1,
        "visible quantity ratios remain readable"
    );
    assert_eq!(
        paint(6_000, 100.0, 300.0),
        a,
        "a hidden whale stops setting the reference"
    );
    assert_eq!(
        frame.aggressions, original,
        "drawing cannot rewrite source facts"
    );
}

/// Every filled disc centre of the pass over `frame` at the 100..120 axis,
/// top to bottom.
fn centers(
    frame: &quantick_orderflow::HeatmapProjection,
    tape_only: bool,
    inverted: bool,
) -> Vec<[f32; 2]> {
    let viewport = Viewport::new();
    let chart = rect(1000.0, 400.0);
    let layout =
        ProjectedLayout::new(chart, &viewport, 0, 0, 1, chart.width()).with_inverted(inverted);
    let style = style_for(&tape_config(tape_only));
    let context = RenderContext::new(frame, layout, &style).with_tape_price_range((100.0, 120.0));
    let mut centers: Vec<_> = circles(&shapes(&context))
        .into_iter()
        .map(|c| c.0)
        .collect();
    centers.sort_by(|a, b| a[1].total_cmp(&b[1]));
    centers
}

#[test]
fn cached_tape_prices_follow_the_current_axis_before_merging() {
    // The worker's stale mapping places both at one pixel, while the current
    // axis separates their factual prices by 200 px. They must stay two dots.
    let mut lower = mark(1, true, 10, 0.5, 0.5);
    lower.price = Decimal::from(105);
    let mut upper = mark(2, true, 40, 0.5, 0.5);
    upper.price = Decimal::from(115);
    let frame = projection(vec![lower, upper]);
    let drawn = centers(&frame, true, false);
    assert_eq!(
        drawn.len(),
        2,
        "old y must not merge separate current prices"
    );
    assert!((drawn[0][1] - 100.0).abs() < 0.01, "{drawn:?}");
    assert!((drawn[1][1] - 300.0).abs() < 0.01, "{drawn:?}");
    assert_eq!(
        frame.aggressions[0].y, 0.5,
        "cached input remains immutable"
    );
}

#[test]
fn a_cached_offscreen_dot_reappears_at_its_current_price_in_both_orientations() {
    let mut dot = mark(1, true, 10, 0.5, 2.0);
    dot.price = Decimal::from(105);
    let frame = projection(vec![dot]);
    for (inverted, expected_y) in [(false, 300.0), (true, 100.0)] {
        let drawn = centers(&frame, true, inverted);
        assert_eq!(drawn.len(), 1, "visibility must use the current axis");
        assert!((drawn[0][1] - expected_y).abs() < 0.01, "{drawn:?}");
    }
}

#[test]
fn an_ordinary_btc_lane_retains_its_published_price_mapping() {
    let mut dot = mark(1, true, 10, 0.5, 0.2);
    dot.price = Decimal::from(105);
    let drawn = centers(&projection(vec![dot]), false, false);
    assert_eq!(drawn.len(), 1);
    assert!((drawn[0][1] - 80.0).abs() < 0.01, "{drawn:?}");
}

#[test]
fn short_tape_axes_keep_extreme_forming_discs_whole_without_moving_their_price() {
    for height in [32.0, 120.0, 400.0, 800.0] {
        for forming_price in [100, 120] {
            for inverted in [false, true] {
                let viewport = Viewport::new();
                let chart = rect_at([20.0, 30.0], [600.0, height]);
                let mut style = style_for(&tape_config(true));
                style.bubbles.max_radius = 18.0;
                let geometry =
                    TapeHorizontalGeometry::resolve(chart.width(), chart.height(), &style.bubbles);
                let other_price = 220 - forming_price;
                let mut earlier = mark(1, true, 1, 0.25, 0.5);
                earlier.price = Decimal::from(other_price);
                let mut forming = mark(2, true, 4, 1.0, 0.5);
                forming.price = Decimal::from(forming_price);
                let frame = projection(vec![earlier, forming]);
                let axis = crate::geometry::tape_price_window(
                    Some((100.0, 120.0)),
                    Some(f64::from(forming_price)),
                    None,
                    chart.top,
                    chart.bottom,
                    geometry.price_inset_px,
                )
                .unwrap()
                .with_inverted(inverted);
                let layout = ProjectedLayout::new(chart, &viewport, 0, 0, 1, chart.width())
                    .with_inverted(inverted);
                let context =
                    RenderContext::new(&frame, layout, &style).with_tape_price_range(axis.range());
                let mut discs = circles(&shapes(&context));
                discs.sort_by(|a, b| a.1.total_cmp(&b.1));
                assert_eq!(discs.len(), 2, "both factual prices remain visible");
                assert!(
                    (discs[1].1 / discs[0].1 - 2.0).abs() < 1e-5,
                    "four times the volume must retain four times the disc area"
                );
                for ((center, radius), price) in
                    [(discs[0], other_price), (discs[1], forming_price)]
                {
                    assert!(
                        (center[1] - axis.y(f64::from(price))).abs() < 0.01,
                        "padding the axis must not nudge a dot away from its factual price"
                    );
                    let bounds = FlowRect {
                        left: center[0] - radius,
                        top: center[1] - radius,
                        right: center[0] + radius,
                        bottom: center[1] + radius,
                    };
                    assert!(
                        chart.left <= bounds.left
                            && chart.top <= bounds.top
                            && bounds.right <= chart.right
                            && bounds.bottom <= chart.bottom,
                        "height={height} forming={forming_price} inverted={inverted}: {center:?} {radius}"
                    );
                }
                if height == 800.0 {
                    assert_eq!(discs[1].1, 18.0, "normal pane sizes stay unchanged");
                }
            }
        }
    }
}

/// A native-tape config with the lit lane on and depth averaging as given.
fn native_config(depth_time_averaging: bool) -> HeatmapConfig {
    let mut config = tape_config(false);
    config.live_lane.native_tape = true;
    config.live_lane.depth_time_averaging = depth_time_averaging;
    config.show_aggressions = true;
    config.live_lane.enabled = true;
    config.live_lane.show_aggressions = true;
    config
}

/// Without depth time-averaging a native tape keeps the legacy display: its
/// book, reduction fronts and picking stay on the linear lane the approved
/// WIN tape paints, while its dots keep their own inset.
///
/// The opening instant itself is left out: there a legacy front belongs to
/// the candles' viewport, as on main.
#[test]
fn native_book_without_averaging_keeps_the_linear_lane() {
    for width in [100.0, 600.0] {
        for fraction in [0.01, 0.1, 0.9, 1.0] {
            let viewport = Viewport::new();
            let chart = rect_at([20.0, 30.0], [width, 400.0]);
            let mut style = style_for(&native_config(false));
            style.bubbles.max_radius = 48.0;
            style.bubbles.render_mode = BubbleRenderMode::Flat;
            let frame = projection(vec![mark(1, true, 10, fraction, 0.5)]);
            let layout = ProjectedLayout::new(chart, &viewport, 0, 0, 1, chart.width());
            let context = RenderContext::new(&frame, layout, &style);
            assert_eq!(context.layout.tape_geometry, None);
            let linear = chart.left + fraction as f32 * width;
            let held = RenderContext::new(&frame, layout.with_lane_only(), &style);
            assert!((held.layout.x(fraction) - linear).abs() < 0.001);
            let front = context.layout.event_band(fraction, 0.4, 0.6, 1.0);
            let hit = context.layout.band(fraction, 1.0, 0.4, 0.6, 1.0);
            assert!((front.x - linear).abs() < 0.001, "the front stays linear");
            assert!((hit.left - linear).abs() < 0.001, "the book stays linear");
            let inset = chart.left
                + TapeHorizontalGeometry::resolve(
                    width,
                    chart.height(),
                    &style.sanitized().bubbles,
                )
                .x(fraction);
            let centers: Vec<_> = circles(&shapes(&context)).iter().map(|c| c.0[0]).collect();
            assert_eq!(centers.len(), 1, "the factual dot is drawn once");
            assert!(
                (centers[0] - inset).abs() < 0.001,
                "the dot keeps its inset"
            );
        }
    }
}

/// A native tape with depth time-averaging uses one clock for discs, factual
/// reduction fronts and L2 picking.
#[test]
fn native_book_and_reductions_share_the_bubble_time_axis() {
    for width in [100.0, 600.0] {
        for fraction in [0.0, 0.01, 0.1, 0.9, 1.0] {
            let viewport = Viewport::new();
            let chart = rect_at([20.0, 30.0], [width, 400.0]);
            let mut style = style_for(&native_config(true));
            style.bubbles.max_radius = 48.0;
            // Dressing is clamped at 32px; use a flat factual disc so the
            // geometry assertion does not mistake a sphere mesh for no mark.
            style.bubbles.render_mode = BubbleRenderMode::Flat;
            let frame = projection(vec![mark(1, true, 10, fraction, 0.5)]);
            let layout = ProjectedLayout::new(chart, &viewport, 0, 0, 1, chart.width());
            let context = RenderContext::new(&frame, layout, &style);
            let geometry =
                TapeHorizontalGeometry::resolve(width, chart.height(), &style.sanitized().bubbles);
            let expected = chart.left + geometry.x(fraction);
            let mut held = projection(Vec::new());
            held.volume_dots = false;
            let held_context = RenderContext::new(&held, layout.with_lane_only(), &style);
            assert!(
                (held_context.layout.x(fraction) - expected).abs() < 0.001,
                "a held book keeps the same native inset without aggression primitives"
            );
            let front = context.layout.event_band(fraction, 0.4, 0.6, 1.0);
            let hit = context.layout.band(fraction, 1.0, 0.4, 0.6, 1.0);
            assert!((front.x - expected).abs() < 0.001);
            assert!((hit.left - expected).abs() < 0.001);
            let discs = circles(&shapes(&context));
            assert_eq!(
                discs.len(),
                1,
                "the factual native boundary bubble is drawn once"
            );
            let center = discs[0].0;
            assert!(
                (center[0] - front.x).abs() < 0.001,
                "book consumption and bubble must occupy the same instant"
            );
            assert!(inside(hit, center), "the painted cell is the hovered cell");
        }
    }
}

/// The frame's context resolves the native tape's geometry from its style, over
/// the lane's width and the chart's height: the mapping the book and dots share.
#[test]
fn the_context_hands_the_layout_its_native_tape_geometry() {
    let viewport = Viewport::new();
    let chart = rect_at([20.0, 30.0], [600.0, 400.0]);
    let mut config = tape_config(true);
    config.live_lane.enabled = true;
    config.live_lane.depth_time_averaging = true;
    let style = OrderflowRenderStyle::from_config(&config, [0, 0, 0, 255]);
    let frame = projection(Vec::new());
    let layout = ProjectedLayout::new(chart, &viewport, 1, 0, 2, 250.0);
    let expected = TapeHorizontalGeometry::from_style(&style, 250.0, 400.0);
    assert!(expected.is_some(), "an averaged native tape");
    let context = RenderContext::new(&frame, layout, &style);
    assert_eq!(context.layout.tape_geometry, expected);
}

/// The depth pass carves the eaten wall around each bubble as it is painted:
/// every cut is centred on its painted disc, at its painted radius, on the
/// tape and on the candles alike; a print that ate liquidity but has no dot
/// on screen cuts nothing, and a print that ate none cuts nothing either.
#[test]
fn each_cut_follows_its_painted_dot_and_no_dot_cuts_nothing() {
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(rect(1000.0, 400.0), &viewport, 3, 0, 4, 300.0);
    let style = stable_native_style(false);
    let mut marks = Vec::new();
    for (index, quantity) in [1, 4, 8].into_iter().enumerate() {
        let y = 0.2 + index as f64 * 0.3;
        for mut print in [
            timed(index, true, quantity, (0.8, y)),
            timed(index, false, quantity, (0.3, y)),
        ] {
            // The middle level ate nothing.
            print.matched_fraction = if index == 1 { 0.0 } else { 0.5 };
            marks.push(print);
        }
    }
    // Ate liquidity, but traded below the candle axis: no dot, no cut.
    let mut below = timed(3, false, 8, (0.3, 1.4));
    below.matched_fraction = 1.0;
    marks.push(below);
    let frame = projection(marks);
    let memory = RefCell::new(TapeDotMemory::default());
    let context = RenderContext::new(&frame, layout, &style)
        .with_tape_price_range((0.0, 100.0))
        .with_tape_time(EDGE_6S, 100)
        .with_tape_memory(&memory, None);
    let painted = super::bubbles::painted_bubbles(&context);
    let discs = circles(&shapes(&context.with_painted(Some(&painted))));
    assert_eq!(discs.len(), 6, "a dot per level on each pane: {discs:?}");
    assert_eq!(
        painted.cuts.len(),
        4,
        "the two outer levels of each pane ate liquidity: {:?}",
        painted.cuts
    );
    let lane = layout.lane_rect();
    let on_tape = painted.cuts.iter().filter(|cut| cut.pane == lane).count();
    assert_eq!(on_tape, 2, "the tape's dots cut on the tape");
    for cut in &painted.cuts {
        assert!(
            discs
                .iter()
                .any(|&(center, radius)| center == cut.center && radius == cut.radius),
            "{cut:?} is centred on no painted disc of its size: {discs:?}"
        );
    }
}
