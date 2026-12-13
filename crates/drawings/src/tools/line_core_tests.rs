use super::*;

fn chart() -> PxRect {
    PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0))
}

#[test]
fn a_segment_stops_at_its_anchors() {
    let points = [pos2(100.0, 100.0), pos2(200.0, 200.0)];
    assert_eq!(
        line_ends(chart(), &points, Extend::None),
        Some((points[0], points[1]))
    );
}

#[test]
fn a_ray_reaches_the_chart_edge_forward_only() {
    let points = [pos2(100.0, 100.0), pos2(200.0, 200.0)];
    let (tail, head) = line_ends(chart(), &points, Extend::Forward).expect("two anchors");
    assert_eq!(tail, points[0], "a ray keeps its origin anchor");
    // Slope 1 from (200,200): the bottom edge at y = 600 comes before the
    // right edge at x = 800.
    assert!(
        (head.y - 600.0).abs() < 0.01,
        "head stops on the bottom edge"
    );
    assert!((head.x - 600.0).abs() < 0.01);
}

#[test]
fn an_extended_line_reaches_both_edges() {
    let points = [pos2(100.0, 100.0), pos2(200.0, 200.0)];
    let (tail, head) = line_ends(chart(), &points, Extend::Both).expect("two anchors");
    assert!((tail.x - 0.0).abs() < 0.01 && (tail.y - 0.0).abs() < 0.01);
    assert!((head.x - 600.0).abs() < 0.01 && (head.y - 600.0).abs() < 0.01);
}

/// A pan can drag both anchors onto the same pixel; the tool must not
/// divide by zero or run the line to infinity.
#[test]
fn coincident_anchors_do_not_produce_an_infinite_line() {
    let points = [pos2(100.0, 100.0), pos2(100.0, 100.0)];
    for extend in [
        Extend::None,
        Extend::Forward,
        Extend::Backward,
        Extend::Both,
    ] {
        assert_eq!(
            line_ends(chart(), &points, extend),
            Some((points[0], points[1])),
            "{extend:?} must degenerate to the anchors themselves"
        );
    }
}

/// Extending is a *view* affordance: the anchors never move, so undo,
/// coordinates and the shared-anchor projection all keep working on the
/// two points the trader actually placed.
#[test]
fn extending_never_moves_the_anchors() {
    let points = [pos2(300.0, 400.0), pos2(500.0, 100.0)];
    for extend in [Extend::Forward, Extend::Backward, Extend::Both] {
        let before = points;
        let _ = line_ends(chart(), &points, extend);
        assert_eq!(points, before);
    }
}

#[test]
fn a_ray_is_selectable_past_its_second_anchor() {
    let points = [pos2(100.0, 100.0), pos2(200.0, 200.0)];
    let past = pos2(400.0, 400.0);
    assert!(!hit_line(chart(), &points, past, 4.0, Extend::None));
    assert!(hit_line(chart(), &points, past, 4.0, Extend::Forward));
}

#[test]
fn a_vertical_line_is_only_selectable_inside_the_chart() {
    let points = [pos2(400.0, 300.0)];
    assert!(hit_axis(
        chart(),
        &points,
        pos2(402.0, 10.0),
        4.0,
        Axis::Vertical
    ));
    assert!(
        !hit_axis(chart(), &points, pos2(402.0, 900.0), 4.0, Axis::Vertical),
        "below the chart there is no line to click"
    );
}
