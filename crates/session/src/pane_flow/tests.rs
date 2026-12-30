//! The order-flow pane's tests, on the test host's threads and the embedded
//! presets; its control doors' smoke tests sit beside those doors in
//! control-handlers.
use super::test_support::{pane, pane_on, print_pane_on};
use quantick_orderflow::LaneView;

mod asset_look_tests;
mod controller_tests;
mod flow_readback_tests;
mod pending_tests;
mod revive_tests;
mod side_memory_tests;
mod sides_tests;
mod split_tests;

#[test]
fn a_divider_drag_resizes_the_lane_and_the_menu_door_switches_its_view() {
    let mut pane = pane();
    let chart = 1_000.0;
    let before = pane.lane_width_px(chart);
    pane.resize_live_lane(-60.0, chart);
    assert!((pane.lane_width_px(chart) - (before + 60.0)).abs() < 0.01);
    assert!(pane.set_lane_view(LaneView::TapeOnly));
    assert_eq!(pane.cached_config().live_lane.view(), LaneView::TapeOnly);
}

/// Only the independent tape runs a clock between prints; an ordinary lane
/// keeps its event-anchored clock and is never handed the host's instant.
#[test]
fn an_ordinary_lane_never_receives_the_new_clock() {
    let mut pane = print_pane_on("BTCUSDT");
    pane.set_live_clock_at(Some(1_000), 10_000);
    assert_eq!(pane.lane_now_ms(), None);
    pane.set_live_clock_at(Some(1_000), 20_000);
    assert_eq!(pane.lane_now_ms(), None);
}

/// A tape-only lane keeps moving on the host's clock with no new print, and
/// a new symbol never carries the previous market's clock.
#[test]
fn a_tape_only_live_frame_keeps_moving_without_new_events_and_resets_on_source_change() {
    let mut pane = pane_on("WINV26");
    pane.switch_layer(quantick_layers::OrderflowSwitch::TapeOnly, true);
    pane.set_live_clock_at(Some(1_000), 10_000);
    assert_eq!(pane.lane_now_ms(), Some(1_000));
    pane.set_live_clock_at(Some(1_000), 10_016);
    assert_eq!(pane.lane_now_ms(), Some(1_016));
    pane.reset_for_symbol("WINV26");
    assert_eq!(pane.lane_now_ms(), None);
}

/// A kept book's age is read against the market's clock, never the tape
/// window's end: it runs on with no print and no book update, beside a tape
/// and beside an ordinary lane alike.
#[test]
fn a_kept_books_age_is_read_against_the_market_clock() {
    for mut pane in [pane_on("WINV26"), print_pane_on("BTCUSDT")] {
        pane.set_live_clock_at(Some(1_000), 10_000);
        pane.set_live_clock_at(Some(1_000), 70_000);
        assert_eq!(pane.kept_flow(None).now_ms, Some(61_000));
    }
}
