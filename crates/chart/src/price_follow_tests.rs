use crate::constants::FIT_OPENING_BARS;
use crate::price_axis_fit::PriceAxisFit;
use crate::price_view::{FOLLOW_QUIET_SECONDS, LiveFrame, PriceView};
use quantick_engine::Bar;
use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;

/// Mid-height is 1000 and the half span 500: 5% of the height is 50.
const FRAME: (f64, f64) = (500.0, 1_500.0);
const HEIGHT: f32 = 600.0;
const FRAME_SECONDS: f64 = 1.0 / 60.0;
const LIVE: LiveFrame = LiveFrame {
    centre: false,
    live: true,
    busy: false,
    held: false,
    now: 0.0,
    height: HEIGHT,
    view: 0,
    bars: 500,
    oldest: None,
    room: false,
};
const BUSY: LiveFrame = LiveFrame { busy: true, ..LIVE };

fn bar(low: f64, high: f64, close: f64) -> Bar {
    let price = |value| Decimal::from_f64(value).unwrap();
    Bar {
        open_time: 0,
        close_time: 0,
        open: price(close),
        high: price(high),
        low: price(low),
        close: price(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 1,
    }
}

/// A view and the host's clock.
struct Pane {
    view: PriceView,
    now: f64,
}

impl Pane {
    /// On [`FRAME`], by the trader's hand or by the fit, long enough ago.
    fn placed(auto: bool) -> Self {
        let mut view = PriceView::new();
        if !auto {
            assert!(view.set_manual_range(FRAME.0, FRAME.1));
        }
        let mut pane = Self { view, now: 0.0 };
        assert!(!pane.frame(1_000.0, FRAME, LIVE));
        pane.rest();
        pane
    }

    fn rest(&mut self) {
        self.now += FOLLOW_QUIET_SECONDS;
    }

    fn frame(&mut self, price: f64, auto: (f64, f64), edge: LiveFrame) -> bool {
        self.now += FRAME_SECONDS;
        let edge = LiveFrame {
            now: self.now,
            ..edge
        };
        self.view
            .follow(Some(&bar(price, price, price)), auto, edge)
    }

    /// A live frame on a fit the market has since moved far away.
    fn live(&mut self, price: f64) -> bool {
        self.frame(price, (-9_000.0, 9_000.0), LIVE)
    }

    fn range(&self) -> (f64, f64) {
        self.view.resolve((f64::NAN, f64::NAN))
    }

    /// The price's place: `0` mid-height, `±1` the edges.
    fn place(&self, price: f64) -> f64 {
        let (lo, hi) = self.range();
        (price - f64::midpoint(lo, hi)) / ((hi - lo) / 2.0)
    }

    /// Live frames on a still price until nothing more is due.
    fn settle(&mut self, price: f64) -> usize {
        (1..=600)
            .find(|_| {
                self.live(price);
                self.view.moves_in().is_none()
            })
            .expect("the slide ends")
    }
}

fn span((lo, hi): (f64, f64)) -> f64 {
    hi - lo
}

/// A repeatable tremble in `-1.0..=1.0`.
fn noise(step: u32) -> f64 {
    f64::from(step.wrapping_mul(2_654_435_761) >> 16) / 32_767.5 - 1.0
}

/// The market's paths, one price a frame: climbs and falls, bursts of a full
/// height in two seconds, noise, and a print that leaps past the pane.
fn paths() -> Vec<(&'static str, Vec<f64>)> {
    let walk = |step: f64, frames: u32, tremble: f64| -> Vec<f64> {
        (1..=frames)
            .map(|frame| 1_000.0 + step * f64::from(frame) + tremble * noise(frame))
            .collect()
    };
    vec![
        ("climb", walk(0.4, 10_000, 0.0)),
        ("fall", walk(-0.4, 10_000, 0.0)),
        ("trembling climb", walk(0.4, 10_000, 15.0)),
        ("noise", walk(0.0, 10_000, 440.0)),
        ("burst up", walk(1_000.0 / 120.0, 120, 0.0)),
        ("burst down", walk(-1_000.0 / 120.0, 120, 0.0)),
        ("leap", vec![1_000.0, 9_000.0, 200.0, 200.0]),
    ]
}

/// Whatever the market does, the span is the one the trader's last act left,
/// the price is on the pane in every frame, and the view never swings back.
#[test]
fn the_market_never_changes_the_span_nor_loses_the_price() {
    for auto in [false, true] {
        for (path, prices) in paths() {
            for inverted in [false, true] {
                let name = format!("{path}, auto {auto}, inverted {inverted}");
                let mut pane = Pane::placed(auto);
                pane.view.set_inverted(inverted);
                let mut towards = 0.0;
                for price in prices.iter().copied() {
                    let before = pane.range().0;
                    pane.live(price);
                    let (lo, hi) = pane.range();
                    assert!((lo..=hi).contains(&price), "{name}: {price} off {lo}..{hi}");
                    assert!((span((lo, hi)) - span(FRAME)).abs() < 1e-6, "{name}");
                    let moved = lo - before;
                    if path != "leap" {
                        assert!(moved * towards >= 0.0, "{name}: swung back at {price}");
                    }
                    towards = if moved == 0.0 { towards } else { moved };
                }
                assert_eq!(pane.view.is_auto(), auto, "{name}");
            }
        }
    }
}

/// Anywhere but in the 5% along an edge the price moves nothing, and nothing
/// else on the chart does either: the range stays the same bits.
#[test]
fn a_price_away_from_the_edges_moves_nothing_whatever_the_bars_do() {
    for auto in [false, true] {
        let mut pane = Pane::placed(auto);
        let held = pane.range();
        for step in 0..10_000_u32 {
            // The fit the bars would have now: an old extreme gone, a new
            // wick, a band, history.
            let fit = (
                900.0 - f64::from(step % 700),
                1_100.0 + f64::from(step % 900),
            );
            let edge = LiveFrame {
                bars: 500 + step as usize / 7,
                oldest: Some(i64::from(step) / 100),
                ..LIVE
            };
            assert!(!pane.frame(1_000.0 + 449.0 * noise(step), fit, edge));
            assert_eq!(pane.range(), held, "auto {auto}, {step}");
            assert_eq!(pane.view.moves_in(), None);
        }
    }
}

/// In the edge strip the view slides softly, in steps too small to see, and
/// only until the price stands on the strip's own edge.
#[test]
fn a_slide_is_soft_and_stops_at_the_strip() {
    for side in [-1.0, 1.0] {
        let mut pane = Pane::placed(true);
        let price = 1_000.0 + side * 470.0;
        let (mut steps, mut before) = (Vec::new(), pane.place(price));
        while pane.live(price) {
            let now = pane.place(price);
            steps.push((before - now) * side);
            before = now;
        }
        let rest = before * side;
        assert!(
            (0.88..=0.911).contains(&rest),
            "just out of the strip: {rest}"
        );
        assert!((25..=60).contains(&steps.len()), "{} frames", steps.len());
        let largest = steps.iter().copied().fold(0.0, f64::max);
        assert!(largest < 0.006, "under 2 pt a frame: {largest}");
        assert!(steps[0] < largest / 2.0 && *steps.last().unwrap() < largest / 5.0);
        assert!(!pane.live(price - side * 300.0), "never back to the middle");
    }
}

/// The strip is never thinner than the price tag and the newest bubble.
#[test]
fn a_short_pane_keeps_room_for_the_tag() {
    let mut pane = Pane::placed(true);
    let short = LiveFrame {
        height: 120.0,
        ..LIVE
    };
    assert!(pane.frame(1_350.0, FRAME, short), "24 of 120 points");
    let mut pane = Pane::placed(true);
    assert!(!pane.live(1_350.0));
}

/// Nothing moves while he works on the pane, nor for three seconds after; a
/// price that left meanwhile is then fetched softly, never at once.
#[test]
fn nothing_moves_under_the_trader_nor_right_after_him() {
    for auto in [false, true] {
        for gone in [1_490.0, 1_900.0] {
            let mut pane = Pane::placed(auto);
            assert!(pane.live(1_480.0), "a slide on its way");
            let held = pane.range();
            for _ in 0..120 {
                assert!(!pane.frame(gone, FRAME, BUSY));
            }
            let let_go = pane.now;
            while pane.now + FRAME_SECONDS < let_go + FOLLOW_QUIET_SECONDS {
                assert!(!pane.live(gone), "auto {auto}, {gone}");
                let due = pane.view.moves_in().expect("a slide is due");
                assert!((pane.now + due - let_go - FOLLOW_QUIET_SECONDS).abs() < 1e-6);
            }
            assert_eq!(pane.range(), held);
            let mut before = pane.place(gone);
            for _ in 0..4 {
                pane.live(gone);
                let step = before - pane.place(gone);
                assert!((0.0..0.04).contains(&step), "{gone}: a jump of {step}");
                before = pane.place(gone);
            }
            pane.settle(gone);
            assert!(pane.place(gone) <= 0.911, "{gone}: fetched");
        }
    }
}

type Gesture = fn(&mut Pane);

/// Every way a hand or a call frames the price quiets the view, keeps the
/// price followed and, but for a zoom, says where it may stay.
#[test]
fn the_view_follows_on_from_wherever_a_gesture_leaves_it() {
    let gestures: [(&str, Gesture); 6] = [
        ("set", |p| _ = p.view.set_manual_range(400.0, 1_800.0)),
        ("vertical drag", |p| {
            p.view.pan_drag(150.0, 600.0, FRAME, true)
        }),
        ("sideways pan", |p| {
            p.view.pan_drag(12.0, 600.0, FRAME, false)
        }),
        ("zoom in past the price", |p| {
            p.view.pan(350.0, FRAME);
            p.live(1_000.0);
            p.view.zoom(0.4, FRAME);
        }),
        ("zoom out", |p| p.view.zoom(3.0, FRAME)),
        ("double click", |p| _ = p.view.centre_on(1_000.0, FRAME)),
    ];
    for (name, act) in gestures {
        let mut pane = Pane::placed(true);
        act(&mut pane);
        let left = pane.range();
        assert!(!pane.live(1_000.0), "{name}: left where it was put");
        assert!(pane.view.follows_last_price(), "{name}");
        pane.rest();
        for step in 0..3_000 {
            pane.live(1_000.0 + f64::from(step));
        }
        assert!(pane.place(3_999.0).abs() < 1.0, "{name}");
        assert!((span(pane.range()) - span(left)).abs() < 1e-6, "{name}");
    }
}

/// A price he put inside the strip may stay there, but go no farther.
#[test]
fn a_price_left_in_the_strip_stays_where_he_left_it() {
    let mut pane = Pane::placed(false);
    pane.view.pan(-460.0, FRAME);
    pane.live(1_000.0);
    pane.rest();
    assert!(!pane.live(1_000.0) && !pane.live(995.0));
    assert!(pane.live(1_020.0), "farther out");
}

/// A price deliberately left off the pane stays off, whatever the market
/// does, until a double click, a return from the past, an auto-fit or a new
/// framing that shows it.
#[test]
fn a_price_left_off_screen_is_respected_until_a_return() {
    type Return = fn(&mut Pane);
    let returns: [(&str, Return); 5] = [
        ("double click", |p| {
            let centred = LiveFrame {
                centre: true,
                ..LIVE
            };
            assert!(p.frame(1_000.0, FRAME, centred));
        }),
        ("back from the past", |p| {
            let past = LiveFrame {
                live: false,
                ..LIVE
            };
            assert!(!p.frame(1_000.0, FRAME, past));
        }),
        ("auto", |p| p.view.reset()),
        ("framed again", |p| p.view.pan(-4_000.0, FRAME)),
        ("zoomed out over it", |p| p.view.zoom(12.0, FRAME)),
    ];
    for (name, back) in returns {
        let mut pane = Pane::placed(false);
        pane.view.pan(4_000.0, FRAME);
        for price in [1_000.0, 900.0, 4_600.0, 1_000.0] {
            assert!(!pane.live(price), "{name}: {price}");
            assert!(!pane.view.follows_last_price(), "{name}");
            pane.rest();
        }
        back(&mut pane);
        pane.frame(1_000.0, FRAME, LIVE);
        assert!(pane.view.follows_last_price(), "{name}");
        pane.rest();
        pane.settle(1_000.0);
        assert!(pane.place(1_000.0).abs() < 1.0, "{name}");
    }
}

/// A fit leaves the price at the extreme of its bars inside the strip: that
/// alone slides nothing.
#[test]
fn a_fresh_fit_moves_nothing_by_itself() {
    let mut pane = Pane {
        view: PriceView::new(),
        now: 0.0,
    };
    for _ in 0..600 {
        pane.frame(1_480.0, FRAME, LIVE);
        assert_eq!(pane.range(), FRAME);
    }
    assert!(pane.live(1_490.0), "farther out");
}

/// The auto-fit is made again when he moves the time view, and only then.
#[test]
fn only_his_act_fits_the_bars_again() {
    let mut pane = Pane::placed(true);
    let moved = LiveFrame { view: 1, ..LIVE };
    assert!(!pane.live(1_000.0));
    assert!(pane.frame(1_000.0, (0.0, 2_000.0), moved));
    assert_eq!(pane.range(), (0.0, 2_000.0));
    assert!(
        !pane.frame(1_990.0, (0.0, 5_000.0), moved),
        "his act quiets it"
    );
}

/// A chart that opens on a handful of bars fits them all as they come, easing
/// out and never in; then its span is held as any other's.
#[test]
fn a_chart_still_opening_grows_softly_to_its_bars() {
    let mut pane = Pane {
        view: PriceView::new(),
        now: 0.0,
    };
    let opening = |bars| LiveFrame { bars, ..LIVE };
    pane.frame(1_000.0, (990.0, 1_010.0), opening(1));
    let mut before = span(pane.range());
    for _ in 0..200 {
        pane.frame(1_000.0, FRAME, opening(FIT_OPENING_BARS + 400));
        let now = span(pane.range());
        assert!(now >= before && now - before < 90.0, "{before} to {now}");
        before = now;
    }
    assert_eq!(pane.range(), FRAME);
    assert!(!pane.frame(1_000.0, (0.0, 5_000.0), LIVE), "opened");
}

/// History that fills a view held in the past is fitted too; no bar at all
/// frames nothing.
#[test]
fn history_filling_a_past_view_is_fitted() {
    let mut pane = Pane::placed(true);
    let past = LiveFrame {
        live: false,
        oldest: Some(-200),
        ..LIVE
    };
    for _ in 0..200 {
        pane.frame(1_000.0, (0.0, 2_000.0), past);
    }
    assert_eq!(pane.range(), (0.0, 2_000.0));
    let centred = LiveFrame {
        centre: true,
        ..LIVE
    };
    assert!(!pane.view.follow(None, FRAME, centred));
}

/// Older bars that come while the pane shows live are fitted once when they
/// fill room it had; a full pane, or the market alone, changes nothing.
#[test]
fn history_filling_a_live_pane_is_fitted_once() {
    let wide = (0.0, 2_000.0);
    let cases = [
        ("room filled", true, -200, wide),
        ("a full pane", false, -200, FRAME),
        ("no history", true, 0, FRAME),
        ("history cut short", true, 200, FRAME),
    ];
    for (name, room, oldest, fitted) in cases {
        let mut pane = Pane {
            view: PriceView::new(),
            now: 0.0,
        };
        let opened = LiveFrame {
            oldest: Some(0),
            room,
            ..LIVE
        };
        pane.frame(1_000.0, FRAME, opened);
        let filled = LiveFrame {
            oldest: Some(oldest),
            ..LIVE
        };
        for _ in 0..200 {
            pane.frame(1_000.0, wide, filled);
        }
        assert_eq!(pane.range(), fitted, "{name}");
        for _ in 0..200 {
            pane.frame(1_000.0, (-5_000.0, 5_000.0), filled);
        }
        assert_eq!(pane.range(), fitted, "{name}: once");
    }
}

/// The history of a bar rule he just chose is fitted in the frame it comes,
/// menu open or not, but never under his hand nor over his own framing; the
/// market never brings that fit, and nothing repeats it.
#[test]
fn a_new_bar_rule_fits_its_history_the_moment_it_comes() {
    let (few, wide) = ((990.0, 1_010.0), (0.0, 2_000.0));
    let forming = LiveFrame {
        bars: 1,
        oldest: Some(0),
        room: true,
        ..LIVE
    };
    let menu = LiveFrame {
        busy: true,
        ..forming
    };
    let hand = LiveFrame { held: true, ..menu };
    for (name, before, held) in [
        ("menu closed", forming, false),
        ("menu open", menu, false),
        ("in his hand", hand, true),
    ] {
        let mut pane = Pane::placed(false);
        pane.view.fit_new_rule();
        for _ in 0..30 {
            pane.frame(1_000.0, few, before);
        }
        assert!(!pane.frame(1_000.0, wide, menu), "{name}: the market");
        let filled = LiveFrame {
            bars: 900,
            oldest: Some(-900),
            room: false,
            ..before
        };
        pane.frame(1_000.0, wide, filled);
        assert_eq!(pane.range(), if held { few } else { wide }, "{name}");
        let let_go = LiveFrame {
            held: false,
            ..filled
        };
        pane.frame(1_000.0, wide, let_go);
        assert_eq!(pane.range(), wide, "{name}: whole");
        for step in 1..600 {
            let older = LiveFrame {
                oldest: Some(-900 - step),
                busy: false,
                ..filled
            };
            assert!(!pane.frame(1_000.0, (-5_000.0, 5_000.0), older), "{name}");
        }
    }

    let filled = LiveFrame {
        oldest: Some(-900),
        ..menu
    };
    let ends: [(&str, Gesture, _); 2] = [
        (
            "his own framing",
            |p| _ = p.view.set_manual_range(FRAME.0, FRAME.1),
            FRAME,
        ),
        ("another market", |p| p.view.forget_framing(), few),
    ];
    for (name, end, left) in ends {
        let mut pane = Pane::placed(true);
        pane.view.fit_new_rule();
        pane.frame(1_000.0, few, menu);
        end(&mut pane);
        pane.frame(1_000.0, few, menu);
        assert!(!pane.frame(1_000.0, wide, filled), "{name}");
        assert_eq!(pane.range(), left, "{name}");
    }
}

/// The held fit is the same on the bars' axis and on the native tape's, whose
/// own window refits by jumps.
#[test]
fn both_price_sources_hold_the_fit_they_opened_on() {
    for native_tape in [false, true] {
        let mut pane = Pane {
            view: PriceView::new(),
            now: 0.0,
        };
        let mut fit = PriceAxisFit {
            native_tape,
            tape_range: Some((900.0, 1_100.0)),
            previous_auto: None,
            bounds: (0.0, HEIGHT),
            tape_padding_px: 30.0,
        };
        let mut opened = None;
        for step in 0..3_000_u32 {
            let price = 1_000.0 + f64::from(step) * 0.5;
            let bars = [bar(price - 80.0, price + 60.0, price)];
            fit.tape_range = Some((price - 20.0, price + 5.0));
            let (auto, _) = fit.resolve(bars.iter(), None, bars.last()).unwrap();
            fit.previous_auto = Some(auto);
            pane.frame(price, auto, LIVE);
            let held = span(pane.range());
            let opened = *opened.get_or_insert(held);
            assert!((held - opened).abs() < 1e-6, "native {native_tape}: {held}");
            assert!(pane.place(price).abs() < 1.0, "native {native_tape}");
        }
    }
}
