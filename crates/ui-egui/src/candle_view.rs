//! Egui adapter for candle appearance.
//!
//! Direction, opacity and input sanitization stay in [`crate::style`], while
//! pixel geometry stays in [`crate::chart`]. This module only turns those pure
//! descriptions into egui shapes and widgets.

// The appearance window in `style_window`; the bar itself is
// `quantick_chart::candle_scene`.
mod style_window;

pub use style_window::draw_style_contents;
