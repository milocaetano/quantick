//! Requested tape layout does not depend on market data arriving.
use crate::pane::ChartPane;
use crate::scene_painter::{EguiRect as _, flow_rect};
use eframe::egui;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_layers::OrderflowSwitch;
use quantick_session::pane_stack::TabPane;
use quantick_stores::config::FeedCapabilities;

const AREA: egui::Rect = egui::Rect {
    min: egui::pos2(20.0, 30.0),
    max: egui::pos2(1020.0, 630.0),
};

/// A flow pane with its tape switched on and no market data.
fn tape_pane() -> ChartPane {
    let mut pane = ChartPane::flow(1, TICK.of(50), "WINV26".to_owned());
    pane.orderflow
        .as_mut()
        .expect("the flow pane owns its tape")
        .switch_layer(OrderflowSwitch::Tape, true);
    pane
}

/// The frame publishes the split the chart crate resolves, book and clock
/// missing: the tape asked for stands before a print arrives.
#[test]
fn the_requested_tape_boundary_survives_missing_book_and_clock() {
    let mut pane = tape_pane();
    let capabilities = FeedCapabilities::none();
    assert!(
        pane.lay_out(AREA, capabilities).is_none(),
        "no bars, no frame"
    );
    let chart = pane
        .frame
        .chart_rect
        .expect("the lane publishes its chart")
        .egui();
    assert!(pane.lay_out_lane(chart).is_none(), "no book, no live lane");
    let strip_top = pane.frame.time_strip.expect("the time strip").egui().top();
    let lane = &pane.orderflow.as_ref().unwrap().cached_config().live_lane;
    let strip_px = pane.live_strip_width(capabilities);
    let split = quantick_chart::pane_split::resolve(
        flow_rect(chart),
        strip_top,
        Some(lane),
        (strip_px, pane.frame.price_gutter.unwrap().egui().width()),
    );
    assert!(
        split.lane_divider_x.is_some(),
        "the tape asked for has a divider"
    );
    assert_eq!(pane.frame.lane_divider_x, split.lane_divider_x);
    assert_eq!(pane.frame.candles_right, split.candles_right);
}

/// A resized lane splits the time strip at its new divider in the frame that
/// resized it, not one frame late.
#[test]
fn a_lane_resize_splits_the_time_strip_in_the_same_frame() {
    let mut pane = tape_pane();
    let capabilities = FeedCapabilities::none();
    pane.lay_out(AREA, capabilities);
    let before = pane.frame.lane_divider_x;
    let chart = pane
        .frame
        .chart_rect
        .expect("the lane publishes its chart")
        .egui();
    let flow = pane.orderflow.as_mut().unwrap();
    flow.resize_live_lane(-20.0, chart.width());
    pane.lay_out(AREA, capabilities);
    let divider = pane.frame.lane_divider_x.expect("the tape keeps a divider");
    assert_ne!(Some(divider), before, "the resize moved the divider");
    let lane_strip = pane
        .frame
        .lane_time_strip
        .expect("the tape's time strip")
        .egui();
    assert_eq!(lane_strip.left(), divider);
    assert_eq!(
        pane.frame.time_strip.map(|strip| strip.right),
        Some(divider)
    );
}

/// A pane too short for its chrome clamps the side row under the band; the
/// divider's grab band reaches up through that row as carved and never into the
/// band above it. Without a carved row it stays on the chart.
#[test]
fn the_divider_grab_stops_at_the_carved_side_row() {
    let mut pane = tape_pane();
    for height in [40.0, 60.0, 600.0] {
        let body = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(1000.0, height));
        let areas = quantick_chart::pane_bands::split_flow_pane(flow_rect(body), 1.0);
        let (chart, side_row, band) =
            (areas.chart.egui(), areas.side_row.egui(), areas.band.egui());
        pane.frame.area = Some(crate::scene_painter::pixel_rect(chart));
        pane.frame.side_row = None;
        pane.split_panes(chart, chart.bottom(), (0.0, 0.0));
        let handle =
            crate::pane::lane_rail::lane_handle(&pane, chart, &egui::Context::default()).unwrap();
        assert_eq!(handle.top(), chart.top(), "{height}: no row, no reach");
        pane.frame.side_row = Some(crate::scene_painter::pixel_rect(side_row));
        let handle =
            crate::pane::lane_rail::lane_handle(&pane, chart, &egui::Context::default()).unwrap();
        assert_eq!(handle.top(), side_row.top(), "{height}");
        assert!(handle.top() >= band.bottom(), "{height}: into the band");
    }
}
