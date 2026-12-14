//! Window and popup sizes as egui 0.29 measured them, kept on egui 0.38.
//!
//! 0.29 sized a window's content; 0.38 sizes its outer rect, title bar and
//! frame included, so a literal 0.29 content size grows by that chrome. A
//! popup under a widget is as wide as the widget, frame included. Sizes are
//! `[width, height]` in points.

/// The outer size of a titled window whose content 0.29 sized to `content`:
/// `frame` is the window frame's summed margins on each axis, `title_bar`
/// the title bar's height.
pub fn titled_window(content: [f32; 2], frame: [f32; 2], title_bar: f32) -> [f32; 2] {
    [content[0] + frame[0], content[1] + frame[1] + title_bar]
}

/// A title bar's height: its heading row plus the window's vertical margins.
pub fn title_bar(heading_row: f32, window_margins: f32) -> f32 {
    heading_row + window_margins
}

/// The content width of a popup under a widget `widget` wide, inside a frame
/// whose horizontal margins sum to `frame`.
pub fn popup_under(widget: f32, frame: f32) -> f32 {
    widget - frame
}

/// Whether a root `Ui`'s remaining room of `size` is worth noting as the room
/// the panels leave; a spent root (after the central panel) keeps the last.
pub fn keeps_panel_room(size: [f32; 2]) -> bool {
    size[0] > 0.0 && size[1] > 0.0
}

#[cfg(test)]
#[path = "window_geometry_tests.rs"]
mod window_geometry_tests;
