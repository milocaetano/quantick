//! The last price on the real pane while it follows live, and the double
//! click that centres it, at every layout of the trail and the tape. The rule
//! is `quantick_chart::price_view`'s; these hold the frame that feeds it.
use super::*;
use rust_decimal::prelude::ToPrimitive as _;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Layout {
    TrailBesideTape,
    OrdinaryLane,
    TapeOnly,
}
const LAYOUTS: [Layout; 3] = [
    Layout::TrailBesideTape,
    Layout::OrdinaryLane,
    Layout::TapeOnly,
];

/// The split at `layout`, and a point on its tape.
fn laid_out(layout: Layout) -> (AppHarness, egui::Pos2) {
    let (mut h, tape, _) = tape_split();
    let view = h.state_mut().active_tab_mut().tape_mut();
    match layout {
        Layout::TrailBesideTape => {}
        Layout::OrdinaryLane => {
            assert!(view.edit_config(|config| config.live_lane.native_tape = false));
        }
        Layout::TapeOnly => {
            view.switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
        }
    }
    h.step();
    h.step();
    let config = h.state().active_tab().tape().cached_config();
    assert_eq!(config.native_tape(), layout != Layout::OrdinaryLane);
    (h, tape)
}

/// The newest close and the range the pane draws it on.
fn price_on(h: &AppHarness) -> (f64, (f64, f64)) {
    let pane = &h.state().active_tab().flow_pane;
    let state = &pane.series.state;
    let newest = state.partial().or(state.bars().last()).unwrap();
    let auto = pane.frame.auto_range.expect("fitted");
    (
        newest.close.to_f64().unwrap(),
        pane.price_view.resolve(auto),
    )
}

#[test]
fn a_live_price_never_leaves_the_pane_at_any_layout() {
    for layout in LAYOUTS {
        for manual in [false, true] {
            for step in [Decimal::new(2, 1), Decimal::from(-3)] {
                let (mut h, _) = laid_out(layout);
                let pane = &mut h.state_mut().active_tab_mut().flow_pane;
                if manual {
                    assert!(pane.price_view.set_manual_range(95.0, 107.0));
                    // Pushed 50 bars into the empty canvas, more than print
                    // here, the newest bar shows throughout.
                    pane.core.model.viewport.pan_pixels(-400.0, pane.slots());
                }
                h.step();
                for tick in 1..=40 {
                    let mut print = trade(400 + tick);
                    print.price = Decimal::from(500) + step * Decimal::from(tick);
                    (h.state_mut().active_tab_mut()).ingest_live_trade_at(&print, 50_000);
                    h.step();
                    let (price, (lo, hi)) = price_on(&h);
                    assert!(
                        (lo..=hi).contains(&price),
                        "{layout:?}, manual {manual}, step {step}, tick {tick}: {price} off {lo}..{hi}"
                    );
                }
                let pane = &h.state().active_tab().flow_pane;
                assert_eq!(pane.price_view.is_auto(), !manual, "{layout:?}");
            }
        }
    }
}

/// Print past the frame, a new bar each time, a frame a print.
fn climb(h: &mut AppHarness) {
    for tick in 1..=30 {
        let mut print = trade(400 + tick);
        print.price = Decimal::from(105 + tick);
        (h.state_mut().active_tab_mut()).ingest_live_trade_at(&print, 50_000);
        h.step();
    }
}

fn shown(h: &AppHarness) -> bool {
    let (price, (lo, hi)) = price_on(h);
    (lo..=hi).contains(&price)
}

/// A real vertical drag on the candles wobbles a few pixels sideways: the
/// pane is still live after it, and the price stays shown.
#[test]
fn a_vertical_drag_that_wobbles_leaves_the_candles_following_the_price() {
    for wobble in [-3.0, 3.0] {
        let (mut h, _, candles) = tape_split();
        drag_on(&mut h, candles, candles + egui::vec2(wobble, -90.0));
        h.step();
        assert!(shown(&h), "{wobble}: the drag left the price on the pane");
        let pane = &h.state().active_tab().flow_pane;
        assert!(!pane.price_view.is_auto() && pane.model.viewport.follows_live());
        climb(&mut h);
        assert!(shown(&h), "{wobble}: {:?}", price_on(&h));
    }
}

/// While a button is down on the pane the axis stands still under it, so an
/// order line in the hand keeps its price; let go, the price comes back.
#[test]
fn the_axis_stands_still_under_a_held_button() {
    let (mut h, _, candles) = tape_split();
    let view = &mut h.state_mut().active_tab_mut().flow_pane.price_view;
    assert!(view.set_manual_range(95.0, 107.0));
    h.step();
    step_with(&mut h, [press_at(candles, true)]);
    climb(&mut h);
    let view = &h.state().active_tab().flow_pane.price_view;
    assert_eq!(view.manual_range(), Some((95.0, 107.0)));
    step_with(&mut h, [press_at(candles, false), vec![]]);
    assert!(shown(&h), "{:?}", price_on(&h));
}

/// Live or held, centred or not: the tape's double click ends live with the
/// last price at mid-height, as the candles' does.
#[test]
fn a_double_click_on_the_tape_centres_the_price_at_every_layout() {
    for layout in LAYOUTS {
        for held in [false, true] {
            if held && layout == Layout::OrdinaryLane {
                continue; // It has no time of its own to hold.
            }
            for manual in [None, Some((95.0, 115.0)), Some((900.0, 910.0))] {
                let (mut h, tape) = laid_out(layout);
                let before = candles_view(h.state());
                let tab = h.state_mut().active_tab_mut();
                if let Some((lo, hi)) = manual {
                    assert!(tab.flow_pane.price_view.set_manual_range(lo, hi));
                }
                if held {
                    tab.tape_mut()
                        .set_tape_end(TapeEnd::Past { end_ms: 30_000 });
                    tab.tape_mut().flush_for_test();
                }
                h.step();
                click_at(&mut h, tape);
                click_at(&mut h, tape);
                h.step();
                let name = format!("{layout:?}, held {held}, {manual:?}");
                assert!(h.state().active_tab().tape().tape_end().is_live(), "{name}");
                println!("{name}");
                assert_last_price_centred(&h.state().active_tab().flow_pane);
                assert_eq!(candles_view(h.state()), before, "{name}");
            }
        }
    }
}

/// The tape's double and triple click by name, in tape only, where the
/// candles' axis is refused.
#[test]
fn the_named_live_centre_on_the_tape_returns_it_and_centres_the_price() {
    let (mut h, _) = laid_out(Layout::TapeOnly);
    let pane_id = h.state().active_tab().flow_pane.id.to_string();
    let tab_id = h.state().runtime.tabs.active_id().to_string();
    for (to, zooms) in [("live_centre", false), ("live_centre_zoom_in", true)] {
        let tab = h.state_mut().active_tab_mut();
        assert!(tab.flow_pane.price_view.set_manual_range(900.0, 910.0));
        tab.tape_mut()
            .set_tape_end(TapeEnd::Past { end_ms: 30_000 });
        let window = tab.tape().live_lane_window();
        let input = json!({"tab_id": tab_id, "pane_id": pane_id, "axis": "tape", "to": to});
        (h.state_mut())
            .control_action("chart.time_axis.reset", 1, ActionOrigin::Human, input)
            .expect("the tape is on the pane");
        h.step();
        let tab = h.state().active_tab();
        assert!(tab.tape().tape_end().is_live(), "{to}");
        assert_eq!(tab.tape().live_lane_window() != window, zooms, "{to}");
        assert_last_price_centred(&tab.flow_pane);
    }
}
