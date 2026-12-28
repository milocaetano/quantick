//! Keeps a press meant for the chart, or a double click on BUY, off the strip's
//! buttons.
//!
//! Contract: a press counts only when it begins on buttons that have stood where
//! they are for [`STILL_FOR`] and that the pointer was off at least once since.
//! Buttons that move, or were gone for a moment, start again. Told the time.

/// How long the buttons stand still before they take a press, in seconds.
pub const STILL_FOR: f64 = 0.8;
/// Not painted for so long, they are new again.
const GONE_AFTER: f64 = 0.5;

/// What the buttons went through. See the module docs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PressGuard {
    id: String,
    at: [f32; 2],
    since: f64,
    seen: f64,
    /// The pointer was off them.
    left: bool,
    /// The press under way began too soon.
    early: bool,
}

impl PressGuard {
    /// The buttons of the question `id` are painted at `at` in the second `now`.
    /// `over`, the pointer is on them; `down`, its button is. Whether a click that
    /// ends now counts.
    pub fn admits(&mut self, id: &str, at: [f32; 2], now: f64, over: bool, down: bool) -> bool {
        let moved = (0..2).any(|axis| (self.at[axis] - at[axis]).abs() > 1.0);
        if self.id != id || moved || now - self.seen > GONE_AFTER {
            *self = Self {
                id: id.to_owned(),
                at,
                since: now,
                early: down,
                ..Self::default()
            };
        }
        self.seen = now;
        self.left |= !over;
        let ready = self.left && now - self.since >= STILL_FOR;
        self.early |= down && !ready;
        let admits = ready && !self.early;
        self.early &= down;
        admits
    }
}

#[cfg(test)]
#[path = "press_guard_tests.rs"]
mod tests;
