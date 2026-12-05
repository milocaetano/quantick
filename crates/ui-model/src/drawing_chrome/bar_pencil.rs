//! When the armed pencil's own settings bar is open: the context bar with
//! nothing selected, editing the colour and width the next stroke opens with.
//!
//! Every arm opens it. A press on the chart closes it — a click, or the press
//! that starts a stroke — except the press that took a finished stroke's
//! selection away: that one hands the stroke's bar over to the pencil's, and
//! the next press closes it. A right-click on the chart opens it again where
//! it landed. Putting the pencil down closes it.

use quantick_drawings::Px;
use quantick_drawings::arming::Tool;

/// What one frame tells the pencil bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PencilStep {
    pub armed: Tool,
    /// The selection went away this frame.
    pub deselected: bool,
    /// Start time of a press on the chart's canvas, not on the bar.
    pub chart_press: Option<f64>,
    /// Where a right-click on the chart landed this frame.
    pub right_click: Option<Px>,
}

/// The pencil bar's state, kept across frames.
#[derive(Debug, Default)]
pub(super) struct PencilBar {
    /// The pencil in hand last frame; another tool, or none, is a new arm.
    armed: Option<Tool>,
    open: bool,
    /// Where a right-click asked for the bar; `None` opens it in the corner.
    pub anchor: Option<Px>,
    /// Start time of the last press read, so a held press is read once.
    last_press: Option<f64>,
}

impl PencilBar {
    /// Step one frame, answering whether the bar is open.
    pub fn step(&mut self, step: PencilStep) -> bool {
        if step.armed.pencil_bar().is_none() {
            *self = Self::default();
            return false;
        }
        if self.armed != Some(step.armed) {
            *self = Self {
                armed: Some(step.armed),
                open: true,
                ..Self::default()
            };
        }
        if let Some(started) = step.chart_press
            && self.last_press != Some(started)
        {
            self.last_press = Some(started);
            self.open = false;
        }
        if step.deselected {
            self.open = true;
        }
        if let Some(at) = step.right_click {
            self.open = true;
            self.anchor = Some(at);
        }
        self.open
    }
}
