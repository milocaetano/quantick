//! The sideways drag of a price axis. Pulled to the pane's wall the divider
//! closes the gutter, and a closed one pulled off the wall opens. A press
//! takes one direction and keeps it: up or down it scales the price. Nothing
//! here writes the axis: a release answers what to set, through the axis's own
//! setting.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_chart_interaction::tape_drag::TapeDrag;

use super::PriceView;
use crate::constants::AXIS_LABEL_FONT_PX;
use crate::flow_geometry::FlowRect;
use crate::price_tag::{CLOSED_GUTTER_PX, TAG_PAD_X_PX};

/// How far into an open gutter its divider takes the hand. It never reaches
/// into the plot, where the same press may grab an order.
const DIVIDER_GRIP_PX: f32 = 10.0;

/// How far a drag goes before its release moves the axis; half of a gutter
/// narrower than twice this, so the wall is never short of it.
const ARM_PX: f32 = 24.0;

/// How far a press on the plot beside a closed gutter goes up or down to scale, and
/// how far sideways to pan, which takes over twice the travel up or down.
const PLOT_SCALE_PX: f32 = 3.0;
const PLOT_PAN_PX: f32 = 6.0;

/// How far above the pointer the hint stands, clear of the cursor.
const HINT_RISE_PX: f32 = 20.0;

/// Slack for an edge read back off screen coordinates.
const EDGE_SLACK_PX: f32 = 0.5;

/// A press on the divider or on a closed strip, still in the hand.
#[derive(Debug, Clone, Copy)]
pub(super) struct AxisDrag {
    press: [f32; 2],
    /// The axis was open at the press.
    open: bool,
    direction: TapeDrag,
    sideways: bool,
    /// Pressed on the plot beside a closed gutter: how far it has panned.
    panned: Option<[f32; 2]>,
    /// Esc spent this press: it asks nothing more until the button is up.
    cancelled: bool,
}

/// The pointer on a price axis this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct AxisHand {
    /// Where the primary button went down on the axis, on that frame alone.
    pub press: Option<[f32; 2]>,
    /// An order tag or its cancel took that press.
    pub taken: bool,
    pub at: Option<[f32; 2]>,
    /// The pointer rests on the axis.
    pub over: bool,
    /// The axis still holds the button.
    pub down: bool,
    pub released: bool,
    pub double_clicked: bool,
    pub escape: bool,
}

/// What a frame of the hand asks of the axis and its look.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisDragStep {
    /// The hand's travel is the price scale's.
    pub scales: bool,
    /// The pointer reads as a sideways handle.
    pub sideways: bool,
    /// Where the press went down, and what it now pans the chart by.
    pub pan: Option<([f32; 2], [f32; 2])>,
    /// A release now moves the axis: paint
    /// [`PriceView::axis_drag_preview`] at this height.
    pub armed_at: Option<f32>,
    /// Open or close the axis.
    pub set_open: Option<bool>,
}

impl PriceView {
    /// Whether a press that may still move the axis is in the hand.
    #[must_use]
    pub fn is_axis_held(&self) -> bool {
        (self.drag).is_some_and(|drag| !drag.cancelled && drag.panned.is_none())
    }

    /// One frame of `hand` on this axis, whose gutter was drawn at `gutter` in
    /// a pane ending at `wall`. A gutter short of the wall has no drag.
    pub fn drag_axis(&mut self, hand: AxisHand, gutter: FlowRect, wall: f32) -> AxisDragStep {
        let open = self.is_axis_open();
        if hand.double_clicked && !open {
            self.drag = None;
            return AxisDragStep {
                set_open: Some(true),
                ..AxisDragStep::default()
            };
        }
        let outer = (wall - gutter.right).abs() < EDGE_SLACK_PX;
        // The plot owns its right edge itself: a press there may be an order's.
        let on_divider = |[x, _]: [f32; 2]| {
            let into = x - gutter.left;
            outer && open && into > 0.0 && into <= DIVIDER_GRIP_PX
        };
        let free = AxisDragStep {
            scales: true,
            sideways: hand.over && hand.at.is_some_and(on_divider),
            ..AxisDragStep::default()
        };
        if let Some(press) = hand.press {
            let on_plot = !open && press[0] < gutter.left;
            let ours = !hand.taken && (on_plot || outer && (!open || on_divider(press)));
            self.drag = ours.then_some(AxisDrag {
                press,
                open,
                direction: TapeDrag::default(),
                sideways: false,
                panned: on_plot.then_some([0.0; 2]),
                cancelled: false,
            });
        }
        let Some(mut drag) = self.drag.take() else {
            return free;
        };
        drag.cancelled |= hand.escape;
        if drag.cancelled {
            self.drag = (hand.down && !hand.released).then_some(drag);
            return AxisDragStep::default();
        }
        // A button that came up unseen, or an axis moved by a call meanwhile,
        // leaves nothing to confirm.
        let held = (hand.down || hand.released) && drag.open == open;
        let Some([x, y]) = hand.at.filter(|_| held) else {
            return AxisDragStep::default();
        };
        let travel = [x - drag.press[0], y - drag.press[1]];
        if let Some(panned) = &mut drag.panned {
            let [across, along] = travel.map(f32::abs);
            let leans = across > 2.0 * along;
            if !drag.sideways && (hand.released || !leans && across.hypot(along) >= PLOT_SCALE_PX) {
                return free;
            }
            drag.sideways |= leans && across >= PLOT_PAN_PX;
            let pan = drag.sideways.then(|| {
                let [x, y] = std::mem::replace(panned, travel);
                (drag.press, [travel[0] - x, travel[1] - y])
            });
            self.drag = (!hand.released).then_some(drag);
            return AxisDragStep {
                pan: pan.filter(|_| !hand.released),
                ..AxisDragStep::default()
            };
        }
        if !drag.sideways {
            // One press, so one identity.
            drag.sideways = !hand.released && drag.direction.moves_time(Some(0.0), travel);
            if hand.released || drag.direction.moves_price() {
                return free;
            }
        }
        let (pulled, arms_at) = if open {
            (travel[0], ARM_PX.min(gutter.width() / 2.0))
        } else {
            (-travel[0], ARM_PX)
        };
        let armed = drag.sideways && pulled >= arms_at;
        if hand.released {
            return AxisDragStep {
                set_open: armed.then_some(!open),
                ..AxisDragStep::default()
            };
        }
        self.drag = Some(drag);
        AxisDragStep {
            sideways: drag.sideways || free.sideways,
            armed_at: armed.then_some(y),
            ..AxisDragStep::default()
        }
    }

    /// What a release would leave, over the axis as it stands: the strip where
    /// the open `gutter` is, or the open gutter at its own width off the
    /// strip, and the words for it beside the pointer's height `y`.
    #[must_use]
    pub fn axis_drag_preview(
        &self,
        gutter: FlowRect,
        y: f32,
        measure: &dyn TextMeasure,
    ) -> Vec<ScenePrim> {
        let (edge, words) = if self.is_axis_open() {
            (gutter.right - CLOSED_GUTTER_PX, "Release to close")
        } else {
            // A closed gutter's room is what its tags take inside the plot, below zero.
            let width = -self.gutter.tag_room();
            (gutter.right - width, "Release to open")
        };
        let (ground, accent) = (Ink::from(Token::Canvas), Ink::from(Token::Accent));
        let left = gutter.left.min(edge);
        let [width, height] = measure.measure(words, FontRole::ChartLabel, AXIS_LABEL_FONT_PX);
        let [width, height] = [width + 4.0 * TAG_PAD_X_PX, height + 2.0 * TAG_PAD_X_PX];
        let right = left - 2.0 * TAG_PAD_X_PX;
        let top = (y - HINT_RISE_PX - height / 2.0).max(gutter.top);
        let plate = [right - width, top, right, top + height];
        let border = Stroke {
            width: 1.0,
            ink: accent,
        };
        vec![
            ScenePrim::Rect([left, gutter.top, gutter.right, gutter.bottom], 0.0, ground),
            ScenePrim::Rect([edge, gutter.top, edge + 1.0, gutter.bottom], 0.0, accent),
            ScenePrim::Plate(plate, [3.0; 4], ground, Some(border)),
            ScenePrim::Text(TextRun {
                at: [right - width / 2.0, top + height / 2.0],
                text: words.to_owned(),
                ink: Ink::from(Token::TextPrimary),
                align: Align::Centre,
                font: FontRole::ChartLabel,
                size: AXIS_LABEL_FONT_PX,
            }),
        ]
    }
}

#[cfg(test)]
#[path = "drag_tests.rs"]
mod drag_tests;
