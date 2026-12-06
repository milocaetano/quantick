//! When the armed pencil's own settings bar is open: the context bar with no
//! selection of its own to show (nothing selected, or an object the armed
//! pencil clears the bar of), editing the colour and width the next stroke
//! opens with.
//!
//! Every arm opens it. A press on the chart closes it — a click, or the press
//! that starts a stroke — except the press that took away a selection whose
//! own bar was showing: that one hands the bar over to the pencil's, and the
//! next press closes it. Only a press hands over: a selection lost to Delete,
//! undo or Esc does not reopen it. A right-click on the chart opens it again
//! where it landed. Putting the pencil down closes it.
//!
//! An edit made on it is held until the gesture making it settles, so a
//! dragged slider writes the preset bank once, at its end. A bar that closes
//! or a pencil put down before then still owes that write: the held edit
//! moves to [`PencilBar::closed_on`], asked once by the host's next ask.

use quantick_drawings::arming::Tool;
use quantick_drawings::{DrawingStyle, DrawingTool, Px};

/// What one frame tells the pencil bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PencilStep {
    pub armed: Tool,
    /// The pane the bar is drawn on this frame.
    pub pane: u64,
    /// A selection shows its own bar this frame.
    pub selection_bar: bool,
    /// Start time of a press on the chart's canvas, not on the bar.
    pub chart_press: Option<f64>,
    /// Where a right-click on the chart landed this frame.
    pub right_click: Option<Px>,
}

/// A look edited on the pencil's bar for `tool`, over its preset look `over`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HeldEdit {
    pub tool: DrawingTool,
    pub over: DrawingStyle,
    pub look: DrawingStyle,
}

/// The pencil bar's state, kept across frames.
#[derive(Debug, Default)]
pub(super) struct PencilBar {
    /// The pencil in hand last frame; another tool, or none, is a new arm.
    armed: Option<Tool>,
    open: bool,
    /// The pane last stepped: an anchor never moves to another pane.
    pane: Option<u64>,
    /// Where a right-click asked for the bar; `None` opens it in the corner.
    pub anchor: Option<Px>,
    /// Start time of the last press read, so a held press is read once.
    last_press: Option<f64>,
    /// A selection showed its own bar last frame.
    selection_bar: bool,
    /// The look edited on the bar, held until its gesture settles.
    pub edit: Option<HeldEdit>,
    /// An edit held when the bar closed or the pencil went down: owed to the
    /// preset bank once, so the next stroke opens with it.
    pub closed_on: Option<HeldEdit>,
}

impl PencilBar {
    /// Step one frame, answering whether the bar is open.
    pub fn step(&mut self, step: PencilStep) -> bool {
        if step.armed.pencil_bar().is_none() {
            *self = Self {
                closed_on: self.owed(),
                ..Self::default()
            };
            return false;
        }
        if self.armed != Some(step.armed) {
            *self = Self {
                armed: Some(step.armed),
                open: true,
                closed_on: self.owed(),
                ..Self::default()
            };
        }
        if self.pane != Some(step.pane) {
            self.pane = Some(step.pane);
            self.anchor = None;
        }
        if let Some(started) = step.chart_press
            && self.last_press != Some(started)
        {
            self.last_press = Some(started);
            self.open = self.selection_bar && !step.selection_bar;
        }
        self.selection_bar = step.selection_bar;
        if let Some(at) = step.right_click {
            self.open = true;
            self.anchor = Some(at);
        }
        if !self.open {
            self.anchor = None;
            self.closed_on = self.owed();
        }
        self.open
    }

    /// The edit still owed to the preset bank: the one held, else one a
    /// closing already moved aside.
    fn owed(&mut self) -> Option<HeldEdit> {
        self.edit.take().or(self.closed_on.take())
    }
}
