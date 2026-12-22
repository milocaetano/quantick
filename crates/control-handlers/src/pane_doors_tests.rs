//! Smoke tests for each control door on a tab's pane over session's core.
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_drawings::DrawingBand;
use quantick_orderflow::tape_view::TapeEnd;
use quantick_session::pane_stack::{StackPane, TabPane};
use quantick_session::tab::test_support::TestPane;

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
    let flow = pane.core_mut().orderflow.as_mut().unwrap();
    for second in [100, 200] {
        flow.record_trade(&crate::test_support::trade(second, 100));
    }
    for tape_shown in [false, true] {
        for zoom_in in [false, true] {
            let flow = pane.core_mut().orderflow.as_mut().unwrap();
            flow.switch_layer(quantick_layers::OrderflowSwitch::Tape, tape_shown);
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
