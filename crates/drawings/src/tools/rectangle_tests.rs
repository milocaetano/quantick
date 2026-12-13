use super::*;
use crate::chart::PriceScale;
use crate::test_prelude::*;
use crate::{ChartPoint, Constrain, DrawingTool, ValueUnit};

fn context<'a>(
    payload: &'a RectanglePayload,
    anchors: &'a [ChartPoint],
    scale: &'a PriceScale,
) -> DrawContext<'a> {
    DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload,
        anchors,
        scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: true,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    }
}

#[test]
fn a_rectangle_exposes_all_four_corners_as_handles() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let points = [pos2(300.0, 220.0), pos2(100.0, 80.0)];
    let anchors = [ChartPoint::at(30.0, 90.0), ChartPoint::at(10.0, 110.0)];
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    let payload = RectanglePayload::default();
    let ctxt = context(&payload, &anchors, &scale);

    assert_eq!(
        TOOL.handles(chart, &points, &ctxt)
            .expect("the rectangle owns its four handles")
            .as_slice(),
        &[
            pos2(300.0, 220.0),
            pos2(100.0, 220.0),
            pos2(100.0, 80.0),
            pos2(300.0, 80.0),
        ]
    );
}

#[test]
fn every_corner_expands_and_contracts_around_its_opposite_corner() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let points = [pos2(100.0, 80.0), pos2(300.0, 220.0)];
    let anchors = [ChartPoint::at(10.0, 110.0), ChartPoint::at(30.0, 90.0)];
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    let payload = RectanglePayload::default();
    let ctxt = context(&payload, &anchors, &scale);
    let opposite = [
        pos2(300.0, 220.0),
        pos2(100.0, 220.0),
        pos2(100.0, 80.0),
        pos2(300.0, 80.0),
    ];
    let outward = [
        pos2(60.0, 40.0),
        pos2(340.0, 40.0),
        pos2(340.0, 260.0),
        pos2(60.0, 260.0),
    ];
    let inward = [
        pos2(140.0, 120.0),
        pos2(260.0, 120.0),
        pos2(260.0, 180.0),
        pos2(140.0, 180.0),
    ];

    for handle in 0..4 {
        for target in [outward[handle], inward[handle]] {
            let moved = TOOL
                .drag_handle(chart, &points, handle, target, &ctxt, Constrain::Free)
                .expect("the rectangle owns every corner drag");
            let resized = PxRect::from_two_pos(moved[0], moved[1]);
            assert!(
                resized.contains(target),
                "handle {handle} follows the pointer"
            );
            assert!(
                resized.contains(opposite[handle]),
                "handle {handle} preserves its opposite corner"
            );
        }
    }
}

#[test]
fn a_corner_may_cross_its_opposite_without_losing_resize_control() {
    let chart = PxRect::from_min_max(pos2(0.0, 0.0), pos2(500.0, 300.0));
    let points = [pos2(100.0, 80.0), pos2(300.0, 220.0)];
    let anchors = [ChartPoint::at(10.0, 110.0), ChartPoint::at(30.0, 90.0)];
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    let payload = RectanglePayload::default();
    let ctxt = context(&payload, &anchors, &scale);
    let target = pos2(340.0, 250.0);

    let moved = TOOL
        .drag_handle(chart, &points, 0, target, &ctxt, Constrain::Free)
        .expect("crossing remains a rectangle resize");
    assert_eq!(
        PxRect::from_two_pos(moved[0], moved[1]),
        PxRect::from_two_pos(target, pos2(300.0, 220.0))
    );
}

const CHART: PxRect = PxRect {
    min: pos2(0.0, 0.0),
    max: pos2(500.0, 300.0),
};
const BAND: [Px; 2] = [pos2(100.0, 80.0), pos2(300.0, 220.0)];
const MID_Y: f32 = 150.0;

fn click_at(payload: &mut RectanglePayload, x: f32) -> bool {
    TOOL.click(CHART, &BAND, pos2(x, MID_Y), payload)
}

fn double_click_at(payload: &mut RectanglePayload, x: f32) -> bool {
    TOOL.double_click(CHART, &BAND, pos2(x, MID_Y), payload)
}

fn with_context<T>(payload: &RectanglePayload, read: impl FnOnce(&DrawContext<'_>) -> T) -> T {
    let anchors = [ChartPoint::at(10.0, 110.0), ChartPoint::at(30.0, 90.0)];
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    read(&context(payload, &anchors, &scale))
}

fn hint_at(payload: &RectanglePayload, position: Px) -> Option<PointerHint> {
    with_context(payload, |ctxt| {
        TOOL.pointer_hint(CHART, &BAND, position, ctxt)
    })
}

fn point_handle_at(payload: &RectanglePayload, position: Px) -> Option<usize> {
    with_context(payload, |ctxt| {
        DrawingTool(&TOOL).hit_handle(CHART, &BAND, position, 12.0, ctxt)
    })
}

fn side_handle_at(payload: &RectanglePayload, position: Px) -> Option<usize> {
    match hint_at(payload, position)? {
        PointerHint::ResizeSide { handle } => Some(handle),
        PointerHint::ExtendSide | PointerHint::ResizeLevel { .. } => None,
    }
}

fn extent(payload: &RectanglePayload) -> (bool, bool) {
    (payload.extend_left, payload.extend_right)
}

fn right_only() -> RectanglePayload {
    RectanglePayload {
        extend_right: true,
        ..RectanglePayload::default()
    }
}

/// The sketch, left to right: the border line, the band just inside it,
/// the inside, the band just inside the right end, the right border line.
#[test]
fn each_zone_sits_where_the_sketch_puts_it() {
    let payload = RectanglePayload::default();
    let at = |x: f32| zone_at(&BAND, CHART, &payload, pos2(x, MID_Y));
    assert_eq!(at(100.0 - BORDER_PX - 1.0), None, "outside the rectangle");
    assert_eq!(at(100.0 - BORDER_PX), Some(Zone::Border(Side::Left)));
    assert_eq!(at(100.0), Some(Zone::Border(Side::Left)));
    assert_eq!(at(100.0 + BORDER_PX), Some(Zone::Border(Side::Left)));
    assert_eq!(at(100.0 + BORDER_PX + 1.0), Some(Zone::Extend(Side::Left)));
    assert_eq!(at(100.0 + EDGE_ZONE_PX), Some(Zone::Extend(Side::Left)));
    assert_eq!(at(100.0 + EDGE_ZONE_PX + 1.0), Some(Zone::Inside));
    assert_eq!(at(200.0), Some(Zone::Inside));
    assert_eq!(at(300.0 - EDGE_ZONE_PX - 1.0), Some(Zone::Inside));
    assert_eq!(at(300.0 - EDGE_ZONE_PX), Some(Zone::Extend(Side::Right)));
    assert_eq!(at(300.0 - BORDER_PX - 1.0), Some(Zone::Extend(Side::Right)));
    assert_eq!(at(300.0 - BORDER_PX), Some(Zone::Border(Side::Right)));
    assert_eq!(at(300.0 + BORDER_PX), Some(Zone::Border(Side::Right)));
    assert_eq!(at(300.0 + BORDER_PX + 1.0), None);
    assert_eq!(zone_at(&BAND, CHART, &payload, pos2(200.0, 10.0)), None);
}

/// Corners keep their corner resize: no side zone reaches them.
#[test]
fn the_corners_belong_to_no_zone() {
    let payload = RectanglePayload::default();
    for corner in [
        pos2(100.0, 80.0),
        pos2(300.0, 80.0),
        pos2(300.0, 220.0),
        pos2(100.0, 220.0),
        pos2(102.0, 84.0),
        pos2(100.0 + BORDER_PX + 2.0, 220.0 - 3.0),
    ] {
        assert_eq!(
            zone_at(&BAND, CHART, &payload, corner),
            None,
            "at {corner:?}"
        );
    }
    // Just past the corner's reach, the side line is a side line again.
    assert_eq!(
        zone_at(&BAND, CHART, &payload, pos2(100.0, 80.0 + CORNER_PX + 1.0)),
        Some(Zone::Border(Side::Left))
    );
}

/// A narrow rectangle keeps an inside: each band takes a third at most.
#[test]
fn a_narrow_rectangle_keeps_its_inside() {
    let narrow = [pos2(0.0, 0.0), pos2(30.0, 100.0)];
    let payload = RectanglePayload::default();
    let at = |x: f32| zone_at(&narrow, CHART, &payload, pos2(x, 50.0));
    assert_eq!(at(BORDER_PX + 1.0), Some(Zone::Extend(Side::Left)));
    assert_eq!(at(15.0), Some(Zone::Inside));
    assert_eq!(at(30.0 - BORDER_PX - 1.0), Some(Zone::Extend(Side::Right)));
}

/// A side already run to the chart edge has no border to drag and
/// nothing left to extend: all of it is inside.
#[test]
fn an_extended_side_is_all_inside() {
    let payload = right_only();
    let at = |x: f32| zone_at(&BAND, CHART, &payload, pos2(x, MID_Y));
    assert_eq!(at(300.0), Some(Zone::Inside));
    assert_eq!(at(300.0 - BORDER_PX - 1.0), Some(Zone::Inside));
    assert_eq!(at(495.0), Some(Zone::Inside), "the painted run is inside");
    assert_eq!(at(100.0), Some(Zone::Border(Side::Left)));
    assert_eq!(at(100.0 + BORDER_PX + 1.0), Some(Zone::Extend(Side::Left)));
}

#[test]
fn one_click_in_a_band_extends_that_side() {
    let mut payload = RectanglePayload::default();
    assert!(click_at(&mut payload, 300.0 - BORDER_PX - 2.0));
    assert_eq!(extent(&payload), (false, true), "the right band");
    assert!(click_at(&mut payload, 100.0 + BORDER_PX + 2.0));
    assert_eq!(extent(&payload), (true, true), "then the left band too");
}

#[test]
fn a_click_outside_the_bands_changes_nothing() {
    for x in [100.0, 200.0, 300.0, 50.0] {
        let mut payload = RectanglePayload::default();
        assert!(!click_at(&mut payload, x), "at x={x}");
        assert_eq!(payload, RectanglePayload::default(), "at x={x}");
    }
}

#[test]
fn a_double_click_inside_puts_back_the_original_size() {
    for x in [105.0, 200.0, 295.0, 495.0] {
        let mut payload = RectanglePayload {
            extend_left: false,
            extend_right: true,
        };
        assert!(double_click_at(&mut payload, x), "at x={x}");
        assert_eq!(payload, RectanglePayload::default(), "at x={x}");
    }
    // Already at its original size: nothing to put back.
    let mut payload = RectanglePayload::default();
    assert!(!double_click_at(&mut payload, 200.0));
}

/// The double click's first click lands in a band and extends that
/// side; the double click itself then ends at the original size.
#[test]
fn a_double_click_in_a_band_ends_at_the_original_size() {
    let mut payload = RectanglePayload::default();
    let x = 300.0 - BORDER_PX - 2.0;
    assert!(click_at(&mut payload, x));
    assert!(double_click_at(&mut payload, x));
    assert_eq!(payload, RectanglePayload::default());
}

#[test]
fn a_double_click_on_a_corner_or_a_border_changes_nothing() {
    let both = RectanglePayload {
        extend_left: true,
        extend_right: true,
    };
    let mut payload = both.clone();
    let corner = pos2(100.0, 80.0);
    assert!(!TOOL.double_click(CHART, &BAND, corner, &mut payload));
    let mut payload = right_only();
    assert!(
        !double_click_at(&mut payload, 100.0),
        "the left border line"
    );
    assert_eq!(payload, right_only());
}

/// Each zone has its own hint, so its own cursor; the inside and the
/// corners have none.
#[test]
fn each_zone_names_its_own_hint() {
    let payload = RectanglePayload::default();
    let side = |handle| Some(PointerHint::ResizeSide { handle });
    assert_eq!(
        hint_at(&payload, pos2(100.0, MID_Y)),
        side(FIRST_SIDE_HANDLE)
    );
    assert_eq!(
        hint_at(&payload, pos2(300.0, MID_Y)),
        side(SECOND_SIDE_HANDLE)
    );
    assert_eq!(
        hint_at(&payload, pos2(110.0, MID_Y)),
        Some(PointerHint::ExtendSide)
    );
    assert_eq!(
        hint_at(&payload, pos2(290.0, MID_Y)),
        Some(PointerHint::ExtendSide)
    );
    assert_eq!(hint_at(&payload, pos2(200.0, MID_Y)), None);
    assert_eq!(hint_at(&payload, pos2(100.0, 80.0)), None);
}

/// The side line is a handle of its own, named by its hint: grabbing it
/// moves that side alone, and its drag says so with the same hint.
#[test]
fn a_side_line_is_a_handle_that_moves_that_side_alone() {
    let payload = RectanglePayload::default();
    let left = side_handle_at(&payload, pos2(100.0, MID_Y)).expect("the left line grabs");
    let right = side_handle_at(&payload, pos2(300.0 + 2.0, MID_Y)).expect("the right line grabs");
    assert_ne!(left, right);
    assert_eq!(
        point_handle_at(&payload, pos2(100.0, 82.0)),
        Some(0),
        "the corner's"
    );
    assert_eq!(
        side_handle_at(&payload, pos2(100.0, 82.0)),
        None,
        "no side line there"
    );
    assert_eq!(
        point_handle_at(&payload, pos2(100.0, MID_Y)),
        None,
        "no point handle"
    );
    assert_eq!(
        side_handle_at(&payload, pos2(110.0, MID_Y)),
        None,
        "the band is no handle"
    );
    for handle in [left, right] {
        assert_eq!(
            TOOL.handle_hint(handle),
            Some(PointerHint::ResizeSide { handle })
        );
    }
    for corner in 0..4 {
        assert_eq!(TOOL.handle_hint(corner), None);
    }
    let moved = with_context(&payload, |ctxt| {
        TOOL.drag_handle(CHART, &BAND, left, pos2(60.0, 10.0), ctxt, Constrain::Free)
    })
    .expect("the rectangle owns its side drag");
    assert_eq!(moved.as_slice(), &[pos2(60.0, 80.0), pos2(300.0, 220.0)]);
    let moved = with_context(&payload, |ctxt| {
        TOOL.drag_handle(
            CHART,
            &BAND,
            right,
            pos2(250.0, 290.0),
            ctxt,
            Constrain::Free,
        )
    })
    .expect("the rectangle owns its side drag");
    assert_eq!(moved.as_slice(), &[pos2(100.0, 80.0), pos2(250.0, 220.0)]);
    // A side run to the chart edge has no line to grab.
    assert_eq!(side_handle_at(&right_only(), pos2(300.0, MID_Y)), None);
}

#[test]
fn extend_left_runs_paint_and_hit_test_to_the_chart_left_edge() {
    let payload = RectanglePayload {
        extend_left: true,
        ..RectanglePayload::default()
    };
    let rect = screen_rect(&BAND, CHART, &payload);
    assert_eq!(rect.left(), CHART.left());
    assert_eq!(rect.right(), 300.0);
    let anchors = [ChartPoint::at(10.0, 110.0), ChartPoint::at(30.0, 90.0)];
    let scale = PriceScale::from_range(80.0, 120.0, 0.0, 300.0);
    let ctxt = context(&payload, &anchors, &scale);
    assert!(TOOL.hit_test(CHART, &BAND, pos2(20.0, 80.0), 4.0, &ctxt));
}

#[test]
fn the_preset_carries_both_extensions() {
    let payload = RectanglePayload {
        extend_left: true,
        extend_right: true,
    };
    let exported = payload
        .export_preset()
        .expect("the rectangle exports its preset");
    let mut restored = RectanglePayload::default();
    assert!(restored.import_preset(&exported));
    assert_eq!(restored, payload);
}

#[test]
fn a_preset_written_before_extend_left_loads_with_it_off() {
    let old: toml::Value = toml::from_str("version = 1\nextend_right = true\n").unwrap();
    let mut payload = RectanglePayload::default();
    assert!(payload.import_preset(&old));
    assert_eq!(
        payload,
        RectanglePayload {
            extend_right: true,
            ..RectanglePayload::default()
        }
    );
}
