#![cfg_attr(
    not(any(test, feature = "test-support")),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]
//! The headless chart model: what the chart *is* before anything draws it.
//!
//! [`state::ChartState`] is the chart's side of the one-engine boundary —
//! trades in, bars out, for whichever bar spec the trader picked.
//! None of it names a renderer, so every module is unit-tested without a display.
//! [`work_meter`] is the counting allocator the test budgets here and in `ui-egui` use.
//! Its heat (`footprint_projection/heat.rs`) shades footprint cells by traded
//! volume; the order-flow book heat is `quantick-orderflow`'s `projection/heat_blocks`.

pub mod axis_scene;
pub mod bar_progress;
pub mod candle_casing;
pub mod candle_pixels;
pub mod candle_preview_scene;
pub mod candle_scene;
pub mod connection_state;
mod constants;
pub mod covered_prices;
pub mod day_turn;
pub mod divider_scene;
pub mod flow_band;
pub mod flow_execution;
pub mod flow_geometry;
pub mod flow_scene;
pub mod flow_words;
pub mod footprint_legend;
pub mod footprint_lod;
pub mod footprint_projection;
pub mod footprint_scene;
pub mod footprint_series;
pub mod footprint_style;
pub mod geometry;
pub mod health_summary;
pub mod history_publication;
pub mod indicator_registry;
pub mod indicator_scene;
pub mod indicator_session;
pub mod indicator_style;
pub mod indicator_views;
pub mod live_strip;
pub mod loading;
pub mod loading_scene;
pub mod logo_shatter;
pub mod market_fold;
pub mod orderflow_layers;
pub mod pane_bands;
pub mod pane_header;
pub mod pane_scene;
pub mod pane_split;
pub mod paper_scene;
pub mod price_axis_fit;
mod price_follow;
pub mod price_grid;
pub mod price_tag;
pub mod price_view;
pub mod print_ranges;
pub mod side_label;
pub mod state;
pub mod style;
pub mod tick_membership;
pub mod time_marks;
pub mod toolbar_collapse;
pub mod venue_history;
pub mod viewport;
pub mod widgets;
pub use quantick_engine::work_meter;
pub use quantick_indicators::{InputSpec, InputValue, PlotSpec, Rgba8, SourceId};

#[cfg(test)]
#[path = "tests/live_envelope/mod.rs"]
mod live_envelope_tests;

#[cfg(test)]
#[global_allocator]
static TEST_ALLOCATOR: work_meter::Counting = work_meter::Counting;

pub mod pane_series;
pub mod pane_style;
pub mod pointer_compass;
