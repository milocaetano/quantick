//! The live lane's marks as scenes: the divider the tape opens at, the line
//! market time has walked to, the quiet price path behind the tape's dots,
//! the edge a tape held in the past carries and the feed gaps it crosses.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::LiveEdge;
use quantick_orderflow::config::painting::{
    LANE_DIVIDER_WIDTH_PX, LANE_MARK_WIDTH_PX, LANE_NOW_DASH_PX, LANE_NOW_GAP_PX, PATH_WIDTH_PX,
    RETAINED_EDGE_LABEL_GAP_PX, RETAINED_EDGE_LABEL_TOP_PX,
};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::projection::{PastTape, TapeHorizontalGeometry};
use quantick_orderflow::tape_view::{
    AVERAGED_BOOK_LABEL, PAST_TAPE_LABEL, RETAINED_EDGE_LABEL, merged_book_label,
    retained_edge_fraction,
};

use super::context::RenderContext;
use super::heatmap::{FlowFrame, GAP_DASH_PX, palette_of};
use super::{dashed_vertical, layer};
use crate::flow_geometry::{FlowRect, lane_divider_x};
use crate::indicator_scene::SceneLayer;

/// Text size of the held-tape and retained-edge labels, in points.
const PAST_TAPE_LABEL_FONT_PX: f32 = 11.0;
/// Where the held-tape label starts inside the lane, in pixels.
const PAST_TAPE_LABEL_INSET: [f32; 2] = [6.0, 4.0];
/// What a feed gap on the tape says: the venue sent nothing there, so the
/// empty stretch is missing data, not a quiet market.
pub const FEED_GAP_LABEL: &str = "Feed gap · no trades received";
/// The narrowest feed gap that carries its words; a narrower one keeps its lines.
const FEED_GAP_CAPTION_MIN_PX: f32 = 72.0;
/// How far below the lane's top a feed gap's caption sits, clear of the
/// depth caption and the held-tape label.
const FEED_GAP_CAPTION_TOP_PX: f32 = 22.0;

/// The reserved tape edge, drawn even before any depth, trade or projection
/// arrives; nothing while the lane's marks are off or it has no divider.
#[must_use]
pub fn lane_boundary(
    rect: FlowRect,
    lane_width: f32,
    style: &OrderflowRenderStyle,
) -> Option<SceneLayer> {
    if !style.live_lane.show_marks {
        return None;
    }
    let x = lane_divider_x(rect, lane_width)?;
    let line = Stroke {
        width: LANE_DIVIDER_WIDTH_PX,
        ink: Ink::Token(Token::FlowDivider, 1.0),
    };
    let prims = vec![ScenePrim::Segment([[x, rect.top], [x, rect.bottom]], line)];
    Some(layer(rect, prims))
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
pub fn live_lane_marks(frame: FlowFrame<'_>) -> Option<SceneLayer> {
    let style = frame.style.sanitized();
    if !style.live_lane.show_marks {
        return None;
    }
    let layout = frame.layout;
    let rect = layout.chart_rect;
    let mut marks =
        lane_boundary(rect, layout.lane_width_px, &style).unwrap_or(layer(rect, vec![]));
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
/// vertices would invent a shortcut. No segment crosses a feed gap (`gaps`,
/// as [`feed_gap_spans`] gives them): joining across one would draw prices
/// nobody traded.
#[must_use]
pub fn tape_path(points: impl Iterator<Item = [f32; 2]>, gaps: &[(f32, f32)]) -> Vec<ScenePrim> {
    let line = Stroke {
        width: PATH_WIDTH_PX,
        ink: Ink::Token(Token::TapePath, 1.0),
    };
    let mut points: Vec<_> = points.collect();
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    points
        .windows(2)
        .filter(|pair| {
            !gaps.iter().any(|&(left, right)| {
                let centre = (left + right) / 2.0;
                pair[0][0] <= centre && pair[1][0] >= centre
            })
        })
        .map(|pair| ScenePrim::Segment([pair[0], pair[1]], line))
        .collect()
}

/// The lane's `[left, right]` pixels of each feed gap inside the tape's
/// window, on the clock the dots are placed on; empty with no tape clock.
#[must_use]
pub fn feed_gap_spans(context: &RenderContext<'_>) -> Vec<(f32, f32)> {
    let Some((edge, _)) = context.tape_time else {
        return vec![];
    };
    let lane = context.layout.lane_rect();
    let geometry =
        TapeHorizontalGeometry::resolve(lane.width(), lane.height(), &context.style.bubbles);
    let start = edge.now_ms.saturating_sub(edge.window_ms);
    let x = |time_ms: i64| {
        let fraction = (time_ms - start) as f64 / edge.window_ms.max(1) as f64;
        lane.left + geometry.x(fraction.clamp(0.0, 1.0))
    };
    context
        .feed_gaps
        .iter()
        .filter(|&&(from, to)| from < to && to > start && from < edge.now_ms)
        .map(|&(from, to)| (x(from), x(to)))
        .collect()
}

/// Each feed gap the tape's window crosses: dashed where the silence began
/// and ended, captioned where it is wide enough, so an empty stretch reads
/// as data the venue never sent. `None` while the tape draws no prints.
#[must_use]
pub fn feed_gap_marks(context: &RenderContext<'_>) -> Option<SceneLayer> {
    let spans = feed_gap_spans(context);
    if spans.is_empty() || !context.style.lane_aggression_layer {
        return None;
    }
    let lane = context.layout.lane_rect();
    let line = Stroke {
        width: 1.0,
        ink: Ink::Token(Token::GapLine, 1.0),
    };
    let mut prims = vec![];
    for (left, right) in spans {
        for x in [left, right] {
            dashed_vertical(&mut prims, x, [lane.top, lane.bottom], GAP_DASH_PX, line);
        }
        if right - left >= FEED_GAP_CAPTION_MIN_PX {
            prims.push(ScenePrim::Text(TextRun {
                at: [(left + right) / 2.0, lane.top + FEED_GAP_CAPTION_TOP_PX],
                text: FEED_GAP_LABEL.to_owned(),
                ink: Ink::Token(Token::GapLabel, 1.0),
                align: Align::TopCentre,
                font: FontRole::ChartLabel,
                size: PAST_TAPE_LABEL_FONT_PX,
            }));
        }
    }
    Some(layer(lane, prims))
}

fn tape_label(at: [f32; 2], text: &str, align: Align) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text: text.to_owned(),
        ink: Ink::Token(Token::TapeLabel, 1.0),
        align,
        font: FontRole::ChartLabel,
        size: PAST_TAPE_LABEL_FONT_PX,
    })
}

/// `text` in the lane's top left corner.
fn corner_label(lane: FlowRect, text: &str) -> ScenePrim {
    let [x, y] = PAST_TAPE_LABEL_INSET;
    tape_label([lane.left + x, lane.top + y], text, Align::TopLeft)
}

/// What a tape says of a book it merged in time, while it draws it.
fn merged_book(style: &OrderflowRenderStyle, column_ms: Option<i64>) -> Option<String> {
    (column_ms.filter(|_| style.lane_depth_layer)).map(merged_book_label)
}

/// A live tape whose book is averaged over time, or merged in it, says so on
/// its top edge. `None` when it draws no such band.
#[must_use]
pub fn averaged_book_label(frame: FlowFrame<'_>) -> Option<SceneLayer> {
    let (style, lane) = (frame.style, frame.layout.lane_rect());
    let averages = style.lane_depth_layer && style.live_lane.depth_time_averaging;
    (averages && (frame.projection.cells.iter()).any(|cell| cell.time_averaged))
        .then(|| AVERAGED_BOOK_LABEL.to_owned())
        .or_else(|| merged_book(style, frame.projection.heat_column_ms))
        .map(|text| layer(lane, vec![corner_label(lane, &text)]))
}

/// A held tape says so on its top edge; where the retained tape begins inside
/// its window, a line marks it and the stretch before it is shaded, labelled.
/// Where the retained tape begins and what its book was merged in are
/// `past`'s own, never the frame's. A tape with no `tape_edge`, as without
/// volume dots, says only what its book was merged in.
#[must_use]
pub fn past_tape_edge(
    frame: FlowFrame<'_>,
    tape_edge: Option<LiveEdge>,
    past: Option<&PastTape>,
) -> Option<SceneLayer> {
    let retained_from_ms = past.and_then(|past| past.retained_from_ms);
    let lane = frame.layout.lane_rect();
    let color = Ink::Token(Token::TapeLabel, 1.0);
    let merged = merged_book(frame.style, past.and_then(|past| past.heat.column_ms));
    let Some(edge) = tape_edge else {
        return merged.map(|text| layer(lane, vec![corner_label(lane, &text)]));
    };
    let merged = merged.map_or_else(String::new, |text| format!(" · {text}"));
    let mut prims = vec![corner_label(lane, &format!("{PAST_TAPE_LABEL}{merged}"))];
    let edge_at = retained_edge_fraction(edge.now_ms, edge.window_ms, retained_from_ms);
    if let Some(fraction) = edge_at {
        let geometry =
            TapeHorizontalGeometry::resolve(lane.width(), lane.height(), &frame.style.bubbles);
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
        prims.push(tape_label(at, RETAINED_EDGE_LABEL, Align::TopRight));
    }
    Some(layer(lane, prims))
}
