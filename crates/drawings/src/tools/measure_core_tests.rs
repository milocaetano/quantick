use super::*;
use crate::scene::dashed_segment;
use crate::test_prelude::*;

fn anchors(from: (f32, f64, i64), to: (f32, f64, i64)) -> Vec<ChartPoint> {
    vec![
        ChartPoint::at_time(from.0, from.1, Some(from.2)),
        ChartPoint::at_time(to.0, to.1, Some(to.2)),
    ]
}

/// The whole point of the session's request: points *and* percent, on one
/// line, from one gesture.
#[test]
fn the_ruler_reads_points_and_percent() {
    let readout = readout(
        &anchors((0.0, 100.0, 0), (17.0, 101.83, 261_000)),
        BOTH_AXES,
        ValueUnit::Price,
    )
    .expect("two anchors");
    assert_eq!(readout.lines[0], "+1.83 pts   +1.83%");
    assert_eq!(readout.lines[1], "17 bars   4m 21s");
    assert_eq!(readout.rising, Some(true));
}

/// Measured on an indicator's own axis, the same gesture must not speak
/// price. `pts` is a price unit and a percent of a signed cumulative
/// series is false, not coarse — a move from -100 to +100 is not "-200%".
#[test]
fn a_measurement_on_a_band_names_the_series_instead_of_points_and_percent() {
    let readout = readout(
        &anchors((0.0, -100.0, 0), (17.0, 312.0, 261_000)),
        BOTH_AXES,
        ValueUnit::Indicator("CVD"),
    )
    .expect("two anchors");
    assert_eq!(readout.lines[0], "+412  ·  CVD");
    assert!(!readout.lines[0].contains("pts"));
    assert!(!readout.lines[0].contains('%'));
    // The time line is the same sentence on every band.
    assert_eq!(readout.lines[1], "17 bars   4m 21s");
    assert_eq!(readout.rising, Some(true));
}

#[test]
fn a_fall_is_signed_and_reads_as_a_fall() {
    let readout = readout(
        &anchors((0.0, 200.0, 0), (4.0, 180.0, 60_000)),
        BOTH_AXES,
        ValueUnit::Price,
    )
    .expect("two anchors");
    assert_eq!(readout.lines[0], "-20 pts   -10.00%");
    assert_eq!(readout.rising, Some(false));
}

/// Percent is of the *start*, so a round trip nets to zero rather than to
/// the asymmetric figure a percent-of-end would produce.
#[test]
fn percent_is_measured_against_the_starting_price() {
    assert_eq!(percent_move(50.0, 75.0), Some(50.0));
    let back = percent_move(75.0, 50.0).expect("a positive start price");
    assert!(
        (back + 100.0 / 3.0).abs() < 1e-9,
        "down from 75 to 50 is -33.33%, not the -50% a percent-of-end would give: {back}"
    );
}

/// A non-positive start price has no meaningful percentage; the readout
/// drops the figure instead of printing an infinity or a nonsense number.
#[test]
fn a_non_positive_start_price_reports_no_percent() {
    assert_eq!(percent_move(0.0, 10.0), None);
    assert_eq!(percent_move(-5.0, 10.0), None);
    let readout = readout(
        &anchors((0.0, 0.0, 0), (2.0, 10.0, 1_000)),
        BOTH_AXES,
        ValueUnit::Price,
    )
    .expect("two anchors");
    assert!(!readout.lines[0].contains('%'));
    assert!(readout.lines[0].contains("pts"));
}

/// An anchor past the newest bar has no time behind it (`ChartPoint`), so
/// the readout reports bars and stays quiet about the clock.
#[test]
fn an_untimed_anchor_reports_bars_without_inventing_a_duration() {
    let anchors = vec![
        ChartPoint::at_time(0.0, 100.0, Some(0)),
        ChartPoint::at(9.0, 110.0),
    ];
    let readout = readout(&anchors, BOTH_AXES, ValueUnit::Price).expect("two anchors");
    assert_eq!(readout.lines[1], "9 bars");
}

/// A level ruler words no move: no `0 pts`, no `0.00%`, just how long it
/// is. Price range keeps its zero line.
#[test]
fn a_flat_move_claims_no_direction() {
    let level = readout(
        &anchors((0.0, 100.0, 0), (3.0, 100.0, 5_000)),
        BOTH_AXES,
        ValueUnit::Price,
    )
    .expect("anchors");
    assert_eq!(level.lines, ["3 bars   5s"]);
    assert_eq!(level.rising, None);
    let price = readout(
        &anchors((0.0, 100.0, 0), (3.0, 100.0, 5_000)),
        PRICE_ONLY,
        ValueUnit::Price,
    )
    .expect("anchors");
    assert_eq!(price.lines, ["0 pts   +0.00%"]);
}

/// Flat means equal, not "small next to the level": on a cumulative axis
/// near a billion, half a unit is still a move and keeps its line.
#[test]
fn a_small_move_on_a_large_axis_is_not_flat() {
    let readout = readout(
        &anchors((0.0, 1e9, 0), (3.0, 1e9 + 0.5, 5_000)),
        BOTH_AXES,
        ValueUnit::Indicator("CVD"),
    )
    .expect("anchors");
    assert_eq!(readout.lines, ["+0.5  ·  CVD", "3 bars   5s"]);
    assert_eq!(readout.rising, Some(true));
}

#[test]
fn price_range_and_date_range_suppress_the_other_axis() {
    let anchors = anchors((0.0, 100.0, 0), (17.0, 110.0, 261_000));
    let price = readout(&anchors, PRICE_ONLY, ValueUnit::Price).expect("anchors");
    assert_eq!(price.lines.len(), 1);
    assert!(price.lines[0].contains('%'));
    let time = readout(&anchors, TIME_ONLY, ValueUnit::Price).expect("anchors");
    assert_eq!(time.lines.len(), 1);
    assert!(time.lines[0].contains("bars"));
}

#[test]
fn elapsed_time_coarsens_to_the_unit_that_carries_information() {
    assert_eq!(format_elapsed(450), "450ms");
    assert_eq!(format_elapsed(9_000), "9s");
    assert_eq!(format_elapsed(261_000), "4m 21s");
    assert_eq!(format_elapsed(3_900_000), "1h 5m");
    assert_eq!(format_elapsed(180_000_000), "2d 2h");
    assert_eq!(format_elapsed(-261_000), "4m 21s", "duration is unsigned");
}

#[test]
fn one_bar_is_not_pluralised() {
    let readout = readout(
        &anchors((0.0, 100.0, 0), (1.0, 100.5, 1_000)),
        TIME_ONLY,
        ValueUnit::Price,
    )
    .expect("anchors");
    assert!(readout.lines[0].starts_with("1 bar "));
}

#[test]
fn a_sub_cent_move_keeps_its_significant_digits() {
    let readout = readout(
        &anchors((0.0, 0.5, 0), (2.0, 0.500_12, 1_000)),
        PRICE_ONLY,
        ValueUnit::Price,
    )
    .expect("anchors");
    assert!(
        readout.lines[0].starts_with("+0.00012 pts"),
        "a crypto-sized move must not round to +0: {}",
        readout.lines[0]
    );
}

const CHART: PxRect = PxRect {
    min: pos2(0.0, 0.0),
    max: pos2(500.0, 300.0),
};
const LEG: [Px; 2] = [pos2(100.0, 200.0), pos2(300.0, 100.0)];

fn filled(fill_alpha: u8) -> DrawingStyle {
    DrawingStyle {
        fill_alpha,
        ..DrawingStyle::default()
    }
}

/// Every shape one measurement paints, in paint order.
fn painted(axes: Axes, style: DrawingStyle, halo: bool) -> Vec<MarkShape> {
    painted_leg(axes, style, halo, LEG)
}

fn painted_leg(axes: Axes, style: DrawingStyle, halo: bool, leg: [Px; 2]) -> Vec<MarkShape> {
    let anchors = anchors((0.0, 100.0, 0), (10.0, 110.0, 60_000));
    let mut scene = MarkScene::default();
    let measured = Measured {
        appearance: ResolvedTheme::bundled_dark(),
        anchors: &anchors,
        axes,
        unit: ValueUnit::Price,
        halo,
        primary_band: true,
        text: &crate::UNMEASURED,
    };
    paint_measure(&mut scene, CHART, style, &leg, measured);
    scene.shapes
}

/// A rectangle the measurement painted, as the assertions read it.
struct RectSeen {
    fill: PremultipliedRgba,
    stroke: Stroke,
}

fn rects_on(shapes: &[MarkShape], area: PxRect) -> Vec<RectSeen> {
    let area: quantick_chart::geometry::PixelRect = area.into();
    shapes
        .iter()
        .filter_map(|shape| match shape {
            MarkShape::Rect {
                rect, fill, stroke, ..
            } if *rect == area => Some(RectSeen {
                fill: *fill,
                stroke: *stroke,
            }),
            _ => None,
        })
        .collect()
}

fn segments(shapes: &[MarkShape]) -> Vec<([Px; 2], f32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            MarkShape::Line { from, to, stroke } => Some(([*from, *to], stroke.width)),
            _ => None,
        })
        .collect()
}

/// A dot the measurement painted, as the assertions read it.
struct DotSeen {
    center: Px,
    radius: f32,
    fill: PremultipliedRgba,
}

fn dots(shapes: &[MarkShape]) -> Vec<DotSeen> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            MarkShape::Circle {
                center,
                radius_px,
                fill,
                ..
            } => Some(DotSeen {
                center: *center,
                radius: *radius_px,
                fill: *fill,
            }),
            _ => None,
        })
        .collect()
}

/// A stored fill — an old preset, an old object — must not tint the ruler:
/// the box is a hint, never a solid rectangle over the candles.
#[test]
fn the_ruler_paints_no_fill_and_no_solid_box_whatever_the_stored_alpha() {
    let area = span_rect(CHART, LEG[0], LEG[1], BOTH_AXES);
    for fill_alpha in [0, 80, 255] {
        let shapes = painted(BOTH_AXES, filled(fill_alpha), false);
        assert!(
            rects_on(&shapes, area).is_empty(),
            "alpha {fill_alpha}: the ruler's box is dashed segments, not a rect"
        );
    }
    let measure = crate::DrawingTool::by_id("measure").expect("registered");
    assert!(!measure.supports_fill(), "the ruler offers no fill control");
    assert_eq!(measure.default_style().fill_alpha, 0, "nor opens with one");
}

/// A far end scrolled a long way off costs only the dashes on screen,
/// and each one sits where the whole side would put it: the pattern is
/// counted from the corner, not from the chart's edge.
#[test]
fn the_ruler_box_dashes_only_what_is_on_screen_in_phase() {
    let leg = [pos2(100.0, 200.0), pos2(100_000.0, 100.0)];
    let area = span_rect(CHART, leg[0], leg[1], BOTH_AXES);
    let shapes = painted_leg(BOTH_AXES, filled(0), false, leg);
    let dashes: Vec<_> = segments(&shapes)
        .into_iter()
        .filter(|(points, _)| *points != leg)
        .collect();
    let step = RULER_BOX_DASH_PX + RULER_BOX_GAP_PX;
    assert!(dashes.len() < 2 * (CHART.width() / step) as usize + 20);
    for ([start, end], _) in dashes {
        assert!(CHART.expand(step).contains(start), "{start:?} off screen");
        let along = if start.y != end.y {
            continue;
        } else if start.y == area.top() {
            start.x - area.left()
        } else if start.y == area.bottom() {
            area.right() - start.x
        } else {
            continue;
        };
        let phase = along.rem_euclid(step);
        assert!(phase.min(step - phase) < 0.05, "{start:?} out of phase");
    }
}

/// A level leg has no box to hint at: it would be drawn over the leg.
#[test]
fn a_level_ruler_draws_no_box() {
    let leg = [pos2(100.0, 150.0), pos2(300.0, 150.0)];
    let shapes = painted_leg(BOTH_AXES, filled(0), false, leg);
    assert_eq!(segments(&shapes), [(leg, filled(0).width_px)]);
    assert_eq!(dots(&shapes).len(), 2);
}

/// A zero, negative or non-finite step would never advance the walker,
/// and a non-finite side has no length to walk.
#[test]
fn a_dash_pattern_that_cannot_advance_paints_nothing() {
    let mut scene = MarkScene::default();
    let (from, to) = (pos2(0.0, 0.0), pos2(50.0, 0.0));
    let stroke = Stroke::new(1.0_f32, crate::WHITE);
    for (dash, gap) in [
        (0.0, 0.0),
        (2.0, -2.0),
        (f32::NAN, 1.0),
        (f32::INFINITY, 1.0),
    ] {
        dashed_segment(&mut scene, from, to, stroke, dash, gap);
    }
    dashed_segment(&mut scene, from, pos2(f32::NAN, 0.0), stroke, 4.0, 3.0);
    // The control: the same side at 4 + 3 is eight dashes.
    dashed_segment(&mut scene, from, to, stroke, 4.0, 3.0);
    assert_eq!(scene.shapes.len(), 8);
}

#[test]
fn the_ruler_puts_a_filled_dot_on_both_anchors() {
    let style = filled(0);
    let shapes = painted(BOTH_AXES, style, false);
    let dots = dots(&shapes);
    assert_eq!(dots.len(), 2, "one dot per anchor");
    for (dot, anchor) in dots.iter().zip(LEG) {
        assert_eq!(dot.center, anchor);
        assert_eq!(dot.radius, RULER_DOT_RADIUS_PX);
        assert_eq!(dot.fill, style.color);
    }
}

/// One solid leg corner to corner; every other segment is a short, thin
/// dash lying on one of the box's four sides.
#[test]
fn the_ruler_box_is_a_thin_dashed_outline_around_a_solid_leg() {
    let area = span_rect(CHART, LEG[0], LEG[1], BOTH_AXES);
    let shapes = painted(BOTH_AXES, filled(0), false);
    let (legs, dashes): (Vec<_>, Vec<_>) = segments(&shapes)
        .into_iter()
        .partition(|(points, _)| *points == LEG);
    assert_eq!(legs.len(), 1, "exactly one solid leg");
    let on_side = |p: Px| {
        let on_x = (p.x - area.left()).abs() < 1e-3 || (p.x - area.right()).abs() < 1e-3;
        let on_y = (p.y - area.top()).abs() < 1e-3 || (p.y - area.bottom()).abs() < 1e-3;
        on_x || on_y
    };
    // 200 px sides fit 29 dashes at 4 + 3, 100 px sides 15: 88 in all.
    assert_eq!(dashes.len(), 88);
    for ([start, end], width) in dashes {
        assert!(
            on_side(start) && on_side(end),
            "{start:?}-{end:?} is off the box"
        );
        assert!(start.distance(end) <= RULER_BOX_DASH_PX + 1e-3);
        assert!(width <= RULER_BOX_WIDTH_PX);
    }
}

/// The halo widens the leg alone: no dashes to smear, no dots to blot,
/// and no plate.
#[test]
fn the_ruler_halo_is_the_leg_alone() {
    let shapes = painted(BOTH_AXES, filled(80), true);
    assert_eq!(shapes.len(), 1, "{shapes:?}");
    assert_eq!(segments(&shapes), [(LEG, filled(80).width_px)]);
}

#[test]
fn the_ruler_interior_lets_clicks_through_even_with_a_stored_fill() {
    let style = filled(80);
    let inside = pos2(150.0, 120.0);
    assert!(!hit_measure(CHART, style, &LEG, inside, 4.0, BOTH_AXES));
    // Border, leg and anchors still take it.
    for grab in [pos2(200.0, 100.0), pos2(200.0, 150.0), LEG[0]] {
        assert!(
            hit_measure(CHART, style, &LEG, grab, 4.0, BOTH_AXES),
            "{grab:?}"
        );
    }
}

/// Price range and date range keep their filled band, its solid border
/// and its interior hit, exactly as before the ruler changed.
#[test]
fn price_and_date_range_keep_their_fill_border_and_interior_hit() {
    let style = filled(80);
    for axes in [PRICE_ONLY, TIME_ONLY] {
        let area = span_rect(CHART, LEG[0], LEG[1], axes);
        let shapes = painted(axes, style, false);
        let rects = rects_on(&shapes, area);
        assert!(rects.iter().any(|rect| rect.fill == drawing_fill(style)));
        assert!(
            rects
                .iter()
                .any(|rect| rect.stroke == drawing_stroke(style))
        );
        assert_eq!(segments(&shapes), [(LEG, style.width_px)]);
        assert!(dots(&shapes).is_empty());
        let inside = pos2(150.0, 120.0);
        assert!(hit_measure(CHART, style, &LEG, inside, 4.0, axes));
        assert!(!hit_measure(CHART, filled(0), &LEG, inside, 4.0, axes));
    }
    for id in ["price-range", "date-range"] {
        let tool = crate::DrawingTool::by_id(id).expect("registered");
        assert!(tool.supports_fill(), "{id} keeps its fill control");
    }
}
