//! The shell's runtime: what the window needs that is not painting.
//!
//! `ui-egui` keeps egui painting, widgets and input. What it calls into here
//! is the rest of the shell layer's work: spawning the indicator and book
//! workers on the feed host's threads, playing sounds, reading the wall
//! clock, opening the OS file dialogs, resolving where the trader's journal
//! and replay folder live, holding the operator's per-run folders, and the
//! strategy-describe provider's HTTP worker.
//!
//! It is a library the shell calls. It may start workers behind channels,
//! but it never owns the drain or order-routing loop; the window drains,
//! once per frame. A test build's scratch location is injected by the
//! caller, never compiled in here, so no release build can point the
//! trader's files at scratch.

pub mod alerts_host;
pub mod arrangement_adapter;
pub mod audio;
pub mod canvas_hooks;
pub mod chart_settings;
pub mod control_hosting;
pub mod deal_recording;
#[cfg(any(feature = "harness", test))]
pub mod demo_staging;
#[cfg(any(feature = "harness", test))]
pub mod drawing_demo;
pub mod drawing_presets;
pub mod frame_upkeep;
pub mod hand_calls;
pub mod health;
mod hidden_tabs;
pub mod indicator_ops;
pub mod indicator_worker;
mod latest_read;
#[cfg(any(feature = "harness", test))]
pub mod launch_ops;
pub mod layer_wiring;
pub mod layout_adapter;
pub mod lock_window;
mod market_search;
pub mod metrics;
pub mod operator_home;
pub mod orderflow_worker;
pub mod paper_account;
pub mod paper_home;
pub mod paper_report;
pub mod plugin_panel;
mod plugin_secrets;
pub mod replay_desk;
pub mod replay_home;
pub mod replay_source;
pub mod scripts;
pub mod startup_failure;
pub mod status_model;
pub mod store_home;
pub mod strategy_anchors;
pub mod strategy_describe;
pub mod strategy_desk;
pub mod tab_chips;
#[cfg(any(feature = "harness", test))]
pub mod tab_hooks;
pub mod threads;
pub mod window_capture;
pub mod workspace_bundle;
pub mod workspace_owners;
pub mod workspace_picker;
mod workspace_restore;
pub mod workspace_runtime;
pub mod workspace_store;

#[cfg(test)]
#[path = "lib_tests.rs"]
mod scratch;

// The test binary counts heap work per thread (`work_meter`); production
// builds keep the system allocator.
#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: quantick_engine::work_meter::Counting =
    quantick_engine::work_meter::Counting;
