//! The live lane's marks as scenes: the divider the tape opens at, the line
//! market time has walked to, the quiet price path behind the tape's dots and
//! the edge a tape held in the past carries.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::LiveEdge;
use quantick_orderflow::config::painting::{
    LANE_DIVIDER_WIDTH_PX, LANE_MARK_WIDTH_PX, LANE_NOW_DASH_PX, LANE_NOW_GAP_PX, PATH_WIDTH_PX,
    RETAINED_EDGE_LABEL_GAP_PX, RETAINED_EDGE_LABEL_TOP_PX,
};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{PastTape, TapeHorizontalGeometry};
use quantick_orderflow::tape_view::{PAST_TAPE_LABEL, RETAINED_EDGE_LABEL, retained_edge_fraction};

use super::heatmap::{FlowFrame, palette_of};
use super::{ClippedScene, dashed_vertical};
use crate::flow_geometry::{FlowRect, lane_divider_x};

/// Text size of the held-tape and retained-edge labels, in points.
const PAST_TAPE_LABEL_FONT_PX: f32 = 11.0;
/// Where the held-tape label starts inside the lane, in pixels.
const PAST_TAPE_LABEL_INSET: [f32; 2] = [6.0, 4.0];

/// The reserved tape edge, drawn even before any depth, trade or projection
/// arrives; nothing while the lane's marks are off or it has no divider.
#[must_use]
pub fn lane_boundary(
    rect: FlowRect,
    lane_width: f32,
    style: &OrderflowRenderStyle,
) -> Option<ClippedScene> {
    if !style.live_lane.show_marks {
        return None;
    }
    let x = lane_divider_x(rect, lane_width)?;
    let line = Stroke {
        width: LANE_DIVIDER_WIDTH_PX,
        ink: Ink::Token(Token::Border, 1.0),
    };
    Some(ClippedScene {
        clip: rect,
        prims: vec![ScenePrim::Segment(
            [[x, rect.top], [x, rect.bottom]],
            line,
        )],
    })
}

/// The live lane's two marks: the boundary it opens at, and the line market
/// time has walked to inside it.
///
/// Together they are what makes the reserved band readable. The boundary says
/// the forming candle ends here and the present begins; the live-time line says
/// how far into the present the tape has come. Space to the right of that line
/// is time the lane is holding open — not liquidity that disappeared — and
/// without the line an empty band would be indistinguishable from a dead feed.
#[must_use]
pub fn live_lane_marks(frame: FlowFrame<'_>) -> Option<ClippedScene> {
    let style = frame.style.sanitized();
    if !style.live_lane.show_marks {
        return None;
    }
    let layout = frame.layout;
    let rect = layout.chart_rect;
    let mut marks = lane_boundary(rect, layout.lane_width_px, &style).unwrap_or(ClippedScene {
        clip: rect,
        prims: vec![],
    });
    // The divider is layout; only the moving time mark needs a market clock.
    if let Some(now_x) = frame.projection.live_now_x
        && layout.lane_left_x().is_some()
    {
        let x = layout.x(now_x);
        if x.is_finite() && (rect.left..=rect.right).contains(&x) {
            let line = Stroke {
                width: LANE_MARK_WIDTH_PX,
                ink: Ink::Rgba(palette_of(&style).lane_now),
            };
            let dashes = [LANE_NOW_DASH_PX, LANE_NOW_GAP_PX];
            dashed_vertical(&mut marks.prims, x, [rect.top, rect.bottom], dashes, line);
        }
    }
    Some(marks)
}

/// The quiet price path through factual centres, including offscreen
/// vertices, behind the discs. The painter clips each segment; culling
/// vertices would invent a shortcut.
#[must_use]
pub fn tape_path(points: impl Iterator<Item = [f32; 2]>) -> Vec<ScenePrim> {
    let line = Stroke {
        width: PATH_WIDTH_PX,
        ink: Ink::Token(Token::TapePath, 1.0),
    };
    let mut points: Vec<_> = points.collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    points
        .windows(2)
        .map(|pair| ScenePrim::Segment([pair[0], pair[1]], line))
        .collect()
}

/// A held tape says so on its top edge; where the retained tape begins inside
/// its window, a line marks it and the stretch before it is shaded, labelled.
/// `None` for a live tape, or one with no clock yet.
#[must_use]
pub fn past_tape_edge(
    frame: FlowFrame<'_>,
    tape_edge: Option<LiveEdge>,
    past: Option<&PastTape>,
) -> Option<ClippedScene> {
    let (past, edge) = (past?, tape_edge?);
    let lane = frame.layout.lane_rect();
    let color = Ink::Token(Token::TapeLabel, 1.0);
    let label = |at, text: &str, align| {
        ScenePrim::Text(TextRun {
            at,
            text: text.to_owned(),
            ink: color,
            align,
            font: FontRole::ChartLabel,
            size: PAST_TAPE_LABEL_FONT_PX,
        })
    };
    let top_left = [
        lane.left + PAST_TAPE_LABEL_INSET[0],
        lane.top + PAST_TAPE_LABEL_INSET[1],
    ];
    let mut prims = vec![label(top_left, PAST_TAPE_LABEL, Align::TopLeft)];
    let edge_at = retained_edge_fraction(edge.now_ms, edge.window_ms, past.retained_from_ms);
    if let Some(fraction) = edge_at {
        let geometry = TapeHorizontalGeometry::resolve(
            lane.width(),
            lane.height(),
            &frame.style.bubbles,
        );
        let x = lane.left + geometry.x(fraction);
        let shade = Ink::Token(Token::RetainedTapeShade, 1.0);
        prims.push(ScenePrim::Rect(
            [lane.left, lane.top, x, lane.bottom],
            0.0,
            shade,
        ));
        let rule = Stroke {
            width: 1.0,
            ink: color,
        };
        prims.push(ScenePrim::Segment([[x, lane.top], [x, lane.bottom]], rule));
        let at = [
            x - RETAINED_EDGE_LABEL_GAP_PX,
            lane.top + RETAINED_EDGE_LABEL_TOP_PX,
        ];
        prims.push(label(at, RETAINED_EDGE_LABEL, Align::RightTop));
    }
    Some(ClippedScene { clip: lane, prims })
}
