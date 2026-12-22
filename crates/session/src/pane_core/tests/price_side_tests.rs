//! Which side's price axis each reader of the pane gets.

use quantick_chart::state::BarSpec;
use quantick_orderflow::{ConfigDoor, LaneSide};

use crate::pane_stack::TabPane;
use crate::tab::test_support::TestPane;

const TRAIL: Option<LaneSide> = Some(LaneSide::Trail);
const TAPE: Option<LaneSide> = Some(LaneSide::Tape);

fn flow_pane(tape_only: bool) -> TestPane {
    let mut pane = TestPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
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
fn both_sides_read_one_price_view() {
    let pane = flow_pane(false);
    for side in [LaneSide::Trail, LaneSide::Tape] {
        assert!(std::ptr::eq(
            pane.price_view_of(side),
            &raw const pane.price_view
        ));
    }
}
