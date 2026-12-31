//! The cockpit's stores: what the chart remembers between launches, as
//! documents.
//!
//! Each module is one cockpit file: a versioned TOML, written via temp sibling
//! and rename; a bad file degrades to defaults and says so. None knows where a
//! file lives: the window resolves every path and hands it in. Shipped
//! defaults (`crates/ui-egui/config/`) and starter scripts (`crates/ui-egui/scripts/`)
//! are embedded at compile time only.

pub mod alerts;
pub mod appearance;
mod atomic_write;
pub mod bubble_asset_store;
pub mod bubble_assets;
pub mod bubble_look;
pub mod bubble_presets;
pub mod bundle;
pub mod bundle_desk;
#[cfg(test)]
mod bundle_desk_tests;
pub mod candle_presets;
pub mod candle_settings;
pub mod chart_footprint;
pub mod chart_layers;
pub mod chart_style;
pub mod config;
pub mod desk_commit;
#[cfg(test)]
mod desk_commit_tests;
mod error;
pub mod footprint_config;
pub mod footprint_presentation;
pub mod footprint_presets;
pub mod home;
pub mod indicator_presets;
pub mod indicator_state;
pub mod launch_env;
pub mod layouts;
pub mod lock_decisions;
pub mod market_settings;
pub mod pane_setting;
pub mod pane_style;
pub mod paths;
pub mod plugin_records;
pub mod plugin_settings;
pub mod plugins;
#[cfg(test)]
mod plugins_tests;
pub mod preset_store;
mod removed_looks;
pub mod save_effects;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod scratch;
pub mod script_alarms;
pub mod script_library;
pub mod store_writer;
pub mod strategy_bank;
pub mod symbol_catalog;
pub mod symbols_file;
pub mod ui_state;
pub mod versioned_store;
#[cfg(test)]
mod versioned_store_tests;
pub mod watched_locks;
pub mod workspace_files;
#[cfg(test)]
mod workspace_files_tests;
pub mod workspaces;

pub use error::StoreError;
pub use quantick_workspace::market_list;

pub mod indicator_picker;

pub mod script_editor;
