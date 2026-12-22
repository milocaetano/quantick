use super::*;
use crate::price_axis_fit::PriceAxisFit;
use crate::price_view::{LiveFrame, PriceView};
use quantick_engine::Bar;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

/// Mid-height is 1000 and the half span 500, so a price reads as its place.
const FRAME: (f64, f64) = (500.0, 1_500.0);
const FRAME_SECONDS: f32 = 1.0 / 60.0;
const LIVE: LiveFrame = LiveFrame {
    centre: false,
    live: true,
    held: false,
    dt: FRAME_SECONDS,
};
const HELD: LiveFrame = LiveFrame { held: true, ..LIVE };
const PAST: LiveFrame = LiveFrame {
    live: false,
    ..LIVE
};

fn closing_at(price: f64) -> Bar {
    let close = Decimal::from_f64(price).unwrap();
    Bar {
        open_time: 0,
        close_time: 0,
        open: close,
        high: close,
        low: close,
        close,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 1,
    }
}

/// The trader's own frame, the price at mid-height.
fn placed() -> PriceView {
    let mut view = PriceView::new();
    assert!(view.set_manual_range(FRAME.0, FRAME.1));
    assert!(!view.follow(Some(&closing_at(1_000.0)), FRAME, LIVE));
    view
}

fn frame(view: &mut PriceView, price: f64, edge: LiveFrame) -> bool {
    view.follow(Some(&closing_at(price)), FRAME, edge)
}

/// The price's place on the frame: `0` mid-height, `±1` the edges.
fn place(view: &PriceView, price: f64) -> f64 {
    let (lo, hi) = view.resolve(FRAME);
    (price - f64::midpoint(lo, hi)) / ((hi - lo) / 2.0)
}

fn assert_shown(view: &PriceView, price: f64, name: &str) {
    let (lo, hi) = view.resolve(FRAME);
    assert!((lo..=hi).contains(&price), "{name}: {price} off {lo}..{hi}");
}

/// Frame after frame on a still price until the slide ends.
fn settle(view: &mut PriceView, price: f64) -> usize {
    (1..=600)
        .find(|_| {
            frame(view, price, LIVE);
            !view.is_sliding()
        })
        .expect("the slide ends")
}

type Gesture = fn(&mut PriceView);

/// Every way a hand or a call frames a live price it still follows.
const GESTURES: [(&str, Gesture); 7] = [
    ("set", |v| _ = v.set_manual_range(400.0, 1_800.0)),
    ("vertical drag", |v| v.pan_drag(150.0, 600.0, FRAME, true)),
    ("sideways pan", |v| v.pan_drag(12.0, 600.0, FRAME, false)),
    ("axis zoom in", |v| v.zoom(0.4, FRAME)),
    ("axis zoom that pushes the price out", |v| {
        v.pan(350.0, FRAME);
        assert!(!frame(v, 1_000.0, LIVE));
        v.zoom(0.4, FRAME);
        assert!(place(v, 1_000.0).abs() > 1.0);
    }),
    ("axis zoom out", |v| v.zoom(3.0, FRAME)),
    ("double click", |v| _ = v.centre_on(1_000.0, FRAME)),
];

/// The market's paths, one price a frame: a steady climb and fall, a burst
/// of 500 points in two seconds, and a print that leaps past the pane.
fn paths() -> [(&'static str, Vec<f64>); 5] {
    let walk = |step: f64, frames: u32| {
        (1..=frames)
            .map(|frame| 1_000.0 + step * f64::from(frame))
            .collect()
    };
    [
        ("steady climb", walk(2.0, 900)),
        ("steady fall", walk(-1.0, 900)),
        ("burst up", walk(500.0 / 120.0, 120)),
        ("burst down", walk(-500.0 / 120.0, 120)),
        ("leap", vec![1_000.0, 9_000.0, 200.0, 200.0]),
    ]
}

#[test]
fn a_live_price_stays_on_a_manual_frame_after_every_gesture() {
    for (gesture, act) in GESTURES {
        for (path, prices) in paths() {
            for inverted in [false, true] {
                let name = format!("{gesture}, {path}, inverted {inverted}");
                let mut view = placed();
                view.set_inverted(inverted);
                act(&mut view);
                let (lo, hi) = view.resolve(FRAME);
                for price in prices.iter().copied() {
                    frame(&mut view, price, LIVE);
                    assert_shown(&view, price, &name);
                }
                let (low, high) = view.resolve(FRAME);
                assert!((high - low - (hi - lo)).abs() < 1e-6, "{name}: span kept");
                assert!(!view.is_auto() && view.is_inverted() == inverted, "{name}");
            }
        }
    }
}

/// Auto-fit holds the price by itself, on the bars' axis and the native
/// tape's, and never turns manual.
#[test]
fn a_live_price_stays_on_the_auto_fit() {
    for native_tape in [false, true] {
        for (path, prices) in paths() {
            let mut view = PriceView::new();
            let mut fit = PriceAxisFit {
                native_tape,
                tape_range: None,
                previous_auto: None,
                bounds: (0.0, 600.0),
                tape_padding_px: 30.0,
            };
            let mut bars = vec![closing_at(1_000.0)];
            for price in prices {
                bars.push(closing_at(price));
                let shown = &bars[bars.len().saturating_sub(60)..];
                let (auto, _) = fit.resolve(shown.iter(), None, shown.last()).unwrap();
                fit.previous_auto = Some(auto);
                assert!(!view.follow(shown.last(), auto, LIVE));
                let name = format!("{path}, native tape {native_tape}");
                assert!((auto.0..=auto.1).contains(&price), "{name}: {auto:?}");
                assert!(view.is_auto(), "{name}");
            }
        }
    }
}

#[test]
fn ticks_inside_the_dead_zone_move_the_frame_no_time() {
    let mut view = placed();
    let moves = (0..600)
        .filter(|tick| frame(&mut view, 1_000.0 + f64::from(tick % 61 - 30) * 9.9, LIVE))
        .count();
    assert_eq!(moves, 0);
    assert_eq!(view.manual_range(), Some(FRAME));
}

/// Past the dead zone the frame eases to mid-height in small steps, ends,
/// and then rests.
#[test]
fn a_slide_eases_to_mid_height_without_a_jump() {
    let mut view = placed();
    let price = 1_325.0;
    let mut before = place(&view, price);
    let mut frames = 0;
    while frame(&mut view, price, LIVE) {
        frames += 1;
        let now = place(&view, price);
        assert!(now < before && before - now < 0.06, "{before} to {now}");
        before = now;
    }
    assert!(
        (40..=60).contains(&frames),
        "{frames} frames, under a second"
    );
    assert!(before.abs() <= FOLLOW_SETTLED && !view.is_sliding());
    assert!(!frame(&mut view, price + 200.0, LIVE), "at rest again");
}

/// A stalled frame eases by a bounded step, and one with no time by none.
#[test]
fn a_stalled_frame_does_not_leap() {
    for (dt, least, most) in [(0.0, 0.0, 0.0), (f32::NAN, 0.0, 0.0), (9.0, 0.1, 0.2)] {
        let mut view = placed();
        frame(&mut view, 1_350.0, LiveFrame { dt, ..LIVE });
        let moved = 0.7 - place(&view, 1_350.0);
        let near = 1e-9;
        assert!(
            (least - near..=most + near).contains(&moved),
            "{dt}: {moved}"
        );
    }
}

/// While the hand holds the frame nothing slides under it, even with the
/// price gone; let go with the price on the pane, the frame follows on from
/// there.
#[test]
fn a_hand_wins_while_it_lasts_then_the_frame_follows_from_there() {
    let mut view = placed();
    view.pan_drag(60.0, 600.0, FRAME, true);
    let dragged = view.manual_range();
    assert!(!frame(&mut view, 5_000.0, HELD));
    assert_eq!(view.manual_range(), dragged);
    assert!(!frame(&mut view, 1_000.0, LIVE), "left where it was put");
    assert_eq!(view.manual_range(), dragged);
    assert!(frame(&mut view, 5_000.0, LIVE));
    assert_shown(&view, 5_000.0, "after the hand");
}

/// A button down on the pane, on an order line say, stops even a slide on its
/// way; let go, the slide goes on.
#[test]
fn a_held_button_stops_a_slide() {
    let mut view = placed();
    assert!(frame(&mut view, 1_400.0, LIVE));
    let under_the_hand = view.manual_range();
    for price in [1_450.0, 5_000.0, 1_400.0] {
        assert!(!frame(&mut view, price, HELD), "{price}");
    }
    assert_eq!(view.manual_range(), under_the_hand);
    assert!(frame(&mut view, 1_400.0, LIVE));
    settle(&mut view, 1_400.0);
    assert!(place(&view, 1_400.0).abs() <= FOLLOW_SETTLED);
}

/// A price the trader left near an edge rests there: ticks around it move
/// nothing, and a push toward the edge slides back to it, not to mid-height.
#[test]
fn a_price_left_outside_the_dead_zone_rests_where_it_was_left() {
    for side in [-1.0, 1.0] {
        let mut view = placed();
        let left = 1_000.0 + side * 100.0;
        view.pan(side * -300.0, FRAME);
        for tick in [0.0, 20.0, -20.0, 40.0] {
            assert!(!frame(&mut view, left + side * tick, LIVE), "{side} {tick}");
        }
        let pushed = left + side * 60.0;
        assert!(frame(&mut view, pushed, LIVE), "{side}: near the edge");
        settle(&mut view, pushed);
        let rest = place(&view, pushed) * side;
        assert!((rest - 0.8).abs() <= FOLLOW_SETTLED, "{side}: {rest}");
        // Crossing to the other side gives the rest up for mid-height.
        let crossed = pushed - side * 760.0;
        assert!(frame(&mut view, crossed, LIVE));
        settle(&mut view, crossed);
        assert!(place(&view, crossed).abs() <= FOLLOW_SETTLED, "{side}");
    }
}

/// A price deliberately left off the pane stays off, whatever the market
/// does, until a double click, a return from the past, an auto-fit or a new
/// framing or zoom that shows it.
#[test]
fn a_price_left_off_screen_is_respected_until_a_return() {
    let returns: [(&str, Gesture); 5] = [
        ("double click", |v| {
            let centred = LiveFrame {
                centre: true,
                ..LIVE
            };
            assert!(frame(v, 1_000.0, centred));
        }),
        ("back from the past", |v| _ = frame(v, 1_000.0, PAST)),
        ("auto", |v| v.reset()),
        ("framed again", |v| v.pan(-4_000.0, FRAME)),
        ("zoomed out over it", |v| v.zoom(12.0, FRAME)),
    ];
    for (name, back) in returns {
        let mut view = placed();
        view.pan(4_000.0, FRAME);
        let left = view.manual_range();
        for price in [1_000.0, 900.0, 4_600.0, 1_000.0] {
            assert!(!frame(&mut view, price, LIVE), "{name}: {price}");
            assert!(!view.follows_last_price(), "{name}");
        }
        view.pan_drag(3.0, 600.0, FRAME, false);
        assert!(!frame(&mut view, 1_000.0, LIVE), "{name}: a pan's wobble");
        assert_ne!(view.manual_range(), left);
        back(&mut view);
        frame(&mut view, 1_000.0, LIVE);
        assert!(view.follows_last_price(), "{name}");
        assert_shown(&view, 1_000.0, name);
    }
}

/// A sideways pan never stops the follow, not even when its wobble carried
/// the price over the edge or took the axis off auto.
#[test]
fn a_time_pan_never_stops_the_follow() {
    for (name, start) in [("manual", placed()), ("auto", PriceView::new())] {
        let mut view = start;
        for _ in 0..40 {
            view.pan_drag(10.0, 600.0, FRAME, false);
            assert!(!frame(&mut view, 1_000.0, HELD), "{name}: held");
        }
        assert!(!view.is_auto(), "{name}: the wobble framed the price");
        assert!(frame(&mut view, 1_000.0, LIVE), "{name}");
        assert!(view.follows_last_price(), "{name}");
        assert_shown(&view, 1_000.0, name);
    }
}

#[test]
fn a_view_held_in_the_past_never_slides_and_no_bar_frames_nothing() {
    let mut view = placed();
    assert!(!frame(&mut view, 9_000.0, PAST));
    let centred = LiveFrame {
        centre: true,
        ..LIVE
    };
    assert!(!view.follow(None, FRAME, centred));
    assert_eq!(view.manual_range(), Some(FRAME));
}
