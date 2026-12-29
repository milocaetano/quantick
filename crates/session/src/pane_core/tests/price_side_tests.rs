//! Which side's price axis each reader of the pane gets.

use quantick_chart_interaction::pane::Intent;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_orderflow::{ConfigDoor, LaneSide};

use crate::pane_stack::TabPane;
use crate::tab::test_support::TestPane;

const TRAIL: Option<LaneSide> = Some(LaneSide::Trail);
const TAPE: Option<LaneSide> = Some(LaneSide::Tape);

fn flow_pane(tape_only: bool) -> TestPane {
    let mut pane = TestPane::flow(1, TICK.of(50), "TESTUSDT".to_owned());
    let flow = pane.orderflow.as_mut().expect("a flow pane");
    flow.edit_config(&mut |config| {
        config.live_lane.set_tape_only(tape_only);
    });
    pane
}

#[test]
fn an_order_reads_the_side_it_was_pressed_on_until_its_release() {
    let mut pane = flow_pane(false);
    // The pointer's side, the button pressed, the button held or let go now.
    for (row, under, pressed, held, side) in [
        (
            "an aim over the trail",
            TRAIL,
            false,
            false,
            LaneSide::Trail,
        ),
        ("an aim over the tape", TAPE, false, false, LaneSide::Tape),
        ("a press on the tape", TAPE, true, true, LaneSide::Tape),
        ("dragged over the trail", TRAIL, false, true, LaneSide::Tape),
        ("dragged off the chart", None, false, true, LaneSide::Tape),
        (
            "released over the trail",
            TRAIL,
            false,
            true,
            LaneSide::Tape,
        ),
        ("the frame after", TRAIL, false, false, LaneSide::Trail),
        ("a press on the trail", TRAIL, true, true, LaneSide::Trail),
        (
            "a new press, no release read",
            TAPE,
            true,
            true,
            LaneSide::Tape,
        ),
        ("a press off the chart", None, true, true, LaneSide::Trail),
        (
            "dragged in from off the chart",
            TAPE,
            false,
            true,
            LaneSide::Tape,
        ),
    ] {
        assert_eq!(pane.order_side(under, pressed, held), side, "{row}");
        assert_eq!(pane.hand_side(under), side, "{row}: painted");
    }
}

#[test]
fn a_reader_no_pointer_places_gets_the_trail_while_it_is_shown() {
    for (tape_only, side) in [(false, LaneSide::Trail), (true, LaneSide::Tape)] {
        let mut pane = flow_pane(tape_only);
        assert_eq!(pane.axis_side(), side);
        assert_eq!(pane.order_side(None, false, false), side);
    }
}

#[test]
fn a_price_gesture_writes_the_view_of_the_side_it_names() {
    let auto = Some((100.0, 200.0));
    for (tape_price, side) in [(false, LaneSide::Trail), (true, LaneSide::Tape)] {
        let mut pane = flow_pane(false);
        pane.refit_on_axis_mode();
        pane.navigate(Intent::Pan {
            delta: [0.0, 50.0],
            total: 1,
            tape: false,
            tape_price,
            span_px: None,
            height: 500.0,
            auto,
        });
        let panned = pane.price_view_of(side).manual_range();
        assert_eq!(panned, Some((110.0, 210.0)), "{side:?}");
        assert!(!pane.refit_on_axis_mode(), "the same mode keeps the pan");
        let flow = pane.orderflow.as_mut().expect("a flow pane");
        flow.edit_config(&mut |config| _ = config.live_lane.set_tape_only(true));
        assert!(pane.refit_on_axis_mode());
        assert!(pane.price_view_of(side).is_auto(), "{side:?}");
    }
}

#[test]
fn only_a_hand_that_moved_pans_and_a_press_waits_for_the_next_frame() {
    for (row, delta, panned) in [
        ("a button held still", [0.0, 0.0], false),
        ("up", [0.0, -3.0], true),
        ("sideways", [3.0, 0.0], true),
    ] {
        let mut pane = flow_pane(true);
        pane.navigate(Intent::Pan {
            delta,
            total: 1,
            tape: true,
            tape_price: true,
            span_px: None,
            height: 500.0,
            auto: Some((100.0, 200.0)),
        });
        assert!(!pane.take_pan(true), "{row}: pressed again");
        assert_eq!(pane.take_pan(false), panned, "{row}");
        assert!(!pane.take_pan(false), "{row}: said once");
    }
}

#[test]
fn measure_inside_tags_updates_both_sides() {
    let mut pane = flow_pane(false);
    for side in [LaneSide::Trail, LaneSide::Tape] {
        pane.price_view_mut(side).set_axis_open(false);
    }
    let metrics = quantick_appearance::AxisMetrics {
        gutter: 96.0,
        ..Default::default()
    };
    pane.measure_inside_tags(&metrics);
    for side in [LaneSide::Trail, LaneSide::Tape] {
        let scale = pane.price_view_of(side).scale((100.0, 200.0), 0.0, 500.0);
        assert_eq!(scale.inside_tags(), Some(metrics.gutter), "{side:?}");
    }
}
