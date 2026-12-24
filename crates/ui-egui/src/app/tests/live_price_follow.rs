//! The last price on the real pane while live, and the double click that
//! centres it. The rule is `quantick_chart::price_view`'s; this is its frame.
use super::*;
use egui::Pos2;
use quantick_workspace::canvas::PaneKind;
use rust_decimal::prelude::ToPrimitive as _;

/// Native tape, tape only: the trail by its tape, by a plain lane; no trail.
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
    assert_eq!(
        h.state().active_tab().flow_pane.tape_modes(),
        (only, native)
    );
    (h, tape, candles)
}

fn range(h: &AppHarness) -> (f64, f64) {
    let pane = &h.state().active_tab().flow_pane;
    (pane.price_view).resolve(pane.frame.auto_range.expect("fitted"))
}

fn assert_shown(h: &AppHarness, name: &str) {
    let pane = &h.state().active_tab().flow_pane;
    let state = &pane.series.state;
    let newest = state.partial().or(state.bars().last()).unwrap();
    let (lo, hi) = range(h);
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

/// Past the pause that follows the trader's last act.
fn rest(h: &mut AppHarness) {
    let now = h.ctx.input(|input| input.time);
    h.input_mut().time = Some(now + 3.1);
    h.step();
}

#[test]
fn a_live_price_never_leaves_the_pane_nor_changes_its_span_at_any_layout() {
    for layout in LAYOUTS {
        for auto in [false, true] {
            for step in [Decimal::new(2, 1), Decimal::from(-3)] {
                let (mut h, _, _) = framed(layout, (95.0, 107.0));
                let pane = &mut h.state_mut().active_tab_mut().flow_pane;
                if auto {
                    pane.price_view.reset();
                }
                h.step();
                rest(&mut h);
                let (lo, hi) = range(&h);
                let name = format!("{layout:?}, auto {auto}, step {step}");
                run_price(&mut h, 101, step, |h| {
                    assert_shown(h, &name);
                    let (low, high) = range(h);
                    assert!((high - low - (hi - lo)).abs() < 1e-6, "{name}");
                });
            }
        }
    }
}

/// Whatever his hand is on, neither axis moves under it, though the price left the pane.
#[test]
fn nothing_moves_under_the_traders_hand() {
    type Act = fn(&mut AppHarness, egui::Pos2);
    let acts: [(&str, Act); 6] = [
        ("button", |h, at| step_with(h, [press_at(at, true)])),
        ("wheel", wheel),
        ("aim", |h, at| {
            let shift = egui::Event::ModifiersChanged(egui::Modifiers::SHIFT);
            step_with(h, [vec![egui::Event::PointerMoved(at), shift]]);
        }),
        ("armed", |h, at| {
            let (side, kind) = (
                quantick_engine::Side::Buy,
                quantick_trading::EntryKind::Limit,
            );
            (h.state_mut().active_tab_mut().paper).arm_for_tests(side, kind);
            step_with(h, [vec![egui::Event::PointerMoved(at)]]);
        }),
        ("drawing", |h, at| {
            let tool = crate::toolrail::Tool::Drawing(drawing_tool("trend-line"));
            h.state_mut().surfaces.toolrail.arm(tool);
            click_at(h, at);
        }),
        ("menu", |h, at| {
            let click = [true, false].map(|down| vec![secondary_button(at, down)]);
            step_with(h, click);
            assert!(egui::Popup::is_any_open(&h.ctx));
        }),
    ];
    for (name, act) in acts {
        let (mut h, _, at) = framed(LAYOUTS[0], (95.0, 107.0));
        rest(&mut h);
        act(&mut h, at);
        let (held, view) = (range(&h), candles_view(h.state()));
        let still = |h: &AppHarness| assert_eq!(range(h), held, "{name}");
        run_price(&mut h, 105, Decimal::ONE, still);
        if !matches!(name, "wheel" | "menu") {
            assert_eq!(candles_view(h.state()), view, "{name}: the bars");
        }
    }
}

/// A press on a chart that floats over the pane, or typing off it, is no hand on it.
#[test]
fn work_elsewhere_leaves_the_price_followed() {
    let (mut h, _, _) = framed(LAYOUTS[0], (95.0, 107.0));
    let slot = floating_pane_tests::add_chart(&mut h);
    let field = egui::Id::unique("a field elsewhere");
    egui::TextEdit::store_state(&h.ctx, field, Default::default());
    h.ctx.memory_mut(|memory| memory.request_focus(field));
    let at = floating_pane_tests::grip(h.state(), slot);
    step_with(&mut h, [press_at(at, true)]);
    rest(&mut h);
    run_price(&mut h, 101, Decimal::ONE, |h| assert_shown(h, "elsewhere"));
}

/// The pointer resting on the layout label, or on the strip it opens, is no
/// hand on the chart either: the price never leaves the pane under it.
#[test]
fn a_pointer_resting_on_the_layout_label_or_strip_leaves_the_price_followed() {
    for open in [false, true] {
        let (mut h, _, _) = framed(LAYOUTS[0], (95.0, 107.0));
        let id = format!("layout_strip.{}", h.state().active_tab().flow_pane.id);
        let foot = |h: &AppHarness| drawn(h.state(), &id).expect("the label or the strip");
        let label = foot(&h);
        if open {
            click_at(&mut h, label.center());
        } else {
            step_with(&mut h, [vec![egui::Event::PointerMoved(label.center())]]);
        }
        rest(&mut h);
        run_price(&mut h, 101, Decimal::ONE, |h| {
            assert_eq!(foot(h).width() > label.width(), open);
            assert_shown(h, &format!("open {open}"));
        });
    }
}

/// Nor is one on the corner button or dragging from it: no scale moves and an armed ticket
/// rests no order, nor once a price tag hangs into the corner and takes the button away.
#[test]
fn the_corner_button_holds_no_price_and_orders_nothing() {
    for (pressed, lo, step) in [(false, 95.0, 1), (true, 95.0, 1), (true, 99.99, 0)] {
        let (mut h, _, candles) = framed(LAYOUTS[0], (lo, 107.0));
        let panes = h.state().active_tab().canvas.state.panes();
        let flow = panes.iter().find(|pane| pane.1 == PaneKind::Flow);
        let id = format!("pane_corner.{}", flow.expect("a flow chart").0);
        step_with(&mut h, [vec![egui::Event::PointerMoved(candles)], vec![]]);
        let frame = &h.state().active_tab().flow_pane.frame;
        let corner = frame.area.expect("drawn").egui().max - egui::vec2(9.0, 9.0);
        assert_eq!(drawn(h.state(), &id).is_some(), lo < 99.0, "{lo}");
        let paper = &mut h.state_mut().active_tab_mut().paper;
        paper.arm_for_tests(
            quantick_engine::Side::Buy,
            quantick_trading::EntryKind::Limit,
        );
        let events = press_at(corner, true).into_iter();
        step_with(&mut h, [events.take(1 + usize::from(pressed)).collect()]);
        rest(&mut h);
        run_price(&mut h, 101, step.into(), |h| assert_shown(h, "corner"));
        if pressed {
            let before = range(&h);
            // Held for a frame of its own, so a widget under the press would drag.
            let over = vec![egui::Event::PointerMoved(candles)];
            step_with(&mut h, [over, vec![], press_at(candles, false)]);
            assert_eq!(range(&h), before, "the drag moved no scale");
        }
        assert!(h.state().active_tab().paper.working_orders().is_empty());
    }
}

/// The live tape's double click centres the price as the candles'. A held tape's is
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
