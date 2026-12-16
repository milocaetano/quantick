//! A tab's panes read their layers: what the strip, the menu and the tape's
//! band ask before they draw.

use quantick_chart::style::ChartStyle;
use quantick_layers::ChartLayer;
use quantick_orderflow::{ConfigDoor, LaneView};
use quantick_sources::config::FeedCapabilities;

use crate::pane_stack::TabPane;
use crate::tab::test_support::{TestPane, tab};

/// A band nothing can fill never takes width from the candles.
///
/// The strip draws resting depth and the aggressions landing into it. A
/// source with neither fills none of it, and the shipped default is what
/// made that reachable — the layer opened off until now, so the missing
/// capability gate never showed. Permanently narrowing the candles for a
/// blank rect is the one way this branch could make a chart worse.
#[test]
fn a_source_that_fills_neither_half_gets_no_live_strip() {
    let mut tab = tab();
    _ = tab.flow_pane.layers.set(ChartLayer::LiveStrip, true);
    let pane = &tab.flow_pane;
    assert!(
        pane.layers.requested(ChartLayer::LiveStrip),
        "the strip is switched on, which is what makes the gate matter"
    );
    assert_eq!(
        pane.live_strip_width(FeedCapabilities::none()),
        0.0,
        "no book and no traded volume: the band would draw nothing"
    );
    assert!(
        pane.layer_blocked(ChartLayer::LiveStrip, FeedCapabilities::none())
            .is_some(),
        "and the menu says why instead of offering a switch that does nothing"
    );
}

/// Wiring only: a time pane hands the layer policy `flow_pane = false`.
#[test]
fn the_time_pane_offers_the_flow_layers_as_drawn_elsewhere() {
    let time = TestPane::time(99, 60_000);
    assert_eq!(
        time.layer_blocked(ChartLayer::Heatmap, FeedCapabilities::none()),
        Some(quantick_layers::blocks::WRONG_PANE)
    );
}

/// The tape's view: candles only takes the band away, beside brings it back.
#[test]
fn the_tape_view_takes_the_band_away_and_gives_it_back() {
    const WIDTH: f32 = 1_000.0;
    let mut tab = tab();
    let style = ChartStyle::default();
    let on = |tab: &crate::tab::test_support::TestTab| {
        tab.flow_pane.layer_visible(ChartLayer::TapeChart, &style)
    };
    assert!(on(&tab), "the tape opens on");

    let tape = tab.tape_mut();
    assert!(tape.set_lane_view(LaneView::CandlesOnly));
    assert_eq!(
        tape.lane_width_px(WIDTH),
        0.0,
        "no band is reserved: the candles have the whole canvas"
    );
    assert!(!on(&tab), "the switch agrees");

    let tape = tab.tape_mut();
    assert!(tape.set_lane_view(LaneView::Beside));
    assert!(tape.lane_width_px(WIDTH) > 0.0);
    assert!(on(&tab));
}

#[test]
fn the_strip_and_the_lane_marks_each_keep_the_projection_alive() {
    let mut pane = TestPane::flow(
        1,
        quantick_chart::state::BarSpec::Tick(50),
        "TESTUSDT".to_owned(),
    );
    _ = pane.layers.set(ChartLayer::LiveStrip, false);
    pane.orderflow
        .as_mut()
        .expect("a flow pane has a tape")
        .edit_config(&mut |config| config.live_lane.show_marks = false);
    assert!(!pane.layer_read().projection_demand(), "nobody is asking");

    _ = pane.layers.set(ChartLayer::LiveStrip, true);
    assert!(
        pane.layer_read().projection_demand(),
        "the strip alone asks"
    );

    _ = pane.layers.set(ChartLayer::LiveStrip, false);
    pane.orderflow
        .as_mut()
        .expect("a flow pane has a tape")
        .edit_config(&mut |config| config.live_lane.show_marks = true);
    assert!(
        pane.layer_read().projection_demand(),
        "the lane's marks alone ask"
    );
}
