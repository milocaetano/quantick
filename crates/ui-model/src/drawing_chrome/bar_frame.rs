//! One frame of the drawing context bar: the raw input the host read
//! ([`BarFrame`]), what the chart says about the selection ([`BarScene`]),
//! and [`BarState::step_frame`], which steps selection, press ownership,
//! dismissal and suppression in that order and answers whether the bar is
//! shown ([`BarShow`]). The host reads its toolkit into the first two and
//! keeps placement and paint.
//!
//! Which gestures hide the bar is decided here, once — not at each of the
//! call sites that could move the world. A *click* never suppresses: it is
//! how the trader reaches the bar. Only a decided drag does, and only when it
//! began outside the bar, so dragging the grip does not hide what is being
//! dragged. Deliberately absent: the market moving. A drawing carried along
//! by the auto-scroll carries the bar with it — suppressing that would blink
//! the bar all session on a live tape.
//!
//! With nothing selected the armed pencil's own bar is the target
//! ([`super::bar_pencil`]); it hides through the same cover and suppression.

use super::bar_dismissal::{BarTarget, Press, PressOn};
use super::bar_pencil::PencilStep;
use super::bar_state::{BarState, Popover};
use quantick_drawings::arming::Tool;
use quantick_drawings::{DrawingTool, Px, PxRect};

/// The toolkit layer a press landed on, as far as the bar cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PressLayer {
    /// The chart's own background layer.
    Background,
    /// The layer the bar's popover was last laid out under.
    Popover,
    /// The "Create alert" action below the bar: part of the bar for a press.
    AlertAction,
    /// Any other layer, or none.
    #[default]
    Other,
}

/// The raw input that decides whether the bar stands down this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarFrame {
    pub now_ms: u64,
    /// A press has turned into a decided drag.
    pub dragging: bool,
    /// Where and when the current press began — or a press released in the
    /// same frame, which leaves the toolkit's press origin empty.
    pub press: Option<(Px, f64)>,
    /// The layer that press landed on.
    pub press_layer: PressLayer,
    /// A wheel scroll or pinch this frame.
    pub zoomed: bool,
    pub screen: PxRect,
    /// The window has OS focus.
    pub focused: bool,
    /// Where a right-click (a secondary press released unmoved) landed on
    /// the chart's background layer this frame.
    pub secondary_click: Option<Px>,
}

/// The selected object, as the bar sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarSelection {
    /// Its index on the pane.
    pub index: usize,
    pub tool: DrawingTool,
    pub target: BarTarget,
}

/// What the chart says about the selection this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarScene {
    pub selection: Option<BarSelection>,
    /// What the chart's Pointer gesture picked for the press (`Some(None)`:
    /// empty canvas; `None`: a press it never saw) — see [`PressOn::classify`].
    pub press_pick: Option<Option<usize>>,
    pub chart_area: Option<PxRect>,
    /// The selected object's painted bounds.
    pub selected_bounds: Option<PxRect>,
    pub armed: Tool,
    /// The drawing manager or a surface over the chart owns the pointer.
    pub covered: bool,
    /// The pane the bar is drawn on.
    pub pane: u64,
}

/// Why the bar is not drawn this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarHidden {
    /// Nothing selected, and the armed pencil's own bar is not open.
    NoSelection,
    /// A press elsewhere or a lost focus, until the object is pressed again
    /// or another is selected.
    Dismissed,
    /// An armed tool means the trader is drawing, not editing: the opaque
    /// bar would eat the click that places the next object
    /// ([`Tool::clears_context_bar`]).
    ArmedTool,
    /// The manager (or an open Alerts surface) owns the pointer until it
    /// closes; the bar keeps its parked position.
    Covered,
    /// Suppressed means suppressed: the bar cannot measure a world the
    /// gesture that suppressed it is still moving.
    Suppressed,
}

/// What one [`BarState::step_frame`] answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarShow {
    /// The selection moved this frame.
    pub selection_changed: bool,
    /// `None`: draw the bar — the selection's, or the armed pencil's own.
    pub hidden: Option<BarHidden>,
    /// The bar is the armed pencil's own
    /// ([`quantick_drawings::arming::Tool::pencil_bar`]), standing in for a
    /// selection that has none to show.
    pub pencil: bool,
}

impl BarState {
    /// Step the bar with one frame and answer whether it is shown.
    ///
    /// The order is the contract: press ownership is decided once per press,
    /// before the dismissal drops the rect it reads; suppression is stepped
    /// even while dismissed, so a reopened bar sees settled state.
    pub fn step_frame(&mut self, frame: &BarFrame, scene: &BarScene) -> BarShow {
        let selection_changed =
            self.note_selection(scene.selection.map(|selection| selection.index));
        let on_popover =
            frame.press_layer == PressLayer::Popover && self.popover() != Popover::None;
        let on_bar = self.owns_press(frame.press, on_popover)
            || frame.press_layer == PressLayer::AlertAction;
        self.step_frame_dismissal(frame, scene, on_bar);
        let on_chart = |at: Px| scene.chart_area.is_some_and(|chart| chart.contains(at));
        let selection = scene.selection;
        let cleared =
            selection.is_some_and(|selected| scene.armed.clears_context_bar(selected.tool));
        let pencil_open = self.step_pencil(PencilStep {
            armed: scene.armed,
            pane: scene.pane,
            selection_bar: selection.is_some() && !cleared,
            chart_press: (frame.press)
                .filter(|(origin, _)| {
                    !on_bar && frame.press_layer == PressLayer::Background && on_chart(*origin)
                })
                .map(|(_, started)| started),
            right_click: frame.secondary_click.filter(|at| on_chart(*at)),
        });
        // The pencil's own bar stands in for a selection with none to show.
        let pencil = pencil_open && (selection.is_none() || cleared);
        let show = |hidden| BarShow {
            selection_changed,
            hidden,
            pencil,
        };
        if selection.is_none() && !pencil_open {
            return show(Some(BarHidden::NoSelection));
        }
        let suppressed = self.step_frame_suppression(frame, on_bar);
        let hidden = if self.dismissed() && !pencil {
            Some(BarHidden::Dismissed)
        } else if cleared && !pencil {
            Some(BarHidden::ArmedTool)
        } else if scene.covered {
            Some(BarHidden::Covered)
        } else if suppressed {
            Some(BarHidden::Suppressed)
        } else {
            None
        };
        show(hidden)
    }

    /// Step the dismissal with this frame's press and focus.
    fn step_frame_dismissal(&mut self, frame: &BarFrame, scene: &BarScene, on_bar: bool) {
        let selection = scene.selection;
        let press = frame
            .press
            .zip(selection)
            .map(|((origin, started), selected)| {
                let in_bounds = frame.press_layer == PressLayer::Background
                    && scene.chart_area.is_some_and(|chart| chart.contains(origin))
                    && scene
                        .selected_bounds
                        .is_some_and(|bounds| bounds.contains(origin));
                Press {
                    started,
                    on: PressOn::classify(on_bar, scene.press_pick, selected.index, in_bounds),
                }
            });
        self.step_dismissal(
            selection.map(|selected| selected.target),
            frame.focused,
            press,
        );
    }

    /// Step the suppression with this frame's input, answering whether the
    /// bar is suppressed now.
    ///
    /// `on_bar` is [`BarState::owns_press`], decided once per press, not
    /// against this frame's rect — a grip drag moves the bar, and the moved
    /// rect would leave the origin behind and suppress the very gesture
    /// moving it.
    fn step_frame_suppression(&mut self, frame: &BarFrame, on_bar: bool) -> bool {
        if frame.dragging && !on_bar {
            self.suppress_gesture();
        } else if !frame.dragging {
            self.release_gesture();
        }
        if frame.zoomed {
            self.suppress_transient(frame.now_ms);
        }
        self.note_screen(frame.screen, frame.now_ms);
        self.suppressed(frame.now_ms)
    }
}

#[cfg(test)]
#[path = "bar_frame_tests.rs"]
mod tests;
