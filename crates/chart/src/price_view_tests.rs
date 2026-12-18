use super::*;

const AUTO: (f64, f64) = (100.0, 110.0);

#[test]
fn auto_by_default() {
    let v = PriceView::new();
    assert!(v.is_auto());
    assert!(!v.is_inverted());
    assert_eq!(v.resolve(AUTO), AUTO);
}

#[test]
fn pan_shifts_both_bounds_and_takes_manual_control() {
    let mut v = PriceView::new();
    v.pan(5.0, AUTO); // shift up by 5
    assert!(!v.is_auto());
    assert_eq!(v.resolve(AUTO), (105.0, 115.0));

    // A different auto range is now ignored — the manual range holds.
    assert_eq!(v.resolve((200.0, 210.0)), (105.0, 115.0));
}

#[test]
fn zoom_scales_span_around_center() {
    let mut v = PriceView::new();
    // center 105, span 10. factor 2 -> span 20 -> (95, 115).
    v.zoom(2.0, AUTO);
    assert_eq!(v.resolve(AUTO), (95.0, 115.0));

    // factor 0.5 from the current (95,115): center 105, span 20 -> 10 -> (100,110).
    v.zoom(0.5, AUTO);
    let (lo, hi) = v.resolve(AUTO);
    assert!((lo - 100.0).abs() < 1e-9 && (hi - 110.0).abs() < 1e-9);
}

#[test]
fn reset_returns_to_auto() {
    let mut v = PriceView::new();
    v.pan(5.0, AUTO);
    v.reset();
    assert!(v.is_auto());
    assert_eq!(v.resolve(AUTO), AUTO);
}

#[test]
fn degenerate_inputs_are_ignored() {
    let mut v = PriceView::new();
    v.pan(f64::NAN, AUTO);
    v.zoom(0.0, AUTO);
    v.zoom(-1.0, AUTO);
    v.drag_zoom(0.0, AUTO);
    v.drag_zoom(f64::NAN, AUTO);
    assert!(v.is_auto(), "no-op operations don't take manual control");
    assert!(!v.is_inverted(), "no-op operations don't flip");
}

#[test]
fn drag_zoom_below_the_threshold_is_a_zoom() {
    let mut v = PriceView::new();
    v.drag_zoom(2.0, AUTO);
    assert!(!v.is_inverted());
    assert_eq!(v.resolve(AUTO), (95.0, 115.0));
}

#[test]
fn the_drag_flattens_to_the_threshold_and_flips_on_the_next_pull() {
    let mut v = PriceView::new();
    // One violent flick: capped at the 40-auto-span threshold (400),
    // still upright — the chart flattens first, whatever the speed.
    v.drag_zoom(1000.0, AUTO);
    assert!(!v.is_inverted());
    let (lo, hi) = v.resolve(AUTO);
    assert!(
        ((hi - lo) - 400.0).abs() < 1e-9,
        "capped at the threshold: {lo}..{hi}"
    );
    // The next expanding increment is the flip, keeping the span.
    v.drag_zoom(1.01, AUTO);
    assert!(v.is_inverted());
    assert_eq!(v.resolve(AUTO), (lo, hi));
}

#[test]
fn a_wider_reference_moves_the_threshold_out_with_it() {
    let mut v = PriceView::new();
    // The axis fits 10 wide, the bars 50: 400 is flat for the axis's
    // fit, not for the bars, so the drag keeps shrinking them.
    v.drag_zoom_against(1000.0, AUTO, 50.0);
    let (lo, hi) = v.resolve(AUTO);
    assert!(!v.is_inverted());
    assert!(
        ((hi - lo) - 2000.0).abs() < 1e-9,
        "capped at forty reference spans: {lo}..{hi}"
    );
    v.drag_zoom_against(1.01, AUTO, 50.0);
    assert!(v.is_inverted());
}

#[test]
fn the_opposite_drag_flips_back() {
    let mut v = PriceView::new();
    v.drag_zoom(1000.0, AUTO);
    v.drag_zoom(1.01, AUTO);
    assert!(v.is_inverted());
    // The gesture carries on: the mirrored sense contracts, growing the
    // upside-down chart and re-arming the flip.
    v.drag_zoom(0.5, AUTO);
    // The way back expands to the threshold again — the first crossing
    // only flattens, the next pull turns it upright.
    v.drag_zoom(1000.0, AUTO);
    assert!(v.is_inverted(), "the first crossing only flattens");
    v.drag_zoom(1.01, AUTO);
    assert!(!v.is_inverted());
}

#[test]
fn a_tremor_at_the_boundary_cannot_strobe_the_orientation() {
    let mut v = PriceView::new();
    v.drag_zoom(1000.0, AUTO);
    v.drag_zoom(1.01, AUTO); // flip, parked
    assert!(v.is_inverted());
    // ±1px of hand tremor at the parked boundary: expanding pixels find
    // the flip parked, and a 1px contraction stays inside the re-arm
    // band — the chart must not turn over again.
    for _ in 0..10 {
        v.drag_zoom((1.0 / 150.0_f64).exp(), AUTO);
        v.drag_zoom((-1.0 / 150.0_f64).exp(), AUTO);
        assert!(v.is_inverted(), "still upside down");
    }
    // A real contraction re-arms; the next crossing flips back.
    v.drag_zoom(0.9, AUTO);
    v.drag_zoom(1000.0, AUTO);
    v.drag_zoom(1.01, AUTO);
    assert!(!v.is_inverted());
}

#[test]
fn a_span_the_wheel_pushed_past_the_threshold_flips_without_jumping() {
    let mut v = PriceView::new();
    // The wheel zooms without flipping — even far past the threshold.
    v.zoom(60.0, AUTO);
    assert!(!v.is_inverted());
    let before = v.resolve(AUTO);
    // The next expanding drag flips, keeping the span it found.
    v.drag_zoom(1.01, AUTO);
    assert!(v.is_inverted());
    assert_eq!(v.resolve(AUTO), before, "no snap back to the threshold");
}

#[test]
fn a_contracting_drag_never_flips() {
    let mut v = PriceView::new();
    v.zoom(60.0, AUTO); // wider than the threshold already
    v.drag_zoom(0.5, AUTO);
    assert!(!v.is_inverted());
}

#[test]
fn reset_keeps_orientation() {
    let mut v = PriceView::new();
    v.set_inverted(true);
    v.pan(5.0, AUTO);
    v.reset();
    assert!(v.is_auto());
    assert!(v.is_inverted(), "auto-fit is framing, not orientation");
}

#[test]
fn pan_screen_follows_the_pointer_either_way_up() {
    let mut v = PriceView::new();
    // Normal: dragging the picture down means higher prices enter from
    // the top — the window shifts up.
    v.pan_screen(10.0, 1.0, AUTO);
    assert_eq!(v.resolve(AUTO), (110.0, 120.0));

    let mut v = PriceView::new();
    v.set_inverted(true);
    // Inverted, the same downward drag shifts the window the other way.
    v.pan_screen(10.0, 1.0, AUTO);
    assert_eq!(v.resolve(AUTO), (90.0, 100.0));
}

/// The canvas double click: the last price at mid-height, every bar of
/// the auto-fit still on the axis — inside the view, above it or below.
#[test]
fn centre_on_puts_the_price_mid_axis_and_keeps_every_bar() {
    for (price, expected) in [
        (108.0, (100.0, 116.0)),
        (101.0, (92.0, 110.0)),
        (120.0, (100.0, 140.0)),
        (90.0, (70.0, 110.0)),
    ] {
        let mut v = PriceView::new();
        assert!(v.centre_on(price, AUTO), "{price}");
        assert!(!v.is_auto(), "{price}: a manual frame");
        let (lo, hi) = v.resolve(AUTO);
        assert_eq!((lo, hi), expected, "{price}");
        assert!((f64::midpoint(lo, hi) - price).abs() < 1e-9);
        assert!(lo <= AUTO.0 && hi >= AUTO.1, "{price}: no bar clipped");
    }
}

/// Upside down the price still lands mid-height, and stays upside down.
#[test]
fn centre_on_keeps_the_orientation() {
    for inverted in [false, true] {
        let mut v = PriceView::new();
        v.set_inverted(inverted);
        v.pan(30.0, AUTO);
        assert!(v.centre_on(104.0, AUTO));
        assert_eq!(v.is_inverted(), inverted);
        let scale = v.scale(AUTO, 0.0, 600.0);
        assert!((scale.y(104.0) - 300.0).abs() < 1e-3, "{inverted}");
    }
}

#[test]
fn centre_on_refuses_what_it_cannot_frame() {
    let mut v = PriceView::new();
    assert!(!v.centre_on(f64::NAN, AUTO));
    assert!(!v.centre_on(105.0, (f64::NAN, 110.0)));
    assert!(!v.centre_on(105.0, (105.0, 105.0)), "no span to hold");
    assert!(v.is_auto(), "a refused centre leaves the frame alone");
}

/// The frame a return to live leaves: `AUTO` exactly, centred on 105.
fn followed() -> PriceView {
    let mut v = PriceView::new();
    assert!(v.centre_on(105.0, AUTO));
    v
}

/// A followed frame slides, span unchanged, only as far as keeps the price
/// one edge margin (10% of span) inside; inside the margins nothing moves.
#[test]
fn keep_in_view_slides_a_manual_range_to_the_edge_margin() {
    for (name, price, expected, moved) in [
        ("above the top margin", 115.0, (106.0, 116.0), true),
        ("below the bottom margin", 95.0, (94.0, 104.0), true),
        ("inside the margins", 105.0, AUTO, false),
        ("on the top margin", 109.0, AUTO, false),
        ("not finite", f64::NAN, AUTO, false),
    ] {
        for inverted in [false, true] {
            let mut v = followed();
            v.set_inverted(inverted);
            assert_eq!(v.keep_in_view(price), moved, "{name} {inverted}");
            let (lo, hi) = v.resolve(AUTO);
            assert!(
                (lo - expected.0).abs() < 1e-9 && (hi - expected.1).abs() < 1e-9,
                "{name} {inverted}: {lo}..{hi}"
            );
            assert_eq!(v.is_inverted(), inverted, "{name}: orientation kept");
        }
    }
}

/// Auto-fit already holds the last bar: it never turns into a manual frame.
#[test]
fn keep_in_view_leaves_auto_fit_alone() {
    let mut v = PriceView::new();
    assert!(!v.keep_in_view(500.0));
    assert!(v.is_auto());
}

/// The tape's return to live arms the slide on a frame the trader placed,
/// without moving it; auto-fit stays auto.
#[test]
fn follow_last_arms_a_placed_frame_and_leaves_auto_alone() {
    let mut placed = PriceView::new();
    assert!(placed.set_manual_range(AUTO.0, AUTO.1));
    placed.follow_last();
    assert_eq!(placed.manual_range(), Some(AUTO), "armed, not moved");
    assert!(placed.keep_in_view(115.0));
    let mut auto = PriceView::new();
    auto.follow_last();
    assert!(!auto.keep_in_view(500.0));
    assert!(auto.is_auto());
}

type Gesture = fn(&mut PriceView);

/// A frame the trader sets, pans or zooms is theirs: it stops sliding until
/// the next return to live.
#[test]
fn trader_framing_stops_the_slide() {
    let gestures: [(&str, Gesture); 3] = [
        ("set", |v| assert!(v.set_manual_range(AUTO.0, AUTO.1))),
        ("pan", |v| v.pan(1.0, AUTO)),
        ("zoom", |v| v.zoom(2.0, AUTO)),
    ];
    for (name, gesture) in gestures {
        let mut v = followed();
        gesture(&mut v);
        let framed = v.manual_range();
        assert!(!v.keep_in_view(500.0), "{name}");
        assert_eq!(v.manual_range(), framed, "{name}");
    }
}

/// The canvas drag's wobble: a time pan keeps the live follow (armed from
/// auto-fit too) and the frame slides with the price; a price drag stops it.
#[test]
fn only_a_price_drag_stops_the_slide() {
    for (name, start, price, follows) in [
        (
            "time pan, followed",
            followed as fn() -> PriceView,
            false,
            true,
        ),
        ("time pan, auto", PriceView::new, false, true),
        ("price drag, followed", followed, true, false),
        ("price drag, auto", PriceView::new, true, false),
    ] {
        let mut v = start();
        v.pan_drag(6.0, 600.0, AUTO, price);
        assert!(!v.is_auto(), "{name}: the drag framed the price");
        let framed = v.manual_range();
        assert_eq!(v.keep_in_view(500.0), follows, "{name}");
        assert_eq!(v.manual_range() != framed, follows, "{name}: slid");
    }
}

fn closing_at(close: i64) -> Bar {
    let close = rust_decimal::Decimal::from(close);
    Bar {
        open_time: 0,
        close_time: 0,
        open: close,
        high: close,
        low: close,
        close,
        buy_volume: rust_decimal::Decimal::ONE,
        sell_volume: rust_decimal::Decimal::ONE,
        trade_count: 1,
    }
}

/// A return to live centres the close; otherwise only a pane showing live
/// keeps it on screen; no bar frames nothing.
#[test]
fn follow_centres_on_a_return_and_keeps_in_view_only_while_live() {
    for (name, centre, live, close, moved, expected) in [
        (
            "return centres",
            true,
            false,
            Some(108),
            true,
            (100.0, 116.0),
        ),
        (
            "live keeps in view",
            false,
            true,
            Some(115),
            true,
            (106.0, 116.0),
        ),
        ("away from live holds", false, false, Some(115), false, AUTO),
        ("no bar", true, true, None, false, AUTO),
    ] {
        let mut v = followed();
        let newest = close.map(closing_at);
        let moves = v.follow(centre, live, newest.as_ref(), AUTO);
        assert_eq!(moves, moved, "{name}");
        assert_eq!(v.resolve(AUTO), expected, "{name}");
    }
}

/// Each resolved gesture reaches its view operation: a flip span routes a
/// zoom through the drag flip, its absence through the plain zoom.
#[test]
fn apply_scale_executes_each_action() {
    let zoom = |flip_span| ScaleAction::Zoom {
        factor: 2.0,
        auto: AUTO,
        flip_span,
    };
    let pan = ScaleAction::Pan {
        delta: 60.0,
        height: 600.0,
        auto: AUTO,
    };
    let rows = [
        ("reset", ScaleAction::Reset, AUTO, false, true),
        ("plain zoom", zoom(None), (95.0, 115.0), false, false),
        ("drag zoom past the flip", zoom(Some(0.1)), AUTO, true, true),
        ("pan", pan, (101.0, 111.0), false, false),
    ];
    for (name, action, range, inverted, auto) in rows {
        let mut v = PriceView::new();
        if matches!(action, ScaleAction::Reset) {
            v.pan(5.0, AUTO);
        }
        v.apply_scale(action);
        let (lo, hi) = v.resolve(AUTO);
        assert!(
            (lo - range.0).abs() < 1e-9 && (hi - range.1).abs() < 1e-9,
            "{name}: {lo}..{hi}"
        );
        assert_eq!(v.is_inverted(), inverted, "{name}");
        assert_eq!(v.is_auto(), auto, "{name}");
    }
}

#[test]
fn scale_carries_the_orientation() {
    let mut v = PriceView::new();
    v.set_inverted(true);
    let scale = v.scale(AUTO, 0.0, 100.0);
    assert!(scale.is_inverted());
    assert!(
        (scale.y(100.0) - 0.0).abs() < f32::EPSILON,
        "lo maps to the top when inverted"
    );
    assert!((scale.y(110.0) - 100.0).abs() < f32::EPSILON);
}

/// The flow pane opens with the gutter drag as a plain zoom; every other
/// pane, and a view built without a pane, flips.
#[test]
fn only_the_flow_pane_opens_without_flip_on_drag() {
    let rows = [
        ("new", PriceView::new(), true),
        ("flow pane", PriceView::for_pane(true), false),
        ("time pane", PriceView::for_pane(false), true),
    ];
    for (name, view, flips) in rows {
        assert_eq!(view.flips_on_drag(), flips, "{name}");
        assert_eq!(
            view.drag_flip_span(Some((0.0, 10.0)), None).is_some(),
            flips,
            "{name}"
        );
        assert!(
            view.is_auto() && !view.is_inverted(),
            "{name}: framing as new"
        );
    }
}

/// Off, the gutter hands its drag no flip span: however far it expands,
/// the chart only squeezes, with no ceiling at the threshold.
#[test]
fn without_flip_on_drag_an_expanding_drag_never_flips() {
    let mut v = PriceView::new();
    assert!(v.set_flip_on_drag(false), "the choice moved");
    assert!(!v.set_flip_on_drag(false), "asked again, nothing moves");
    for _ in 0..4 {
        v.apply_scale(ScaleAction::Zoom {
            factor: 1000.0,
            auto: AUTO,
            flip_span: v.drag_flip_span(Some(AUTO), Some(10.0)),
        });
        assert!(!v.is_inverted(), "a plain zoom never flips");
    }
    let (lo, hi) = v.resolve(AUTO);
    assert!(
        hi - lo > 10.0 * FLIP_SPAN_FACTOR * 1000.0,
        "no ceiling at the flip threshold: {lo}..{hi}"
    );
    v.set_inverted(true);
    assert!(v.set_flip_on_drag(true));
    assert!(v.is_inverted(), "switching it back leaves the orientation");
}

#[test]
fn forgetting_the_framing_keeps_the_standing_choices() {
    let mut v = PriceView::for_pane(true);
    v.set_inverted(true);
    v.pan(5.0, AUTO);
    v.forget_framing();
    assert!(v.is_auto(), "the manual range is gone");
    assert!(v.is_inverted(), "orientation stands");
    assert!(!v.flips_on_drag(), "flip on drag stands");
}
