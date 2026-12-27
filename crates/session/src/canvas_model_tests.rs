//! The canvas model decides what is drawn and who holds focus, in every
//! layout and fold the canvas can take, with no window around it.
use super::*;
use quantick_workspace::canvas::{CanvasRect, PRIMARY_MONITOR, seat_slot};

const FLOW: PaneSide = PaneSide::Flow;
const TOP: PaneSide = PaneSide::Time(0);
const BOTTOM: PaneSide = PaneSide::Time(1);

/// `layout` with its charts built, folded as a restored workspace has it:
/// the column and flow folds first, then the stack's own.
fn arranged(layout: CanvasLayout, flow: bool, context: bool, slots: &[bool]) -> CanvasModel {
    let mut model = CanvasModel::default();
    let switched = model.switch_layout(layout, 0, FLOW);
    assert!(
        layout == CanvasLayout::Single || switched.is_some(),
        "{layout:?}"
    );
    model.fold(false, context);
    model.fold(true, flow);
    let shares = vec![1.0 / slots.len().max(1) as f32; slots.len()];
    model.restore_context_heights(&shares, slots);
    model
}

fn built(layout: CanvasLayout) -> usize {
    layout.preset().count(PaneKind::Time)
}

/// A layout, its flow and column folds, the stack's folds, and what is drawn.
#[rustfmt::skip]
type Case = (&'static str, CanvasLayout, bool, bool, &'static [bool], &'static [PaneSide]);

#[test]
fn every_arrangement_draws_the_panes_it_leaves_open() {
    use CanvasLayout::{Single, Time, TimeAndFlow, TimeTimeAndFlow};
    #[rustfmt::skip]
    let cases: &[Case] = &[
        ("time+flow", TimeAndFlow, false, false, &[false], &[TOP, FLOW]),
        ("flow put away", TimeAndFlow, true, false, &[false], &[TOP]),
        ("context put away", TimeAndFlow, false, true, &[false], &[FLOW]),
        ("stack", TimeTimeAndFlow, false, false, &[false, false], &[TOP, BOTTOM, FLOW]),
        ("stack, flow away", TimeTimeAndFlow, true, false, &[false, false], &[TOP, BOTTOM]),
        ("stack, top folded", TimeTimeAndFlow, false, false, &[true, false], &[BOTTOM, FLOW]),
        ("stack, bottom folded", TimeTimeAndFlow, false, false, &[false, true], &[TOP, FLOW]),
        ("stack, flow and top away", TimeTimeAndFlow, true, false, &[true, false], &[BOTTOM]),
        ("stack, context away", TimeTimeAndFlow, false, true, &[false, false], &[FLOW]),
        ("time", Time, false, false, &[false], &[TOP]),
        ("flow", Single, false, false, &[], &[FLOW]),
    ];
    for &(name, layout, flow, context, slots, drawn) in cases {
        let model = arranged(layout, flow, context, slots);
        let shown = model.drawn_panes(built(layout));
        assert_eq!(shown.count(), drawn.len(), "{name}: panes on screen");
        for side in [FLOW, TOP, BOTTOM] {
            let on = drawn.contains(&side);
            assert_eq!(shown.shows(side), on, "{name}: {side:?} drawn");
            assert!(
                !(on && model.pane_collapsed(side)),
                "{name}: {side:?} folded"
            );
            let focused = model.focused_side(built(layout), side);
            assert!(shown.shows(focused), "{name}: focus {focused:?} is drawn");
            assert_eq!(focused == side, on, "{name}: a drawn {side:?} keeps focus");
        }
    }
}

#[test]
fn focus_leaves_a_minimized_pane() {
    let mut model = arranged(CanvasLayout::TimeTimeAndFlow, false, false, &[false, false]);
    assert_eq!(model.focused_side(2, TOP), TOP);
    let slot = seat_slot(&model.state, &mut model.seats, Some(0)).expect("seated");
    assert_eq!(model.state.minimize(slot), Ok(true));
    let drawn = model.drawn_panes(2);
    assert!(!drawn.shows(TOP), "a strip only");
    let focused = model.focused_side(2, TOP);
    assert_ne!(focused, TOP, "focus left the folded chart");
    assert!(drawn.shows(focused), "{focused:?} is drawn");
}

#[test]
fn a_switch_reveals_focus_and_asks_only_for_missing_charts() {
    let mut model = CanvasModel::default();
    let revealed = model.switch_layout(CanvasLayout::TimeTimeAndFlow, 1, FLOW);
    assert_eq!(revealed, Some(TOP), "the context column appears focused");
    assert_eq!(model.pending_context_panes, 1, "one chart stands already");
    // Set, never raised: back to one context chart asks for none.
    assert!(
        model
            .switch_layout(CanvasLayout::TimeAndFlow, 1, TOP)
            .is_some()
    );
    assert_eq!(model.pending_context_panes, 0);
    // The same layout again opens its folds but is no switch.
    model.fold(false, true);
    assert_eq!(model.switch_layout(CanvasLayout::TimeAndFlow, 1, TOP), None);
    assert_eq!(model.folds(), (false, false), "the picked layout opens");
}

/// Each switch focuses the pane it reveals, so the first command after it
/// lands on the chart that just appeared.
#[test]
fn each_switch_focuses_the_pane_it_reveals() {
    use CanvasLayout::{Single, Time, TimeAndFlow};
    let mut model = CanvasModel::default();
    let mut focus = FLOW;
    for (name, layout, focused) in [
        ("single to the split reveals the chart", TimeAndFlow, TOP),
        ("back to single", Single, FLOW),
        ("single to time", Time, TOP),
        ("time to the split reveals the flow pane", TimeAndFlow, FLOW),
    ] {
        focus = model.switch_layout(layout, 1, focus).expect(name);
        assert_eq!(model.focused_side(1, focus), focused, "{name}");
    }
}

#[test]
fn nothing_built_falls_back_by_layout() {
    let mut model = CanvasModel::default();
    assert_eq!(
        model.focused_side(0, TOP),
        FLOW,
        "no chart yet: the flow pane"
    );
    model.switch_layout(CanvasLayout::Time, 0, FLOW);
    assert_eq!(model.context_panes_shown(0), 0);
    assert!(!model.shows_context_charts(0));
    assert_eq!(model.focused_side(1, FLOW), TOP, "no flow pane: the chart");
}

#[test]
fn opening_bars_keep_the_top_interval_for_every_later_slot() {
    use quantick_engine::bar_registry::definitions::{TICK, TIME};
    let mut model = CanvasModel::default();
    let default = model.time_pane_opening_interval_ms;
    model.open_context_on(&[]);
    assert_eq!(
        model.time_pane_opening_interval_ms, default,
        "none leaves it"
    );
    let saved = [TIME.of(300_000), TICK.of(1_000)];
    model.open_context_on(&saved);
    assert_eq!(model.time_pane_opening_interval_ms, 300_000);
    assert_eq!(model.context_opening_bars, saved);
    model.open_context_on(&[TICK.of(1_000)]);
    assert_eq!(
        model.time_pane_opening_interval_ms, default,
        "a top chart on no interval names none for the slots past the list"
    );
}

/// Collapse reports whether it changed anything, so a caller that retried
/// a dropped call can tell "nothing happened" from "it worked".
#[test]
fn collapsing_reports_change_and_is_idempotent() {
    let mut model = CanvasModel::default();
    // A fold needs two sides: the flow pane alone has nothing to put away.
    assert!(!model.fold(false, true), "nothing beside the flow pane");
    model.switch_layout(CanvasLayout::TimeAndFlow, 0, FLOW);
    assert!(model.fold(false, true), "the first collapse changes it");
    assert!(
        !model.fold(false, true),
        "the second is a no-op and says so"
    );
    assert!(model.fold(false, false), "and it comes back");
    assert!(!model.fold(false, false));
}

/// The width the column springs back to is never spent by putting it away
/// — however many times it is put away.
#[test]
fn collapsing_never_spends_the_remembered_width() {
    let mut model = CanvasModel::default();
    model.switch_layout(CanvasLayout::TimeAndFlow, 0, FLOW);
    model.split_fraction = 0.42;
    for _ in 0..3 {
        assert!(model.fold(false, true), "it folds");
        assert!(model.fold(false, false), "and opens");
    }
    assert_eq!(
        model.split_fraction, 0.42,
        "the column came back at a width the trader never chose"
    );
}

/// The flow pane stands in its own window only while popped out: not docked,
/// folded or floating over the canvas, nor when a context chart is out.
#[test]
fn only_a_popped_out_flow_pane_is_in_its_own_window() {
    let area = CanvasRect::new(0.0, 0.0, 640.0, 420.0);
    let split = |folded| arranged(CanvasLayout::TimeAndFlow, folded, false, &[false]);
    let slot = |model: &mut CanvasModel, seat| {
        seat_slot(&model.state, &mut model.seats, seat).expect("the canvas holds it")
    };
    assert!(!split(true).flow_in_own_window(), "folded");
    let mut model = split(false);
    let time = slot(&mut model, Some(0));
    model.state.pop_out(time, PRIMARY_MONITOR, area).unwrap();
    assert!(!model.flow_in_own_window(), "the context chart left");

    let mut model = split(false);
    assert!(!model.flow_in_own_window(), "docked");
    let flow = slot(&mut model, None);
    model.state.pop_out(flow, PRIMARY_MONITOR, area).unwrap();
    assert!(model.flow_in_own_window());
    model.state.float(flow, area).unwrap();
    assert!(!model.flow_in_own_window(), "over the canvas");
}

/// The toggle puts the charts away beside a docked flow pane and brings them
/// back; with the flow pane in no split of the canvas it asks for nothing.
#[test]
fn the_context_toggle_asks_only_beside_a_docked_flow_pane() {
    let mut model = CanvasModel::default();
    assert_eq!(model.context_toggle(), None, "the flow pane alone");
    model.switch_layout(CanvasLayout::TimeAndFlow, 0, FLOW);
    assert_eq!(model.context_toggle(), Some(true));
    model.fold(false, true);
    assert_eq!(model.context_toggle(), Some(false));
    model.fold(false, false);

    let area = CanvasRect::new(0.0, 0.0, 400.0, 300.0);
    let flow = seat_slot(&model.state, &mut model.seats, None).expect("the flow pane");
    model.state.float(flow, area).unwrap();
    assert_eq!(model.context_toggle(), None, "the flow pane floats");
}
