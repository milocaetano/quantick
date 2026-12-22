//! The last price on the real pane while it follows live, and the double
//! click that centres it, at every layout of the trail and the tape. The rule
//! is `quantick_chart::price_view`'s; these hold the frame that feeds it.
use super::*;
use egui::Pos2;
use rust_decimal::prelude::ToPrimitive as _;

/// Native tape, tape only: the trail beside its tape, beside an ordinary
/// lane, and the tape alone.
const LAYOUTS: [(bool, bool); 3] = [(true, false), (false, false), (true, true)];

/// The split at a layout and in a manual frame, a point on its tape and one off it.
fn framed((native, only): (bool, bool), (lo, hi): (f64, f64)) -> (AppHarness, Pos2, Pos2) {
    let (mut h, tape, candles) = tape_split();
    let view = h.state_mut().active_tab_mut().tape_mut();
    view.edit_config(|config| config.live_lane.native_tape = native);
    view.switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, only);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    assert!(pane.price_view.set_manual_range(lo, hi));
    h.run_steps(2);
    let config = h.state().active_tab().tape().cached_config();
    assert_eq!((config.native_tape(), config.tape_only()), (native, only));
    (h, tape, candles)
}

fn assert_shown(h: &AppHarness, name: &str) {
    let pane = &h.state().active_tab().flow_pane;
    let state = &pane.series.state;
    let newest = state.partial().or(state.bars().last()).unwrap();
    let (lo, hi) = (pane.price_view).resolve(pane.frame.auto_range.expect("fitted"));
    let shown = (lo..=hi).contains(&newest.close.to_f64().unwrap());
    assert!(shown, "{name}: {} off {lo}..{hi}", newest.close);
}

/// Forty prints, a new bar each and a frame each.
fn run_price(h: &mut AppHarness, from: i64, step: Decimal, mut each: impl FnMut(&AppHarness)) {
    for tick in 1..=40 {
        let mut print = trade(400 + tick);
        print.price = Decimal::from(from) + step * Decimal::from(tick);
        (h.state_mut().active_tab_mut()).ingest_live_trade_at(&print, 50_000);
        h.step();
        each(h);
    }
}

#[test]
fn a_live_price_never_leaves_the_pane_at_any_layout() {
    for layout in LAYOUTS {
        for auto in [false, true] {
            for step in [Decimal::new(2, 1), Decimal::from(-3)] {
                let (mut h, _, _) = framed(layout, (95.0, 107.0));
                let pane = &mut h.state_mut().active_tab_mut().flow_pane;
                if auto {
                    pane.price_view.reset();
                }
                // Pushed 50 bars into the empty canvas, more than print here,
                // the newest bar shows throughout.
                pane.core.model.viewport.pan_pixels(-400.0, pane.slots());
                let name = format!("{layout:?}, auto {auto}, step {step}");
                run_price(&mut h, 500, step, |h| assert_shown(h, &name));
            }
        }
    }
}

/// A real vertical drag on the candles wobbles a few pixels sideways: the
/// pane is still live after it, and every print stays shown.
#[test]
fn a_vertical_drag_that_wobbles_leaves_the_candles_following_the_price() {
    let (mut h, _, candles) = tape_split();
    drag_on(&mut h, candles, candles + egui::vec2(-3.0, -90.0));
    h.step();
    assert!(!h.state().active_tab().flow_pane.price_view.is_auto());
    run_price(&mut h, 105, Decimal::ONE, |h| assert_shown(h, "wobbled"));
}

/// While a button is down on the pane the axis stands still under it, so an
/// order line in the hand keeps its price; let go, the price comes back.
#[test]
fn the_axis_stands_still_under_a_held_button() {
    let (mut h, _, at) = framed(LAYOUTS[0], (95.0, 107.0));
    step_with(&mut h, [press_at(at, true)]);
    run_price(&mut h, 105, Decimal::ONE, |_| {});
    let pane = &h.state().active_tab().flow_pane;
    assert_eq!(pane.price_view.manual_range(), Some((95.0, 107.0)));
    step_with(&mut h, [press_at(at, false), vec![]]);
    assert_shown(&h, "let go");
}

/// Live, centred or not: the tape's double click ends with the last price at
/// mid-height, as the candles' does. A held tape's is
/// `double_click_then_vertical_pan_works_on_both_sides_and_orientations`.
#[test]
fn a_double_click_on_a_live_tape_centres_the_price_at_every_layout() {
    for layout in LAYOUTS {
        for frame in [(95.0, 115.0), (900.0, 910.0)] {
            let (mut h, tape, _) = framed(layout, frame);
            let before = candles_view(h.state());
            click_at(&mut h, tape);
            click_at(&mut h, tape);
            h.step();
            assert_last_price_centred(&h.state().active_tab().flow_pane);
            assert_eq!(candles_view(h.state()), before, "{layout:?}, {frame:?}");
        }
    }
}
