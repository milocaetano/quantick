//! What a pane tells the paper desk about the pointer before the desk
//! arbitrates the primary button: whether the pointer sits on chrome, whether
//! a drawing handle may claim the press, and which wheel axis carries the
//! ruler's travel. The pane measures the geometry; the desk decides the rest.

/// The pointer facts a pane measured this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanePointer {
    /// Over floating chrome: a flyout or panel above the canvas.
    pub over_floating: bool,
    /// On the pane's own chrome: an indicator pane's header, chevron or
    /// divider, or a layer capsule.
    pub on_pane_chrome: bool,
    /// Within the lane divider's grip or a folded side's rail.
    pub on_lane_handle: bool,
    /// The pointer tool is the armed tool.
    pub pointer_tool: bool,
    pub shift: bool,
    pub command: bool,
    pub alt: bool,
}

impl PanePointer {
    /// Whether the pointer sits on chrome, modifier or not: those pixels
    /// already mean something to a press, so the desk starts no paper press
    /// and shows no paper cursor there.
    #[must_use]
    pub fn on_chrome(self) -> bool {
        self.over_floating || self.on_pane_chrome || self.on_lane_handle
    }

    /// Whether the pane should ask if a drawing handle lies under the
    /// pointer, which then claims the press from the paper aim.
    ///
    /// The aim claims the whole plot, so it yields to a handle; only a
    /// handle, never a body, since a body may be huge (a fixed-range profile
    /// claims its whole strip) and moves with no modifier. The pick runs only
    /// with a modifier down, the bounded pick the pointer tool performs.
    #[must_use]
    pub fn handle_may_claim(self) -> bool {
        self.pointer_tool && !self.on_chrome() && (self.shift || self.command || self.alt)
    }
}

/// The wheel travel the paper ruler reads from a raw scroll delta.
///
/// Windows turns a vertical wheel into horizontal scroll while a modifier is
/// held, so the travel arrives on `x` for exactly the gesture the ruler is
/// made of; reading only `y` left the ruler blind whenever the key was held.
#[must_use]
pub fn wheel_travel(x: f32, y: f32) -> f32 {
    if y.abs() > f32::EPSILON { y } else { x }
}

#[cfg(test)]
#[path = "paper_press_tests.rs"]
mod paper_press_tests;
