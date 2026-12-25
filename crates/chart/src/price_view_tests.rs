use super::*;
use crate::axis_scene::{PriceAxis, last_price};
use crate::bar_progress::BarProgressReading;
use crate::constants::AXIS_LABEL_FONT_PX;
use crate::flow_geometry::FlowRect;
use crate::price_tag::TAG_EDGE_PX;
use quantick_appearance::scene::{ScenePrim, TextMeasure};
use quantick_appearance::{FontRole, ResolvedTheme};
use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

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

fn print(price: &str) -> Trade {
    Trade {
        agg_id: 1,
        timestamp_ms: 0,
        price: price.parse().unwrap(),
        quantity: 1.into(),
        side: Side::Buy,
    }
}

/// One axis's gutter, frame by frame: drawn at the width held so far, then
/// told the frame's prices, as a pane does.
struct Gutter {
    view: PriceView,
    metrics: AxisMetrics,
    over_panes: bool,
    busy: bool,
}

impl Gutter {
    fn of(decimals: u32, metrics: AxisMetrics) -> Self {
        let mut view = PriceView::new();
        view.set_decimals(decimals);
        Self {
            view,
            metrics,
            over_panes: false,
            busy: false,
        }
    }

    fn width(&self) -> f32 {
        (self.view.axis_metrics(self.metrics, self.over_panes)).gutter
    }

    /// The width a frame showing `range`, last traded at `price`, is drawn at.
    fn frame(&mut self, price: &str, range: (f64, f64)) -> f32 {
        let drawn = self.width();
        self.view.set_gutter_width(drawn);
        let bar = Bar::opened_by(&print(price));
        let frame = LiveFrame {
            live: true,
            busy: self.busy,
            height: 600.0,
            bars: 500,
            ..LiveFrame::default()
        };
        assert!(self.view.set_manual_range(range.0, range.1));
        self.view.follow(Some(&bar), range, frame);
        drawn
    }

    /// The width the axis settles at on `price`.
    fn settled(&mut self, price: &str, range: (f64, f64)) -> f32 {
        self.frame(price, range);
        self.frame(price, range)
    }
}

fn light_axes() -> AxisMetrics {
    let light = ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap();
    light.axis_metrics()
}

#[test]
fn a_gutter_fits_the_longest_price_its_axis_writes() {
    let fixed = AxisMetrics {
        fixed_gutter: Some(90.0),
        ..light_axes()
    };
    let small = AxisMetrics::default();
    // The name, the metrics, whether panes share the column, the decimals, the
    // newest price, the range in view and the longest text they write, in
    // glyphs; or the width when no text decides it.
    for (row, metrics, over_panes, decimals, price, range, glyphs, width) in [
        (
            "tick 5",
            light_axes(),
            false,
            0,
            "169800",
            (169_000.0, 170_500.0),
            6.0,
            None,
        ),
        (
            "cents",
            light_axes(),
            false,
            2,
            "46953.43",
            (46_900.0, 47_000.0),
            8.0,
            None,
        ),
        (
            "satoshis",
            light_axes(),
            false,
            8,
            "0.00001234",
            (0.000_012, 0.000_013),
            10.0,
            None,
        ),
        (
            "the range's top is longer than the last price",
            small,
            false,
            0,
            "999995",
            (999_000.0, 1_000_500.0),
            7.0,
            None,
        ),
        (
            "a spread below zero writes its sign",
            small,
            false,
            2,
            "-1234.50",
            (-2_000.0, 10.0),
            8.0,
            None,
        ),
        (
            "a value column is never narrower than its labels",
            small,
            true,
            0,
            "169800",
            (169_000.0, 170_500.0),
            6.0,
            Some(small.gutter),
        ),
        (
            "an authored width wins",
            fixed,
            true,
            0,
            "169800",
            (169_000.0, 170_500.0),
            6.0,
            Some(90.0),
        ),
    ] {
        let mut gutter = Gutter::of(decimals, metrics);
        gutter.over_panes = over_panes;
        let settled = gutter.settled(price, range);
        let text = glyphs * 0.6 * metrics.price_size + 14.0;
        let expected = width.unwrap_or(text);
        assert!((settled - expected).abs() < 1e-3, "{row}: {settled}");
        assert_eq!(gutter.frame(price, range), settled, "{row}: it stands");
        assert_eq!(gutter.view.moves_in(), None, "{row}: nothing more is due");
        let scale = gutter.view.scale(range, 0.0, 600.0);
        assert_eq!(scale.tag_room(), settled - 14.0, "{row}: its tags' room");
    }
    let tick_5 = Gutter::of(0, light_axes()).settled("169800", (169_000.0, 170_500.0));
    assert!(tick_5 < 72.0, "narrower than the old column: {tick_5}");
}

/// Every glyph as wide as the axis font's own.
struct Mono;

impl TextMeasure for Mono {
    fn measure(&self, text: &str, _font: FontRole, size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * 0.6 * size, size]
    }
}

/// The last-price tag of a time chart, which counts the bar down, and of an
/// order-flow chart, which counts its trades, end at one distance from the
/// pane's edge, whatever the second line says and with panes under the chart.
#[test]
fn the_widest_tag_keeps_one_margin_on_a_time_and_on_a_flow_chart() {
    let count = |done, target: u32| BarProgressReading::Count {
        done: Decimal::from(done),
        target: target.into(),
        unit: "trades",
    };
    let left = |remaining_ms| BarProgressReading::Remaining {
        length_ms: 86_400_000,
        remaining_ms,
    };
    let range = (179_000.0, 180_500.0);
    let bar = Bar::opened_by(&print("179785"));
    let theme = ResolvedTheme::parse(quantick_appearance::DARK).unwrap();
    let candles = crate::style::CandleStyle::default();
    for metrics in [AxisMetrics::default(), light_axes()] {
        for reading in [
            None,
            Some(left(24_000)),
            Some(left(86_399_000)),
            Some(count(28, 50)),
            Some(count(999_900, 999_900)),
        ] {
            let mut gutter = Gutter::of(0, metrics);
            let width = gutter.settled("179785", range);
            let scale = gutter.view.scale(range, 0.0, 600.0);
            let chart = FlowRect {
                left: 0.0,
                top: 0.0,
                right: 500.0,
                bottom: 600.0,
            };
            let axis = PriceAxis {
                chart,
                axis_x: chart.right,
                scale: &scale,
            };
            let prims = last_price(&axis, &bar, reading, &candles, &theme, &Mono);
            let chip = prims.iter().find_map(|prim| match prim {
                ScenePrim::Rect([_, _, right, _], ..) => Some(*right),
                _ => None,
            });
            let margin = chart.right + width - chip.expect("a filled tag");
            // A theme whose labels are larger than its tags leaves short ones more.
            let larger = 6.0 * 0.6 * (metrics.price_size - AXIS_LABEL_FONT_PX);
            let spare = margin - TAG_EDGE_PX;
            assert!(
                (-1e-3..=larger + 1e-3).contains(&spare),
                "{reading:?}: {margin}"
            );
        }
    }
}

/// An opening chart is laid out at its fitted width from its first candles.
#[test]
fn a_gutter_opens_on_the_newest_price_and_never_again() {
    let mut gutter = Gutter::of(0, light_axes());
    let empty = gutter.width();
    gutter.view.open_gutter(None);
    assert_eq!(gutter.width(), empty, "no bar, no price to fit");
    let bar = |price: i64| Bar {
        close: price.into(),
        ..Bar::opened_by(&print("1"))
    };
    gutter.view.open_gutter(Some(&bar(169_800)));
    let first = gutter.frame("169800", (169_000.0, 170_500.0));
    assert!(first < empty);
    assert_eq!(gutter.frame("169800", (169_000.0, 170_500.0)), first);
    gutter.view.open_gutter(Some(&bar(1_000_000_000)));
    assert_eq!(gutter.width(), first, "only the opening fits this way");
}

/// Candles of a closed market carry no newest print: the range decides.
#[test]
fn a_gutter_without_a_last_price_fits_its_range() {
    let mut gutter = Gutter::of(0, light_axes());
    (gutter.view).follow(None, (1_000_000.0, 1_000_100.0), LiveFrame::default());
    let seven = 7.0 * 0.6 * gutter.metrics.price_size + 14.0;
    assert!((gutter.width() - seven).abs() < 1e-3);
}

/// The chart beside the gutter ends where it starts, so a width that stands is
/// a plot that stands.
#[test]
fn the_market_never_moves_a_gutter_inside_one_digit_count() {
    let mut gutter = Gutter::of(0, light_axes());
    let held = gutter.settled("169800", (169_000.0, 170_500.0));
    for step in 0..1_000_u32 {
        let price = 100_500 + step * 731 % 890_000;
        let near = f64::from(price);
        let drawn = gutter.frame(&price.to_string(), (near - 400.0, near + 400.0));
        assert_eq!(drawn, held, "{price}");
    }
}

#[test]
fn a_gutter_grows_once_and_only_another_market_or_type_takes_width_back() {
    let below = (999_900.0, 999_998.0);
    let above = (999_950.0, 1_000_050.0);
    let mut gutter = Gutter::of(0, light_axes());
    gutter.view.set_market("WIN");
    let six = gutter.settled("999995", below);
    // The frame the longer price first shows on asks for the next at once.
    assert_eq!(gutter.frame("1000005", above), six);
    assert_eq!(gutter.view.moves_in(), Some(0.0));
    let seven = gutter.frame("1000005", above);
    assert!(seven > six, "{six} -> {seven}");
    assert_eq!(gutter.view.moves_in(), None);
    gutter.view.reset();
    for (row, price, range) in [
        ("back below", "999995", below),
        ("zoomed in", "999995", (999_994.0, 999_996.0)),
        ("scrolled away", "999995", (100_000.0, 100_100.0)),
    ] {
        assert_eq!(gutter.settled(price, range), seven, "{row}");
    }

    // A larger axis font, then a symbol six digits long, then its decimals.
    let light = gutter.metrics;
    gutter.metrics.price_size *= 2.0;
    assert!(gutter.width() > seven, "the font refits what is held");
    gutter.metrics = light;
    // A replay seek or a reload: the series starts over on the same symbol.
    gutter.view.forget_framing();
    gutter.view.set_market("WIN");
    assert_eq!(gutter.settled("999995", below), seven, "the same market");
    // Another symbol named while the old prices still show changes nothing.
    gutter.view.set_market("WDO");
    assert_eq!(gutter.settled("999995", below), seven, "not rebuilt yet");
    gutter.view.forget_framing();
    gutter.view.set_market("WDO");
    assert_eq!(gutter.width(), seven, "until the new prices come");
    assert_eq!(gutter.settled("169800", (169_000.0, 170_500.0)), six);
    gutter.view.set_decimals(2);
    let nine = gutter.settled("169800", (169_000.0, 170_500.0));
    assert!(nine > seven);
    gutter.view.set_decimals(0);
    assert_eq!(gutter.settled("169800", (169_000.0, 170_500.0)), six);
}

#[test]
fn a_gutter_waits_for_the_hand_to_leave_the_pane() {
    let mut gutter = Gutter::of(0, light_axes());
    let six = gutter.settled("999995", (999_900.0, 999_998.0));
    gutter.busy = true;
    for _ in 0..3 {
        assert_eq!(gutter.settled("1000005", (999_950.0, 1_000_050.0)), six);
        assert!(gutter.view.moves_in().is_some(), "still owed");
    }
    gutter.busy = false;
    assert!(gutter.settled("1000005", (999_950.0, 1_000_050.0)) > six);
}

/// An average entry of 167612.5 on a symbol written in whole points.
#[test]
fn a_gutter_holds_the_tags_longer_than_its_own_prices() {
    let near = (169_000.0, 170_500.0);
    let mut gutter = Gutter::of(0, light_axes());
    let six = gutter.settled("169800", near);
    gutter.busy = true;
    gutter.view.hold_tags("167612.5".len());
    assert_eq!(gutter.settled("169800", near), six, "under the hand");
    gutter.busy = false;
    let eight = gutter.settled("169800", near);
    let text = 8.0 * 0.6 * gutter.metrics.price_size + 14.0;
    assert!((eight - text).abs() < 1e-3, "{eight}");
    gutter.view.hold_tags(0);
    assert_eq!(gutter.settled("169800", near), eight, "the position closed");

    let mut opening = Gutter::of(0, light_axes());
    opening.view.hold_tags("167612.5".len());
    opening
        .view
        .open_gutter(Some(&Bar::opened_by(&print("169800"))));
    assert_eq!(opening.width(), eight, "from the first frame");
}

/// Closed, a gutter is a 5 px strip under any theme and over panes, its tags as
/// wide inside the plot as it was; opened again it stands at its own width.
#[test]
fn a_closed_gutter_is_a_strip_and_opens_at_its_own_width() {
    let fixed = AxisMetrics {
        fixed_gutter: Some(90.0),
        ..light_axes()
    };
    let range = (169_000.0, 170_500.0);
    for metrics in [light_axes(), fixed] {
        let mut gutter = Gutter::of(0, metrics);
        let open = gutter.settled("169800", range);
        assert!(gutter.view.is_axis_open(), "an axis opens open");
        assert_eq!(gutter.view.scale(range, 0.0, 600.0).inside_tags(), None);
        assert!(!gutter.view.set_axis_open(true), "nothing moved");
        assert!(gutter.view.set_axis_open(false));
        gutter.over_panes = true;
        assert_eq!(gutter.settled("169800", range), 5.0);
        gutter.view.measure_inside_tags(&metrics);
        let scale = gutter.view.scale(range, 0.0, 600.0);
        assert_eq!(scale.inside_tags(), Some(open));
        gutter.over_panes = false;
        assert!(gutter.view.set_axis_open(true));
        assert_eq!(gutter.settled("169800", range), open);
    }
}
