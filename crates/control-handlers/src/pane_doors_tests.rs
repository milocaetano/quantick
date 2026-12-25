//! Smoke tests for each control door on a tab's pane over session's core.
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_drawings::DrawingBand;
use quantick_layers::OrderflowSwitch;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_session::pane_stack::{StackPane, TabPane};
use quantick_session::tab::test_support::{TestPane, trade};

use crate::analysis::AnalysisPane;
use crate::annotate::AnnotatedPane;
use crate::axis_pane::AxisPane;
use crate::bubble_pane::BubblePane;
use crate::bubble_scale::BubbleScalePort;
use crate::flow_door::FlowConfigPane;
use crate::opening_scale::OpeningScalePort;
use crate::pane_marks::PaneMarks;

#[test]
fn a_time_pane_refuses_every_order_flow_door() {
    let mut pane = TestPane::time(7, 60_000);
    assert!(pane.bubble_scale_pane().is_err());
    assert!(
        pane.set_bubble_scale(BubbleScaleTarget::Candle, 1.0)
            .is_err()
    );
    assert!(pane.tick_flow_active().is_err());
    assert!(pane.flow_door().is_none());
    assert!(pane.bubble_look().is_none() && pane.asset_save().is_none());
    assert!(pane.native_tape().is_none());
}

#[test]
fn a_flow_pane_answers_from_its_core() {
    let mut pane = TestPane::flow(
        3,
        quantick_chart::state::BarSpec::Time(60_000),
        "BTC".into(),
    );
    assert_eq!(AnalysisPane::pane_id(&pane), 3);
    assert_eq!(AnnotatedPane::pane_id(&pane), 3);
    assert_eq!(pane.marks_bars(), *pane.core().series.state.spec());
    assert!(
        !pane
            .bubble_scale_pane()
            .expect("a flow pane has a view")
            .tick_chart
    );
    assert!(!pane.tick_flow_active().expect("a flow pane has a view"));
    assert!(pane.flow_door().is_some() && pane.bubble_look().is_some());
    assert_eq!(pane.band_refusal(&DrawingBand::Price), None);
    pane.frame_price_range(10.0, 20.0);
    assert!(!pane.framing().price_auto_fit);
    pane.fit_prices();
    assert!(pane.framing().price_auto_fit);
}

/// The tape's live centre is its double click, the zoomed one its triple: it
/// returns a held tape to live, asks for the centred price and leaves the
/// candles' view alone. A pane without a tape refuses both and moves nothing.
#[test]
fn the_live_centre_takes_the_tape_where_there_is_one() {
    let spec = quantick_chart::state::BarSpec::Time(60_000);
    let mut pane = TestPane::flow(3, spec, "BTC".into());
    pane.core_mut().model.viewport.pan_pixels(64.0, 100);
    for tape_shown in [false, true] {
        for zoom_in in [false, true] {
            let flow = pane.core_mut().orderflow.as_mut().unwrap();
            for switch in [OrderflowSwitch::Tape, OrderflowSwitch::TapeOnly] {
                flow.switch_layer(switch, tape_shown);
            }
            flow.set_live_clock_at(Some(200_000), 0);
            flow.set_tape_end(TapeEnd::Past { end_ms: 150_000 });
            let window = flow.live_lane_window();
            let name = format!("tape {tape_shown}, zoom {zoom_in}");
            assert_eq!(!flow.tape_end().is_live(), tape_shown, "{name}: held");
            assert_eq!(pane.centre_live(true, zoom_in), tape_shown, "{name}");
            let core = pane.core_mut();
            assert_eq!(core.model.take_live_centre(), tape_shown, "{name}");
            assert!(!core.model.viewport.follows_live(), "{name}: the candles");
            let flow = core.orderflow.as_ref().unwrap();
            assert!(flow.tape_end().is_live(), "{name}: the tape");
            let zoomed = flow.live_lane_window() != window;
            assert_eq!(zoomed, tape_shown && zoom_in, "{name}");
        }
    }
    let mut time = TestPane::time(7, 60_000);
    assert!(!time.centre_live(true, false) && !time.core_mut().model.take_live_centre());
}

/// Older trades that arrive before a view held in the past move its edge, not
/// the trader's framing: only his own pan or zoom changes what the frame
/// tells the price view.
#[test]
fn history_that_arrives_is_not_the_traders_move() {
    let spec = quantick_chart::state::BarSpec::Tick(1);
    let mut pane = TestPane::flow(3, spec, "BTC".into());
    let core = pane.core_mut();
    let trades: Vec<_> = (1..=9_000).map(trade).collect();
    core.prepend_history(&trades[8_000..]);
    core.model.viewport.pan_pixels(333.3, core.slots());
    let before = core.live_frame(false, 600.0);
    assert!(!before.live, "held in the past");
    assert!(core.prepend_history(&trades[..8_000]) > 0);
    let after = core.live_frame(false, 600.0);
    assert_eq!(after.view, before.view);
    assert!(after.oldest < before.oldest);
    core.model.viewport.pan_pixels(1.0, core.slots());
    assert_ne!(core.live_frame(false, 600.0).view, before.view);
}
