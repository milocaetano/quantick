//! Scripted canvas launch hooks: reading one-shot canvas acts and a pinned
//! floating-chart gesture from captured environment variables.
//!
//! Contract: hooks fire once after the canvas has painted, and a pinned
//! floating-chart gesture survives later observations unchanged.
//! Owner: `quantick-shell-runtime`.

use quantick_workspace::canvas::{self, CanvasCommand, CanvasRect, CanvasState};

/// Consume scripted commands once, only after the canvas has drawn.
pub fn canvas_hooks(
    drawn: bool,
    hooked: &mut bool,
    inputs: impl FnOnce() -> (String, String),
) -> (bool, Vec<CanvasCommand>) {
    if !drawn || std::mem::replace(hooked, true) {
        return (false, Vec::new());
    }
    let (add, acts) = inputs();
    (
        add == "1",
        quantick_control_handlers::canvas::hook_acts(&acts),
    )
}

/// A pinned gesture survives later hook observations unchanged.
pub fn hold_from_hook(
    state: &CanvasState,
    value: impl FnOnce() -> String,
    area: CanvasRect,
    pinned: bool,
) -> Option<(canvas::FloatGesture, (f32, f32))> {
    if pinned {
        return None;
    }
    let (held, (x, y)) = canvas::held_by_hook(state, &value())?;
    Some((held, (area.x + x * area.w, area.y + y * area.h)))
}

#[cfg(test)]
#[path = "canvas_hooks_tests.rs"]
mod tests;
