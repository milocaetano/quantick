//! Headless workspace document and layout-session policy.

pub mod arrangement;
pub mod arrangement_document;
pub mod book_upkeep;
pub mod bundle;
pub mod canvas;
pub mod canvas_layout;
pub mod context_opening;
pub mod dock;
pub mod drawing_identity;
pub mod drawing_names;
pub mod durable_file;
pub mod indicator_document;
pub mod indicator_mirror;
#[cfg(test)]
mod indicator_mirror_tests;
mod invariant;
pub mod layout_commit;
pub mod layout_document;
pub mod layout_store;
pub mod market_list;
pub mod market_settings;
pub mod market_settings_store;
pub mod orderflow_panel;
pub mod pane_layout;
pub mod pending_write;
#[cfg(test)]
#[path = "lib_tests.rs"]
mod scratch;
pub mod session;
mod unknown_bars;
pub mod workspace_book;
pub mod workspace_colour;
pub mod workspace_commit;
pub mod workspace_document;
pub mod workspace_recipe;
pub mod workspace_sync;
pub mod write_refusal;

pub mod lifetime;
