use super::*;
use crate::{ChartPoint, DrawingTool, Drawings};
use quantick_alerts::Operator;
fn drawing(tool: &str, anchors: &[(f32, f64)]) -> crate::Drawing<DrawingTool> {
    let mut drawings = Drawings::default();
    let tool = DrawingTool::by_id(tool).unwrap();
    for &(bar, price) in anchors {
        drawings.place(tool, ChartPoint::at_time(bar, price, Some(1)));
    }
    drawings.items()[0].clone()
}
#[test]
fn alert_projection_preserves_geometry_and_ignores_style() {
    let mut mark = drawing("trend-line", &[(0.0, 100.0), (10.0, 110.0)]);
    let geometry = project(&mark).unwrap();
    mark.hidden = true;
    mark.locked = true;
    mark.style.width_px = 3.0;
    assert_eq!(project(&mark), Ok(geometry));
    mark.foreign_market = true;
    assert_eq!(project(&mark), Err(Unavailable::OutsideTimeDomain));
    mark.foreign_market = false;
    mark.off_series = true;
    assert_eq!(project(&mark), Err(Unavailable::OutsideTimeDomain));
}
#[test]
fn alert_projection_rectangle_and_channel_extensions() {
    let mut rectangle = drawing("rectangle", &[(10.0, 100.0), (0.0, 110.0)]);
    rectangle.payload = Box::new(crate::RectanglePayload {
        extend_left: true,
        extend_right: true,
    });
    assert_eq!(
        project(&rectangle),
        Ok(Geometry::Rectangle {
            first: Point {
                coordinate: -f64::MAX,
                price: 110.0
            },
            second: Point {
                coordinate: f64::MAX,
                price: 100.0
            },
        })
    );
    let mut channel = drawing(
        "parallel-channel",
        &[(0.0, 100.0), (10.0, 110.0), (5.0, 115.0)],
    );
    let Geometry::Channel { line, offset } = project(&channel).unwrap() else {
        panic!("channel projection");
    };
    assert_eq!(offset, 10.0);
    assert_eq!(line.first.coordinate, 0.0);
    channel.points[1].bar = 0.0;
    assert_eq!(project(&channel), Err(Unavailable::InvalidGeometry));
}
fn line_of(tool: &str, anchors: &[(f32, f64)]) -> Line {
    match project(&drawing(tool, anchors)) {
        Ok(Geometry::Line(line)) => line,
        other => panic!("{tool} should project to a line, got {other:?}"),
    }
}
fn ends(line: Line) -> (f64, f64, f64, f64, bool, bool) {
    (
        line.first.coordinate,
        line.first.price,
        line.second.coordinate,
        line.second.price,
        line.extend_left,
        line.extend_right,
    )
}
#[test]
fn alert_projection_line_family_extends_as_painted() {
    let segment = line_of("trend-line", &[(0.0, 100.0), (10.0, 110.0)]);
    assert_eq!(ends(segment), (0.0, 100.0, 10.0, 110.0, false, false));
    let forward = line_of("ray", &[(0.0, 100.0), (10.0, 110.0)]);
    assert_eq!(ends(forward), (0.0, 100.0, 10.0, 110.0, false, true));
    let backward = line_of("ray", &[(10.0, 100.0), (0.0, 110.0)]);
    assert_eq!(ends(backward), (10.0, 100.0, 0.0, 110.0, true, false));
    let infinite = line_of("extended-line", &[(0.0, 100.0), (10.0, 110.0)]);
    assert_eq!(ends(infinite), (0.0, 100.0, 10.0, 110.0, true, true));
    let arrow = line_of("arrow", &[(0.0, 100.0), (10.0, 110.0)]);
    assert_eq!(ends(arrow), (0.0, 100.0, 10.0, 110.0, false, false));
}
#[test]
fn alert_projection_off_series_keeps_only_the_full_width_level() {
    let mut level = drawing("horizontal-line", &[(4.0, 105.5)]);
    level.off_series = true;
    assert!(matches!(project(&level), Ok(Geometry::Line(_))));
    level.foreign_market = true;
    assert_eq!(project(&level), Err(Unavailable::OutsideTimeDomain));
    for (tool, anchors) in [
        ("horizontal-ray", &[(4.0, 105.5)][..]),
        ("ray", &[(0.0, 100.0), (10.0, 110.0)][..]),
    ] {
        let mut mark = drawing(tool, anchors);
        mark.off_series = true;
        assert_eq!(
            project(&mark),
            Err(Unavailable::OutsideTimeDomain),
            "{tool}"
        );
    }
}
#[test]
fn alert_projection_horizontal_tools_need_one_anchor() {
    let level = line_of("horizontal-line", &[(4.0, 105.5)]);
    assert_eq!(ends(level), (4.0, 105.5, 5.0, 105.5, true, true));
    let ray = line_of("horizontal-ray", &[(4.0, 105.5)]);
    assert_eq!(ends(ray), (4.0, 105.5, 5.0, 105.5, false, true));
    let mut empty = drawing("horizontal-line", &[(4.0, 105.5)]);
    empty.points.clear();
    assert_eq!(project(&empty), Err(Unavailable::InvalidGeometry));
}
/// Feed one projected drawing to a fresh alert book, one trade per
/// `(coordinate, price)`, and count what fired.
fn fired(mark: &crate::Drawing<DrawingTool>, op: Operator, path: &[(f64, f64)]) -> usize {
    use quantick_alerts::{
        AlertBook, AlertCommand, AlertId, AlertInput, AlertSpec, BarIdentity, BoundedEvents,
        DrawingFact, DurableDrawingRef, Expiration, FORMAT_VERSION, Frequency, MarketRef,
        Notification, ObservationKind, Predicate, SourceContext, TargetRef,
    };
    let target = DurableDrawingRef {
        workspace: "desk".into(),
        origin: "one".into(),
        pane: "main".into(),
        drawing: 1,
        incarnation: "mark".into(),
    };
    let spec = AlertSpec {
        version: FORMAT_VERSION,
        id: AlertId(0),
        name: "line".into(),
        market: MarketRef {
            source: SourceContext::Live {
                feed: "test".into(),
            },
            symbol: "WIN".into(),
            aggregation: "tick:1".into(),
        },
        conditions: vec![Predicate {
            operator: op,
            target: TargetRef::Drawing(target.clone()),
        }],
        frequency: Frequency::PerBar,
        expiration: Expiration::Never,
        message: String::new(),
        notification: Notification {
            popup: false,
            toast: true,
            sound: None,
            sound_seconds: None,
        },
    };
    let mut book = AlertBook::default();
    book.command(AlertCommand::Create(spec.clone()), 0).unwrap();
    let facts = [DrawingFact {
        target: &target,
        revision: 1,
        geometry: project(mark),
    }];
    let mut out = BoundedEvents::new(16);
    for (sequence, &(coordinate, price)) in (0u64..).zip(path) {
        let input = AlertInput {
            market: &spec.market,
            utc_ms: 0,
            session_ms: sequence,
            bar: BarIdentity { epoch: 1, sequence },
            kind: ObservationKind::Trade,
            coordinate,
            price,
            availability: Ok(()),
            drawings: &facts,
        };
        book.evaluate(&input, &mut out);
    }
    out.len()
}
#[test]
fn alert_line_family_fires_on_the_painted_line() {
    // A horizontal line holds its level on both sides of its anchor.
    let level = drawing("horizontal-line", &[(4.0, 100.0)]);
    let path = [(0.0, 99.0), (1.0, 101.0), (8.0, 99.0)];
    assert_eq!(fired(&level, Operator::Crossing, &path), 2);
    // A horizontal ray exists only from its anchor rightwards.
    let ray = drawing("horizontal-ray", &[(4.0, 100.0)]);
    let before = [(0.0, 99.0), (1.0, 101.0), (2.0, 99.0)];
    assert_eq!(fired(&ray, Operator::Crossing, &before), 0);
    let after = [(5.0, 99.0), (6.0, 101.0), (9.0, 99.0)];
    assert_eq!(fired(&ray, Operator::Crossing, &after), 2);
    // A sloped ray keeps rising past its second anchor: at bar 10 it
    // stands at 110, so 109 is below it and 111 above.
    let sloped = drawing("ray", &[(0.0, 100.0), (2.0, 102.0)]);
    let past = [(10.0, 109.0), (11.0, 112.0)];
    assert_eq!(fired(&sloped, Operator::CrossingUp, &past), 1);
    let segment = drawing("trend-line", &[(0.0, 100.0), (2.0, 102.0)]);
    assert_eq!(fired(&segment, Operator::CrossingUp, &past), 0);
}
#[test]
fn alert_channel_rings_both_ways_where_it_is_painted() {
    // The band is `100 + bar ..= 110 + bar`.
    let forward = [(0.0, 100.0), (10.0, 110.0), (5.0, 115.0)];
    let backward = [(10.0, 110.0), (0.0, 100.0), (5.0, 115.0)];
    let inside_span = [(1.0, 95.0), (2.0, 105.0), (3.0, 120.0)];
    let past_right_end = [(12.0, 100.0), (13.0, 118.0), (14.0, 140.0)];
    // "Right" is past the second anchor, as the channel is painted, so a
    // channel drawn leftwards swaps the two flags.
    for (row, anchors, extend_left, extend_right, later) in [
        ("segment", forward, false, false, 0),
        ("extended right", forward, false, true, 1),
        ("drawn leftwards, extended left", backward, true, false, 1),
        ("drawn leftwards, extended right", backward, false, true, 0),
    ] {
        let mut channel = drawing("parallel-channel", &anchors);
        channel.payload = Box::new(crate::ChannelPayload {
            midline: true,
            extend_left,
            extend_right,
        });
        for op in [Operator::Entering, Operator::Exiting] {
            assert_eq!(fired(&channel, op, &inside_span), 1, "{row} {op:?}");
            assert_eq!(fired(&channel, op, &past_right_end), later, "{row} {op:?}");
        }
    }
}
#[test]
fn alert_target_kind_names_every_addressable_tool() {
    for tool in [
        "trend-line",
        "arrow",
        "ray",
        "extended-line",
        "horizontal-line",
        "horizontal-ray",
    ] {
        assert_eq!(target_kind(tool), Some(TargetKind::Line), "{tool}");
    }
    assert_eq!(target_kind("parallel-channel"), Some(TargetKind::Channel));
    assert_eq!(target_kind("rectangle"), Some(TargetKind::Rectangle));
    for tool in ["vertical-line", "fib-retracement", "triangle", "text"] {
        assert_eq!(target_kind(tool), None, "{tool}");
        assert_eq!(
            project(&drawing(tool, &[(0.0, 100.0), (10.0, 110.0), (5.0, 105.0)])),
            Err(Unavailable::UnsupportedDrawing),
            "{tool}"
        );
    }
}

/// The alarm clock sits just above the drawing, inside the chart, with a gap
/// to the right border and to the grab points.
#[test]
fn the_alarm_mark_sits_on_the_drawing_and_clear_of_its_handles() {
    let area = PxRect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 300.0));
    for (row, tool, anchors, mark) in [
        (
            "level",
            "horizontal-line",
            &[(100.0, 50.0)][..],
            Some((390.0, 43.0)),
        ),
        (
            "level, anchor at the end",
            "horizontal-line",
            &[(390.0, 50.0)],
            Some((378.0, 43.0)),
        ),
        (
            "falling segment",
            "trend-line",
            &[(100.0, 100.0), (200.0, 200.0)],
            Some((195.0, 188.0)),
        ),
        (
            "ray to the edge",
            "ray",
            &[(100.0, 100.0), (200.0, 100.0)],
            Some((390.0, 93.0)),
        ),
        (
            "past the axis",
            "trend-line",
            &[(300.0, 100.0), (600.0, 100.0)],
            Some((390.0, 93.0)),
        ),
        (
            "rectangle top",
            "rectangle",
            &[(100.0, 200.0), (300.0, 80.0)],
            Some((288.0, 73.0)),
        ),
        (
            "channel",
            "parallel-channel",
            &[(100.0, 100.0), (300.0, 100.0), (200.0, 60.0)],
            Some((288.0, 93.0)),
        ),
        ("off screen", "horizontal-line", &[(100.0, 900.0)], None),
        (
            "short segment: past its end",
            "trend-line",
            &[(100.0, 100.0), (110.0, 100.0)],
            Some((122.0, 93.0)),
        ),
        (
            "short segment at the border",
            "trend-line",
            &[(380.0, 100.0), (390.0, 100.0)],
            None,
        ),
    ] {
        let points: Vec<Px> = anchors.iter().map(|&(x, y)| pos2(x, y)).collect();
        let at = mark_point(tool, &points, &points, area);
        assert_eq!(at, mark.map(|(x, y)| pos2(x, y)), "{row}");
    }
}
