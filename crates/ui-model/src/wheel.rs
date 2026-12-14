//! The wheel travel of one pass in points, before any smoothing: what egui
//! 0.29 published as `raw_scroll_delta` and 0.38 dropped.
//!
//! Every wheel step counts, whatever its phase or source (macOS tags wheel,
//! trackpad and momentum), as 0.29 summed them all.

/// The unit a wheel step's delta is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WheelUnit {
    Point,
    /// One line of text, [`LINE_POINTS`] tall.
    Line,
    /// One page: the height of the viewport's content.
    Page,
}

/// One wheel event's travel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelStep {
    pub unit: WheelUnit,
    /// `[x, y]` in `unit`s.
    pub delta: [f32; 2],
    /// Shift held: the travel turns horizontal.
    pub shift: bool,
}

/// egui's default height of a wheel line step.
pub const LINE_POINTS: f32 = 40.0;

/// The summed travel of `steps` as `[x, y]` points, with a page `page_height`
/// points tall.
pub fn travel(steps: impl IntoIterator<Item = WheelStep>, page_height: f32) -> [f32; 2] {
    steps.into_iter().fold([0.0, 0.0], |[x, y], step| {
        let scale = match step.unit {
            WheelUnit::Point => 1.0,
            WheelUnit::Line => LINE_POINTS,
            WheelUnit::Page => page_height,
        };
        let [dx, dy] = step.delta.map(|delta| delta * scale);
        if step.shift {
            [x + dx + dy, y]
        } else {
            [x + dx, y + dy]
        }
    })
}

#[cfg(test)]
#[path = "wheel_tests.rs"]
mod wheel_tests;
