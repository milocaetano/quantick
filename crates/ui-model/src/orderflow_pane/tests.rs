//! The order-flow pane's tests, on the test host's threads and the embedded
//! presets: smoke tests for each trait door here, the controller's below.
use super::OrderflowPane;
use crate::pane_menu_apply::PaneMenuFlow;
use quantick_backpressure::progress::WorkerProgress;
use quantick_backpressure::worker::test_threads::TestThreads;
use quantick_control_handlers::bubble_pane::{AssetSave, BubbleLook};
use quantick_control_handlers::orderflow::OrderflowEngine;
use quantick_orderflow::book_worker::BookWorker;
use quantick_orderflow::{ConfigDoor, LaneView};
use quantick_stores::bubble_presets::{PresetSource, embedded};

/// A pane for `symbol` on a started book worker, wearing the embedded presets.
fn pane_on(symbol: &str) -> OrderflowPane<TestThreads> {
    let worker = BookWorker::start::<TestThreads>(symbol, WorkerProgress::on::<TestThreads>());
    OrderflowPane::new(symbol, worker, (embedded(), PresetSource::Embedded, None))
}

fn pane() -> OrderflowPane<TestThreads> {
    pane_on("BTCUSDT")
}

mod asset_look_tests;
mod controller_tests;
mod pending_tests;

#[test]
fn the_config_doors_read_and_write_the_one_config() {
    let mut pane = pane();
    let shown = !ConfigDoor::config(&pane).show_legend;
    assert!(ConfigDoor::edit_config(&mut pane, &mut |config| {
        config.show_legend = shown;
    }));
    assert_eq!(ConfigDoor::config(&pane).show_legend, shown);
    assert_eq!(OrderflowEngine::config(&pane), ConfigDoor::config(&pane));
    assert!(
        !ConfigDoor::edit_config(&mut pane, &mut |config| config.show_legend = shown),
        "a write that changes nothing commits nothing"
    );
    assert!(
        OrderflowEngine::book(&pane).1.is_none(),
        "no ladder before capture: an honest absence"
    );
}

#[test]
fn a_preset_is_worn_through_the_bubble_door_and_an_unknown_one_is_refused() {
    let mut pane = pane();
    let theme = quantick_appearance::ResolvedTheme::bundled_dark().orderflow;
    let name = "Binance BTC perpetual spheres";
    BubbleLook::wear_preset(&mut pane, name, true, &theme).expect("a stored preset is worn");
    assert_eq!(pane.look.look_name(), name);
    assert!(BubbleLook::wear_preset(&mut pane, "no such look", true, &theme).is_err());
    assert_eq!(AssetSave::asset_key(&pane), None, "no tab bound an asset");
}

#[test]
fn a_divider_drag_resizes_the_lane_and_the_menu_door_switches_its_view() {
    let mut pane = pane();
    let chart = 1_000.0;
    let before = pane.lane_width_px(chart);
    pane.resize_live_lane(-60.0, chart);
    assert!((pane.lane_width_px(chart) - (before + 60.0)).abs() < 0.01);
    assert!(PaneMenuFlow::set_lane_view(&mut pane, LaneView::TapeOnly));
    assert_eq!(pane.cached_config().live_lane.view(), LaneView::TapeOnly);
}

/// Only the independent tape runs a clock between prints; an ordinary lane
/// keeps its event-anchored clock and is never handed the host's instant.
#[test]
fn an_ordinary_lane_never_receives_the_new_clock() {
    let mut pane = pane();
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
