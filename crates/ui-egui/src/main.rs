//! quantick-app — desktop chart rendering alternative bars from live trades.
//!
//! A consumer of `quantick-engine`, never the other way around. On startup it
//! reads the feed/asset configuration (see [`config`]), recovers the factual
//! recent trades available from that source, then streams live trades on top,
//! forming bars in real time. The feed and symbol can be switched live from the
//! chart. Frame time and feed lag are surfaced on screen and in structured logs.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![cfg_attr(not(test), deny(clippy::panic))]

#[cfg(test)]
#[path = "../../engine/tests/support/seventh_bar.rs"]
mod bar_extension_fixture;

mod add_widget;
mod app;
// The headless chart model, under its old module names.
use quantick_chart::geometry as chart;
#[cfg(test)]
use quantick_chart::work_meter;
use quantick_chart::{indicator_style, live_strip, price_view, state, style, viewport};
mod audio;
mod bands;
mod bubble_presets;
mod candle_view;
mod canvas_layout;
mod chart_layers;
mod config;
mod control;
mod deal_recording;
mod deal_recording_ui;
mod dock;
mod drawings;
mod feed_notice;
mod floating_panes;
mod footprint_config;
mod footprint_panel;
mod frvp;
mod harness;
mod hooks;
mod indicator_guide;
mod indicator_legend;
mod indicator_panel;
mod indicator_worker;
mod indicators;
mod launch;
mod layout_strip;
mod layouts;
mod live_envelope;
mod loading;
mod metrics;
mod operability;
mod orderflow_panel;
mod orderflow_view;
mod orderflow_worker;
mod pane;
use surfaces::{pane_header, toolrail};
#[cfg(test)]
mod eframe_features_tests;
mod menus;
mod pane_menu;
mod panel_chrome;
#[cfg(test)]
#[path = "panel_test_support_tests.rs"]
mod panel_test_support;
mod paper_account;
mod paper_calendar;
mod paper_chrome;
mod paper_home;
mod paper_hud;
mod paper_report;
mod paper_state;
mod paper_trading;
mod plot_area;
mod popup;
mod replay_get_data;
mod replay_home;
mod replay_view;
mod risk_sizing;
mod scene_painter;
#[cfg(test)]
#[path = "main_tests.rs"]
mod scratch;
mod statusbar;
mod store_home;
mod strategy_anchors;
mod strategy_desk;
#[cfg(any(feature = "scenario-harness", test))]
mod stress_input;
mod surfaces;
mod tab;
mod tab_link;
mod tabstrip;
mod theme;
mod time_header;
mod timezone;
mod toolbar;
mod ui_state;
mod widget_surfaces;
mod widgets;
mod worker_progress;
mod workspace_bundle;
mod workspace_picker;
mod workspace_store;

/// Everything before a window exists lives in [`launch::boot`].
fn main() -> eframe::Result {
    launch::boot::run()
}

// The test binary counts heap work per thread (`work_meter`); production
// builds keep the system allocator.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: work_meter::Counting = work_meter::Counting;
