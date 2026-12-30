//! A click on a mark something else put on the chart. It gets only the click no
//! order wants (`Desk::holds_press`), and a drag from a mark stays the chart's.

use super::geometry::{Bounds, CLICK_TRAVEL_PX, Point};
use super::gesture::ChartFrame;

#[derive(Debug, Clone, PartialEq)]
pub struct MarkTarget {
    pub rect: Bounds,
    pub screen: String,
    pub press: String,
}

/// The marks as painted, and the hand on them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    /// Each pane's targets, by the plot they were painted on.
    shown: Vec<(Bounds, Vec<MarkTarget>)>,
    /// The mark the button went down on: the pane's plot, the mark and where.
    held: Option<(Bounds, MarkTarget, Point)>,
    pub clicked: Vec<MarkTarget>,
    /// The pane whose pointer is over what a click changes.
    pub hand: Option<Bounds>,
    /// A mark took a click in the last frame heard: the axis leaves it be.
    pub took: bool,
}

impl Marks {
    pub fn show(&mut self, plot: Bounds, targets: Vec<MarkTarget>) {
        // By its corner, so a resized pane leaves nothing behind.
        self.shown.retain(|(pane, _)| pane.min != plot.min);
        self.shown.push((plot, targets));
    }

    pub fn drop_hand(&mut self) {
        (self.held, self.hand, self.took) = (None, None, false);
    }

    /// One frame on a pane, `free` of orders. Whether a mark took a click.
    pub(super) fn hear(&mut self, frame: &ChartFrame, free: bool) -> bool {
        let plot = frame.aim_area;
        let free = free && !frame.click.lost && !frame.click.covered;
        let under = frame.pointer.filter(|_| free).and_then(|at| {
            let (_, targets) = self.shown.iter().find(|(pane, _)| *pane == plot)?;
            let target = targets.iter().rev().find(|t| t.rect.contains(at))?;
            Some((plot, target.clone(), at))
        });
        if under.is_some() || self.hand == Some(plot) {
            self.hand = under.as_ref().map(|_| plot);
        }
        let other = self.held.as_ref().is_some_and(|held| held.0 != plot);
        if frame.primary_pressed && (under.is_some() || !other) {
            self.held = under;
        }
        self.took = false;
        let from = match &self.held {
            Some((pane, _, from)) if *pane == plot => *from,
            _ => return false,
        };
        // A hand that strayed is a drag, and stays one though it comes back.
        let near = frame
            .pointer
            .is_some_and(|at| at.distance(from) <= CLICK_TRAVEL_PX);
        if !free || !near {
            self.held = None;
        } else if frame.primary_released {
            self.clicked
                .extend(self.held.take().map(|(_, target, _)| target));
            self.took = true;
        }
        self.took
    }
}

#[cfg(test)]
#[path = "mark_press_tests.rs"]
mod tests;
