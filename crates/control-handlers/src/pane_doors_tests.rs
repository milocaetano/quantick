//! Smoke tests for each control door on a tab's pane over session's core.
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_drawings::DrawingBand;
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
