//! The arrows of a price axis and the pan of its column. An open axis's border
//! pulled to the wall closes it; a closed one's edge, clicked or pulled off the
//! wall, opens it. A press keeps one meaning: up or down it scales, sideways off
//! an arrow or against it it pans. Nothing here writes the axis: a release
//! answers what to set, through its own setting.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, Token};

use super::PriceView;
use crate::constants::AXIS_LABEL_FONT_PX;
use crate::flow_geometry::FlowRect;
use crate::price_tag::{
    ARROW_ZONE_PX, BORDER_ARROW_ZONE_PX, CLOSED_GUTTER_PX, TAG_PAD_X_PX, border_line,
};

/// The painted arrow cursor, tail to tip.
const ARROW_LENGTH_PX: f32 = 14.0;
/// How far a drag goes before its release moves the axis; half of a gutter
/// narrower than twice this, so the wall is never short of it.
const ARM_PX: f32 = 24.0;

/// A press's travel to scale; [`SIDEWAYS_PX`], to pan or to judge an arrow's way.
const SCALE_PX: f32 = 3.0;
const SIDEWAYS_PX: f32 = 6.0;

/// How far above the pointer the hint stands, clear of the cursor.
const HINT_RISE_PX: f32 = 20.0;

/// Slack for an edge read back off screen coordinates.
const EDGE_SLACK_PX: f32 = 0.5;

/// A press on an axis, still in the hand.
#[derive(Debug, Clone, Copy)]
pub(super) struct AxisDrag {
    press: [f32; 2],
    /// The axis was open at the press.
    open: bool,
    sideways: bool,
    /// Not the arrow's press, or pulled against it: how far it has panned.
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
    /// How much of the gutter's right edge a split's grab takes.
    pub split: f32,
}

/// What a frame of the hand asks of the axis and its look.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AxisDragStep {
    /// The hand's travel is the price scale's.
    pub scales: bool,
    /// The pointer is an arrow, here and pointing this way (-1 left, 1 right):
    /// [`PriceView::axis_drag_preview`] paints it.
    pub arrow: Option<([f32; 2], f32)>,
    /// Where the press went down, and what it now pans the chart by.
    pub pan: Option<([f32; 2], [f32; 2])>,
    /// A release now moves the axis, with the pointer at this height.
    pub armed_at: Option<f32>,
    /// Open or close the axis.
    pub set_open: Option<bool>,
}

impl PriceView {
    /// Where this axis takes the hand from: half its border arrow before an open
    /// gutter; closed, the width its tags and prices stand in inside the plot.
    #[must_use]
    pub fn grab_left(&self, gutter: FlowRect, pane_left: f32) -> f32 {
        let reach = if self.is_axis_open() {
            BORDER_ARROW_ZONE_PX / 2.0
        } else {
            -self.gutter.tag_room() // Minus the tags' width while closed.
        };
        (gutter.left - reach).max(pane_left)
    }

    /// Whether a press that may still move the axis is in the hand.
    #[must_use]
    pub fn is_axis_held(&self) -> bool {
        (self.drag).is_some_and(|drag| !drag.cancelled && drag.panned.is_none())
    }

    /// One frame of `hand` on this axis, whose gutter was drawn at `gutter` in
    /// a pane ending at `wall`. A gutter short of the wall has no arrow.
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
        // A closed axis's arrow stands left of what the split takes.
        let edge = gutter.right - hand.split;
        let closed_arrow = |x: f32| (edge - ARROW_ZONE_PX..=edge).contains(&x);
        let on_arrow = |[x, _]: [f32; 2]| {
            outer
                && if open {
                    (x - gutter.left).abs() <= BORDER_ARROW_ZONE_PX / 2.0
                } else {
                    closed_arrow(x)
                }
        };
        // An open axis's arrow is centred, not tailed, on the hand and the border.
        let centred = if open { ARROW_LENGTH_PX / 2.0 } else { 0.0 };
        // The way the arrow points, and the drag that moves the axis goes.
        let toward = if open { 1.0 } else { -1.0 };
        let free = AxisDragStep {
            // The arrow's first click opened it: a second is no refit.
            scales: !(hand.double_clicked && (hand.at).is_some_and(|[x, _]| closed_arrow(x))),
            arrow: (hand.at)
                .filter(|&at| hand.over && !hand.down && on_arrow(at))
                .map(|[x, y]| ([if open { gutter.left - centred } else { x }, y], toward)),
            ..AxisDragStep::default()
        };
        if let Some(press) = hand.press {
            let arrow = on_arrow(press);
            self.drag = (!hand.taken).then_some(AxisDrag {
                press,
                open,
                sideways: false,
                panned: (!arrow).then_some([0.0; 2]),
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
        let [across, along] = travel.map(f32::abs);
        let leans = across > 2.0 * along;
        let far = across.hypot(along);
        let moved = far >= SCALE_PX;
        // An arrow is judged once: only a clearly vertical pull scales.
        let (scales, keeps) = match drag.panned {
            None => (
                far >= SIDEWAYS_PX && along > 2.0 * across,
                far >= SIDEWAYS_PX,
            ),
            Some(_) => (!leans && moved, leans && across >= SIDEWAYS_PX),
        };
        if !drag.sideways && scales {
            return free; // Dropped: the scale's until the release.
        }
        let pulled = travel[0] * toward;
        if keeps && !drag.sideways && pulled < 0.0 {
            drag.panned.get_or_insert([0.0; 2]);
        }
        drag.sideways |= keeps;
        if let Some(panned) = &mut drag.panned {
            // A still release is a click: its double click is the scale's.
            let mut step = AxisDragStep {
                scales: free.scales && hand.released && !drag.sideways,
                ..AxisDragStep::default()
            };
            if drag.sideways && !hand.released {
                let [x, y] = std::mem::replace(panned, travel);
                step.pan = Some((drag.press, [travel[0] - x, travel[1] - y]));
            }
            self.drag = (!hand.released).then_some(drag);
            return step;
        }
        let arms_at = if open {
            ARM_PX.min(gutter.width() / 2.0)
        } else {
            ARM_PX
        };
        let armed = drag.sideways && pulled >= arms_at;
        if hand.released {
            // A plain click opens; it never closes.
            let click = !open && !drag.sideways && !moved;
            return AxisDragStep {
                set_open: (armed || click).then_some(!open),
                ..AxisDragStep::default()
            };
        }
        self.drag = Some(drag);
        AxisDragStep {
            arrow: Some(([x - centred, y], toward)),
            armed_at: armed.then_some(y),
            ..AxisDragStep::default()
        }
    }

    /// What `step` paints: the arrow cursor and, once armed, what a release would
    /// leave where `gutter` stands (the strip, or the open gutter at its own
    /// width) with the words beside the pointer.
    #[must_use]
    pub fn axis_drag_preview(
        &self,
        step: AxisDragStep,
        gutter: FlowRect,
        measure: &dyn TextMeasure,
    ) -> Vec<ScenePrim> {
        // The border lights while the arrow is out, as the split's line does.
        let lit = step.arrow.filter(|_| self.is_axis_open());
        let lit = lit.map(|_| border_line(gutter, Token::Accent));
        let arrow = step.arrow.map(|(at, toward)| arrow_cursor(at, toward));
        let Some(y) = step.armed_at else {
            return lit.into_iter().chain(arrow).collect();
        };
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
        let mut prims: Vec<_> = lit.into_iter().collect();
        prims.extend([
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
        ]);
        prims.extend(arrow);
        prims
    }
}

/// The one-headed cursor no system has: its tail at `at`, pointing `toward`.
fn arrow_cursor([x, y]: [f32; 2], toward: f32) -> ScenePrim {
    let [length, half, head, shaft] = [ARROW_LENGTH_PX, 5.25, 5.25, 1.5];
    let (tip, neck) = (x + toward * length, x + toward * (length - head));
    // From the tip, which sees every other point: a fan fills it.
    let points = vec![
        [tip, y],
        [neck, y + half],
        [neck, y + shaft],
        [x, y + shaft],
        [x, y - shaft],
        [neck, y - shaft],
        [neck, y - half],
    ];
    let edge = Stroke {
        width: 1.0,
        ink: Ink::from(Token::Canvas),
    };
    ScenePrim::OutlinedPolygon(points, Ink::from(Token::TextPrimary), edge)
}

#[cfg(test)]
#[path = "drag_tests.rs"]
mod drag_tests;
