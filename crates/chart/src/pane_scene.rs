//! Chart pane chrome and structural marks as paint lists: day-turn rules,
//! canvas background plates, drawing-band hover hint, empty-view notice,
//! jump-to-live chip, side-header row fill, and the open flow lane divider.

use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_orderflow::LaneView;

use crate::day_turn::{self, DayTurn};
use crate::flow_band::{DIVIDER_WIDTH_PX, GRIP_DOT_PX, grip_dots, side_headers};
use crate::flow_geometry::FlowRect;
use crate::viewport::Viewport;

/// Font size, in points, of the "nothing in view" line drawn where the candles
/// would be. Matches the "connecting…" line: same voice, same weight.
pub const EMPTY_VIEW_FONT_SIZE: f32 = 16.0;

/// How strongly the flow divider's trace shows through the indicator panes.
const FAINT_TRACE: f32 = 0.5;

/// Full-height vertical rules across the candles where each display day turns.
#[must_use]
pub fn day_rule_prims(
    turns: &[DayTurn],
    viewport: &Viewport,
    history: FlowRect,
    total: usize,
    candle_width: f32,
) -> Vec<ScenePrim> {
    let stroke = Stroke {
        width: 1.0,
        ink: Ink::from(Token::DayRule),
    };
    let span = (history.left, history.right);
    day_turn::turn_xs(turns, viewport, span, total, candle_width)
        .into_iter()
        .map(|(x, _)| ScenePrim::Segment([[x, history.top], [x, history.bottom]], stroke))
        .collect()
}

/// The pane's background plates behind every layer: the outer area, the lit
/// flow plot island when light mode splits them, and the dark flow time strip.
#[must_use]
pub fn canvas_background_prims(
    area: FlowRect,
    gutter_and_strip: Option<(FlowRect, FlowRect)>,
    canvas_background: PremultipliedRgba,
    has_orderflow: bool,
    has_layout: bool,
    axes_dark: bool,
) -> Vec<ScenePrim> {
    let light_flow = has_orderflow && !axes_dark;
    let mut prims = Vec::with_capacity(2);
    let background = if light_flow {
        Ink::from(Token::ChartCanvas)
    } else {
        Ink::Rgba(canvas_background)
    };
    prims.push(ScenePrim::Rect(
        [area.left, area.top, area.right, area.bottom],
        0.0,
        background,
    ));
    if let Some((gutter, strip)) = gutter_and_strip {
        if light_flow {
            prims.push(ScenePrim::Rect(
                [area.left, area.top, gutter.left, strip.top],
                0.0,
                Ink::Rgba(canvas_background),
            ));
        }
        if has_orderflow && has_layout && !light_flow {
            prims.push(ScenePrim::Rect(
                [area.left, strip.top, area.right, area.bottom],
                0.0,
                Ink::from(Token::FlowSurface),
            ));
        }
    }
    prims
}

/// Accent hairline along the top edge of the band the next anchor will land in.
#[must_use]
pub fn band_hint_prim(left: f32, right: f32, top: f32) -> ScenePrim {
    let y = top + 0.5;
    ScenePrim::Segment(
        [[left, y], [right, y]],
        Stroke {
            width: 1.0,
            ink: Ink::from(Token::Accent),
        },
    )
}

/// The empty-view notice centred in the candles' pane when panned off the data.
#[must_use]
pub fn empty_view_prim(history: FlowRect) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at: [
            f32::midpoint(history.left, history.right),
            f32::midpoint(history.top, history.bottom),
        ],
        text: "no bars in view — double-click to return to the live edge".to_owned(),
        ink: Ink::from(Token::TextMuted),
        align: Align::Centre,
        font: FontRole::ChartLabel,
        size: EMPTY_VIEW_FONT_SIZE,
    })
}

/// The jump-to-live chip: solid accent plate with centred dark ink label.
#[must_use]
pub fn live_chip_prims(rect: FlowRect) -> [ScenePrim; 2] {
    [
        ScenePrim::Rect(
            [rect.left, rect.top, rect.right, rect.bottom],
            3.0,
            Ink::from(Token::Accent),
        ),
        ScenePrim::Text(TextRun {
            at: [
                f32::midpoint(rect.left, rect.right),
                f32::midpoint(rect.top, rect.bottom),
            ],
            text: "» live".to_owned(),
            ink: Ink::from(Token::ChipInk),
            align: Align::Centre,
            font: FontRole::ChartLabel,
            size: 11.0,
        }),
    ]
}

/// The side-header row's canvas fill behind its controls.
#[must_use]
pub fn side_row_fill_prim(row: FlowRect) -> ScenePrim {
    ScenePrim::Rect(
        [row.left, row.top, row.right, row.bottom],
        0.0,
        Ink::from(Token::Canvas),
    )
}

/// The bar between two open sides of a flow pane, from their headers to the
/// chart's bottom, with its three grip dots and its faint trace through any
/// indicator panes below (`trace_bottom`).
#[must_use]
pub fn flow_divider_prims(
    shown: Option<LaneView>,
    area_x: (f32, f32),
    lane_divider_x: Option<f32>,
    top: f32,
    chart_bottom: f32,
    trace_bottom: Option<f32>,
) -> Vec<ScenePrim> {
    let headers = side_headers(shown, area_x.0, area_x.1, lane_divider_x);
    let [_, Some((_, x, _))] = headers else {
        return Vec::new();
    };
    let mut prims = Vec::with_capacity(5);
    let half = DIVIDER_WIDTH_PX / 2.0;
    prims.push(ScenePrim::Rect(
        [x - half, top, x + half, chart_bottom],
        0.0,
        Ink::from(Token::FlowDivider),
    ));
    let dot = GRIP_DOT_PX / 2.0;
    for y in grip_dots(top, chart_bottom) {
        prims.push(ScenePrim::Rect(
            [x - dot, y, x + dot, y + GRIP_DOT_PX],
            0.0,
            Ink::from(Token::TextPrimary),
        ));
    }
    if let Some(bottom) = trace_bottom {
        prims.push(ScenePrim::Segment(
            [[x, chart_bottom], [x, bottom]],
            Stroke {
                width: 1.0,
                ink: Ink::Token(Token::FlowDivider, FAINT_TRACE),
            },
        ));
    }
    prims
}

#[cfg(test)]
#[path = "pane_scene/golden_tests.rs"]
mod golden_tests;
