//! The window's side of chart drawings.
//!
//! The drawings themselves — the mark model, every tool, the scenes they
//! paint and the hit tests they answer — are headless, in
//! `quantick_drawings`. This module is their address in the window and the
//! egui half they need: the colour crossing (`style`), the screen
//! coordinates in egui's types (`geometry`), the tools' inspector tabs
//! (`tool_tabs`, `fib`), and the context and action bars. The preset
//! file is `quantick_drawings::presets`. Callers name the headless items
//! from `quantick_drawings` directly.

pub mod action_bar;
pub mod context_bar;

pub(crate) mod fib;
mod geometry;
mod style;
pub(crate) mod text;
mod text_properties;
mod tool_tabs;

#[cfg(test)]
mod headless_pin_tests;

pub(crate) use geometry::{egui_rect, pos, px, px_rect};
pub use style::{StyleColor32, shortcut_key};
pub(crate) use style::{painted_color, text_backing, to_color32};
pub use tool_tabs::draw_extra_tab;

/// One drawn mark, holding the registry tool that paints it.
pub type Drawing = quantick_drawings::Drawing<quantick_drawings::DrawingTool>;
/// The marks of one pane and their undo history.
pub type Drawings = quantick_drawings::Drawings<quantick_drawings::DrawingTool>;
