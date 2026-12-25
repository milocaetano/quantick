//! One pane indicator in its own band: the frame, its y-axis in the gutter
//! beside it, a zero line, its plots over the candles, and the heading with the
//! last value.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, Token};

use super::plots::view_plots;
use super::{PlotWindow, PlotX, SceneLayer};
use crate::constants::{AXIS_LABEL_FONT_PX, AXIS_LABEL_GAP_PX};
use crate::flow_geometry::FlowRect;
use crate::geometry::{PriceScale, axis_labels};
use crate::indicator_views::{IndicatorView, format_value, last_value};
use crate::price_tag::{RULER_TICK_PX, is_closed};

/// Pane label font size, in pixels.
const PANE_LABEL_FONT_PX: f32 = 11.0;
/// Opacity of the hairline that separates a pane from what sits above it.
const PANE_FRAME_ALPHA: f32 = 0.4;
/// Opacity of the zero line that anchors a flow pane.
const ZERO_LINE_ALPHA: f32 = 0.3;
/// Stroke width of the pane frame and zero line, in pixels.
const PANE_RULE_WIDTH_PX: f32 = 1.0;
/// Inset of a pane's corner labels from its own edges, in pixels.
const PANE_LABEL_INSET_PX: [f32; 2] = [6.0, 3.0];
/// Inset of a pane's above/below markers from its own edges, in pixels.
///
/// A pane has no candles, so markers that would anchor to a bar's extreme
/// anchor to the pane's edges instead.
const PANE_MARKER_INSET_PX: f32 = super::plots::MARKER_GAP_PX * 2.0;
/// A tick label is dropped when it would be drawn within this many pixels of
/// the pane's own edge: the frame hairline and the pane's title/headline live
/// there, and a number crossing either reads as a smudge rather than a value.
const AXIS_LABEL_EDGE_MARGIN_PX: f32 = 7.0;

/// Where one pane paints, and in what colours.
pub struct PaneFrame<'a> {
    /// The pane's plot area: the candles' x-range. The strip under the tape
    /// is no part of it and stays empty.
    pub rect: FlowRect,
    /// `true` when the band is too short to draw this pane legibly: the name
    /// and the live value are still written, the curve is dropped.
    pub collapsed: bool,
    /// The gutter band beside `rect`, where this pane's value labels go.
    pub gutter: FlowRect,
    /// The x-range of the tape right above the strip beside `rect`, which
    /// closes the tape's bottom edge; `None` where no tape ends.
    pub tape: Option<[f32; 2]>,
    /// The canvas colour behind the pane.
    pub background: PremultipliedRgba,
    /// Gridline and axis-rule colour, shared with the price axis.
    pub grid: PremultipliedRgba,
    /// The disclosure glyph that opens a collapsed pane or closes an open one.
    pub chevron: &'a str,
}

fn muted(alpha: f32) -> Ink {
    Ink::Token(Token::TextMuted, alpha)
}

fn rule(ink: Ink) -> Stroke {
    Stroke {
        width: PANE_RULE_WIDTH_PX,
        ink,
    }
}

/// A horizontal gridline across `pane` at `y`.
fn across(pane: FlowRect, y: f32, stroke: Stroke) -> ScenePrim {
    ScenePrim::Segment([[pane.left, y], [pane.right, y]], stroke)
}

fn text(at: [f32; 2], text: String, align: Align, font: FontRole) -> TextRun {
    TextRun {
        at,
        text,
        ink: muted(1.0),
        align,
        font,
        size: PANE_LABEL_FONT_PX,
    }
}

/// One pane indicator in its own rect: subtle frame, its plots on `range`,
/// its own y-axis in the gutter, a zero line when zero is in range, and the
/// label with its last value, as layers painted in order.
///
/// `range` is the `(lo, hi)` the pane draws with, and `None` means the
/// indicator has computed nothing visible yet.
#[must_use]
pub fn pane_scene(
    frame: &PaneFrame<'_>,
    view: &IndicatorView,
    x: &PlotX<'_>,
    range: Option<(f64, f64)>,
    window: PlotWindow,
    measure: &dyn TextMeasure,
) -> Vec<SceneLayer> {
    let pane = frame.rect;
    let mut layers = vec![SceneLayer {
        clip: None,
        axes: false,
        prims: vec![
            ScenePrim::Rect(
                [pane.left, pane.top, pane.right, pane.bottom],
                0.0,
                Ink::Rgba(frame.background),
            ),
            across(pane, pane.top, rule(muted(PANE_FRAME_ALPHA))),
            // The rule that closes the pane's right edge is drawn whatever the
            // pane has to say: the gutter is one column down the whole chart,
            // and a gap in it at a warming-up pane reads as a broken axis.
            ScenePrim::Segment(
                [
                    [frame.gutter.left, pane.top],
                    [frame.gutter.left, pane.bottom],
                ],
                rule(Ink::Rgba(frame.grid)),
            ),
        ],
    }];
    if let Some([left, right]) = frame.tape {
        let edge = FlowRect {
            left,
            right,
            ..pane
        };
        let closing = across(edge, pane.top, rule(muted(PANE_FRAME_ALPHA)));
        layers[0].prims.push(closing);
    }
    let clipped = |prims| SceneLayer {
        clip: Some(pane),
        axes: false,
        prims,
    };
    if frame.collapsed {
        layers.push(clipped(heading(frame, view, measure)));
        return layers;
    }
    let Some((lo, hi)) = range else {
        let warming = format!("{} \u{2014} warming up", view.label());
        let centre = [
            (pane.left + pane.right) / 2.0,
            (pane.top + pane.bottom) / 2.0,
        ];
        let run = text(centre, warming, Align::Centre, FontRole::ChartLabel);
        layers.push(clipped(vec![ScenePrim::Text(run)]));
        return layers;
    };
    let scale = PriceScale::from_range(lo, hi, pane.top, pane.bottom);
    let (grid, labels) = axis(frame, &scale);
    layers.push(clipped(grid));
    layers.push(SceneLayer {
        clip: None,
        axes: true,
        prims: labels,
    });
    let mut prims = Vec::new();
    // A zero line anchors flow panes (cvd, delta) visually.
    if lo < 0.0 && hi > 0.0 {
        prims.push(across(pane, scale.y(0.0), rule(muted(ZERO_LINE_ALPHA))));
    }
    let pane_extents = |_slot: usize| {
        Some((
            pane.top + PANE_MARKER_INSET_PX,
            pane.bottom - PANE_MARKER_INSET_PX,
        ))
    };
    let y_of = |v| scale.y(v);
    view_plots(&mut prims, view, x, &y_of, window, &pane_extents);
    let objects = super::ObjectFrame {
        x,
        y_of: &y_of,
        rows: (window.start, window.end),
        area: pane,
        measure,
    };
    prims.extend(super::objects_scene([view], &objects));
    prims.extend(heading(frame, view, measure));
    layers.push(clipped(prims));
    layers
}

/// The pane's name and live value along its top (or across its collapsed
/// strip).
fn heading(
    frame: &PaneFrame<'_>,
    view: &IndicatorView,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let pane = frame.rect;
    let value = last_value(view).map(format_value).unwrap_or_default();
    let [value_w, _] = measure.measure(&value, FontRole::ChartAxis, PANE_LABEL_FONT_PX);
    let value_width = value_w.min(pane.width() * 0.5);
    let [inset_x, inset_y] = PANE_LABEL_INSET_PX;
    let collapsed = frame.collapsed;
    let y = if collapsed {
        (pane.top + pane.bottom) / 2.0
    } else {
        pane.top + inset_y
    };
    let (left, right) = if collapsed {
        (Align::Left, Align::Right)
    } else {
        (Align::TopLeft, Align::TopRight)
    };
    let title = format!("{} {}", frame.chevron, view.label());
    let name = text([pane.left + inset_x, y], title, left, FontRole::ChartLabel);
    let live = text([pane.right - inset_x, y], value, right, FontRole::ChartAxis);
    vec![
        ScenePrim::FittedText(name, (pane.width() - value_width - 3.0 * inset_x).max(0.0)),
        ScenePrim::FittedText(live, value_width),
    ]
}

/// One pane's y-axis: round-number gridlines across the pane, and their
/// labels in the gutter beside it, which the pane's clip would cut; a gutter
/// closed with the price axis's takes a ruler tick for each instead.
fn axis(frame: &PaneFrame<'_>, scale: &PriceScale) -> (Vec<ScenePrim>, Vec<ScenePrim>) {
    let pane = frame.rect;
    let (lo, hi) = scale.range();
    let (mut lines, mut labels) = (Vec::new(), Vec::new());
    for (tick, label) in axis_labels(lo, hi, pane.height()) {
        let y = scale.y(tick);
        lines.push(across(pane, y, rule(Ink::Rgba(frame.grid))));
        // A label centred on the pane's own edge would be sliced in half by
        // the neighbouring pane; the gridline still marks the value.
        if y - pane.top < AXIS_LABEL_EDGE_MARGIN_PX || pane.bottom - y < AXIS_LABEL_EDGE_MARGIN_PX {
            continue;
        }
        let left = frame.gutter.left;
        if is_closed(frame.gutter) {
            let tick = [[left, y], [left + RULER_TICK_PX, y]];
            labels.push(ScenePrim::Segment(tick, rule(muted(1.0))));
            continue;
        }
        let at = [left + AXIS_LABEL_GAP_PX, y];
        let run = TextRun {
            size: AXIS_LABEL_FONT_PX,
            ..text(at, label, Align::Left, FontRole::ChartAxis)
        };
        labels.push(ScenePrim::Text(run));
    }
    (lines, labels)
}
