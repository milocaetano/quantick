//! Classify a Tape drag once from its initial direction; vertical wobble stays live.

use crate::constants::DRAG_JUDGED_AFTER_PX;

/// Per-canvas gesture state; the caller stores it beside its input surface.
#[derive(Clone, Copy, Debug, Default)]
pub struct TapeDrag {
    judged: Option<(u64, bool)>,
}
impl TapeDrag {
    /// Supplied press identity and displacement from that press, in screen pixels.
    /// Only a drag that sets off sideways may move Tape time; Y remains independent.
    pub fn moves_time(&mut self, pressed_at: Option<f64>, travel: [f32; 2]) -> bool {
        let Some(press) = pressed_at.map(f64::to_bits) else {
            return false;
        };
        if let Some((judged, sideways)) = self.judged
            && judged == press
        {
            return sideways;
        }
        let [x, y] = travel;
        if x.hypot(y) < DRAG_JUDGED_AFTER_PX {
            return false;
        }
        let sideways = x.abs() > y.abs();
        self.judged = Some((press, sideways));
        sideways
    }
}

#[cfg(test)]
#[path = "tape_drag_tests.rs"]
mod tape_drag_tests;
