//! quantick-app — desktop chart rendering alternative bars from live trades.
//!
//! A consumer of `quantick-engine`, never the other way around. On startup it
//! reads the feed/asset configuration (see [`quantick_stores::config`]),
//! recovers the factual recent trades available from that source, then
//! streams live trades on top, forming bars in real time. The feed and symbol
//! can be switched live from the chart. Frame time and feed lag are surfaced
//! on screen and in structured logs.

// A release build opens no console window; debug, test and harness builds do.
#![cfg_attr(
    all(windows, not(any(debug_assertions, feature = "harness", test))),
    windows_subsystem = "windows"
)]

#[cfg(test)]
#[path = "../../engine/tests/support/seventh_bar.rs"]
mod bar_extension_fixture;

mod add_widget;
mod app;
mod boot;
// The headless chart model, under its old module names.
use quantick_chart::geometry as chart;
#[cfg(test)]
use quantick_chart::work_meter;
use quantick_chart::{indicator_style, live_strip, price_view, state, style, viewport};
mod bands;
mod candle_style_window;
mod canvas_layout;
mod chart_layers;
mod control;
mod deal_recording_ui;
mod dock;
mod drawings;
mod feed_notice;
mod floating_panes;
mod flow_help;
mod footprint_panel;
mod harness;
mod hooks;
#[cfg(test)]
#[path = "indicator_event_fixture_tests.rs"]
mod indicator_event_fixture;
mod indicator_guide;
mod indicator_legend;
mod indicator_panel;
mod indicators;
mod launch;
mod layout_strip;
mod loading;
mod lock_strip;
mod operability;
mod orderflow_panel;
mod orderflow_view;
mod pane;
use surfaces::{pane_header, toolrail};
#[cfg(test)]
mod eframe_features_tests;
#[cfg(test)]
#[path = "event_test_support_tests.rs"]
mod event_test_support;
mod menus;
#[cfg(test)]
#[path = "paint_test_support_tests.rs"]
mod paint_test_support;
mod pane_menu;
mod panel_chrome;
#[cfg(test)]
#[path = "panel_test_support_tests.rs"]
mod panel_test_support;
mod paper_account;
mod paper_calendar;
mod paper_chrome;
mod paper_hud;
mod paper_report;
mod paper_state;
mod paper_trading;
mod plot_area;
mod popup;
mod question_keys;
mod replay_get_data;
mod replay_view;
mod risk_sizing;
mod scene_painter;
#[cfg(test)]
#[path = "main_tests.rs"]
mod scratch;
mod shell;
mod statusbar;
mod store_home;
use quantick_shell_runtime::strategy_anchors;
mod strategy_desk;
#[cfg(any(feature = "harness", test))]
mod stress_input;
mod surfaces;
mod tabstrip;
mod theme;
mod time_header;
mod toolbar;
mod widget_surfaces;
mod widgets;

/// Everything before a window exists lives in [`launch::boot`].
fn main() -> eframe::Result {
    boot::run()
}

// The test binary counts heap work per thread (`work_meter`); production
// builds keep the system allocator.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: work_meter::Counting = work_meter::Counting;
