//! Where a settings window first opens, and window and popup sizes as egui
//! 0.29 measured them, kept on egui 0.38.
//!
//! ## Settings placement
//!
//! One rule, named once, for every settings-style window the app puts on
//! screen: indicator settings, chart settings, exit strategies, the market
//! picker, agent access and the performance report. They open **centred** in
//! the room the panels leave, and stay draggable.
//!
//! The previous rule sent them to the bottom-left corner so they would not
//! cover the chart. In use that read as a window appearing somewhere
//! unrelated to the click, far from where the eye was, and the trader asked
//! for the centre instead (2026-11-08). A settings window is a short,
//! deliberate visit, not a live overlay; the centre is where a dialog is
//! looked for. A trader who wants it elsewhere drags it once and it reopens
//! there.
//!
//! The window is centred from its drawn size while that settles, then held by
//! its top-left corner like any window. Pivoting on its centre instead would make
//! it grow up and down at once whenever its content changes height — a tab
//! switch would move the tab strip out from under the pointer. egui's first
//! frame of a window is an invisible sizing pass, so the centred spot is the
//! first one seen.
//!
//! Drawing settings are the exception and keep their own rule: they open
//! beside the drawing they configure
//! ([`quantick_chart_interaction::panel_placement`]).
//!
//! Measured from the room the panels leave rather than from the window, so
//! the toolbar and the status bar — both panels — are excluded by
//! construction, and no caller has to know how tall either is.
//!
//! ## Sizes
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

/// How many frames a settings window is re-centred for while its size
/// settles after it first appears.
pub const SETTLE_FRAMES: u8 = 4;

/// How far, in points, a window's corner may drift from where it was put
/// before it counts as moved by a hand.
const MOVED: f32 = 0.5;

/// A settings window's centring: frames of settling left, and where it was
/// last put. Re-centred while its size settles, left alone the moment a hand
/// has moved it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Centring {
    left: u8,
    placed: [f32; 2],
}

impl Centring {
    /// A window first drawn with its top-left corner at `at`.
    pub fn new(at: [f32; 2]) -> Self {
        Self {
            left: SETTLE_FRAMES,
            placed: at,
        }
    }

    /// One frame of a window drawn at `min`, `size` big, in room centred on
    /// `centre`: the top-left corner to put it at, or `None` once it has
    /// settled or a hand has moved it.
    pub fn frame(&mut self, min: [f32; 2], size: [f32; 2], centre: [f32; 2]) -> Option<[f32; 2]> {
        let moved = (min[0] - self.placed[0]).hypot(min[1] - self.placed[1]) > MOVED;
        if self.left == 0 || moved {
            self.left = 0;
            return None;
        }
        let at = [centre[0] - size[0] / 2.0, centre[1] - size[1] / 2.0];
        *self = Self {
            left: self.left - 1,
            placed: at,
        };
        Some(at)
    }
}

#[cfg(test)]
#[path = "window_geometry_tests.rs"]
mod window_geometry_tests;
