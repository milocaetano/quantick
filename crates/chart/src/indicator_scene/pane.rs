//! One pane indicator in its own band: the frame, its y-axis in the gutter
//! beside it, a zero line, its plots on the live lane and in history, and the
//! heading with the last value.

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, Token};
use quantick_engine::Bar;
use quantick_indicators::PlotStyle;

use super::plots::{flush_segment, view_plots};
use super::{PlotWindow, PlotX, SceneLayer, rgba};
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

/// The slice of the live lane a pane draws on, and the window of tape time it
/// stands for.
///
/// The lane is a band of *time*, mapped linearly from `start_ms` at its left
/// edge to `end_ms` (the live edge) at its right: the tape's own mapping, so a
/// pane's curve lands under the prints it was computed from.
pub struct LaneFrame<'a> {
    /// The band right of the divider, at this pane's height.
    pub rect: FlowRect,
    /// Tape instant at the band's left edge.
    pub start_ms: i64,
    /// Tape instant at the band's right edge: the live edge.
    pub end_ms: i64,
    /// `(close time, committed row)` for every bar that closed inside the
    /// window, oldest first.
    ///
    /// A closed bar cannot be re-entered, so what it did print by print is not
    /// recoverable and is not invented: its value holds flat across the band
    /// and steps at its close.
    pub steps: &'a [(i64, usize)],
}

impl LaneFrame<'_> {
    /// Screen x of a tape instant, clamped to the band.
    pub(crate) fn x(&self, ms: i64) -> f32 {
        let span = (self.end_ms - self.start_ms).max(1) as f64;
        let fraction = ((ms - self.start_ms) as f64 / span).clamp(0.0, 1.0) as f32;
        self.rect.left + fraction * self.rect.width()
    }
}

/// The live lane's window of tape time as the indicator panes draw it: where
/// the lane starts on screen and the tape instants at its two edges.
///
/// Resolved once per frame rather than per pane, since it is the same for
/// every pane, and from the tape's own numbers, so a pane's curve lands under
/// the prints it was computed from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LaneWindow {
    /// Screen x where the lane begins.
    pub divider: f32,
    /// Tape instant at the lane's left edge.
    pub start_ms: i64,
    /// Tape instant at the lane's right edge: the live edge.
    pub end_ms: i64,
}

impl LaneWindow {
    /// The lane ending at `end_ms` and spanning `window_ms` of tape time, at
    /// least a millisecond of it.
    #[must_use]
    pub fn new(divider: f32, end_ms: i64, window_ms: i64) -> Self {
        Self {
            divider,
            start_ms: end_ms.saturating_sub(window_ms.max(1)),
            end_ms,
        }
    }

    /// `(close time, global slot)` of every `closed` bar that closed inside
    /// the window, oldest first; `first_slot` is the global slot of `closed[0]`.
    #[must_use]
    pub fn steps(&self, closed: &[Bar], first_slot: usize) -> Vec<(i64, usize)> {
        // Walked back from the newest close and reversed in place: the
        // window holds a handful of bars, and building it front to back
        // would mean scanning every closed bar the chart has ever seen.
        let mut steps: Vec<(i64, usize)> = closed
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, bar)| bar.close_time >= self.start_ms)
            .map(|(index, bar)| (bar.close_time, first_slot + index))
            .collect();
        steps.reverse();
        steps
    }

    /// The lane's band in a pane spanning `top..bottom`: from the divider to
    /// the chart's right edge.
    #[must_use]
    pub fn frame<'a>(
        &self,
        top: f32,
        bottom: f32,
        chart_right: f32,
        steps: &'a [(i64, usize)],
    ) -> LaneFrame<'a> {
        LaneFrame {
            rect: FlowRect {
                left: self.divider,
                top,
                right: chart_right,
                bottom,
            },
            start_ms: self.start_ms,
            end_ms: self.end_ms,
            steps,
        }
    }
}

/// Where one pane paints, and in what colours.
pub struct PaneFrame<'a> {
    /// The pane's plot area: the candles' x-range, the live lane excluded.
    pub rect: FlowRect,
    /// The lane band beside `rect`, when the chart draws one.
    pub lane: Option<LaneFrame<'a>>,
    /// `true` when the band is too short to draw this pane legibly: the name
    /// and the live value are still written, the curve is dropped.
    pub collapsed: bool,
    /// The gutter band beside `rect`, where this pane's value labels go.
    pub gutter: FlowRect,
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

/// A horizontal gridline across `band` at `y`.
fn across(band: FlowRect, y: f32, stroke: Stroke) -> ScenePrim {
    ScenePrim::Segment([[band.left, y], [band.right, y]], stroke)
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
    // The pane is the plot area *and* the lane band beside it: one strip of
    // canvas from the chart's left edge to its gutter. Anything less leaves a
    // band of bare canvas between a pane's curve and the numbers that describe
    // it.
    let band = frame.lane.as_ref().map_or(pane, |lane| FlowRect {
        left: pane.left.min(lane.rect.left),
        top: pane.top.min(lane.rect.top),
        right: pane.right.max(lane.rect.right),
        bottom: pane.bottom.max(lane.rect.bottom),
    });
    let mut layers = vec![SceneLayer {
        clip: None,
        axes: false,
        prims: vec![
            ScenePrim::Rect(
                [band.left, band.top, band.right, band.bottom],
                0.0,
                Ink::Rgba(frame.background),
            ),
            ScenePrim::Segment(
                [[band.left, band.top], [band.right, band.top]],
                rule(muted(PANE_FRAME_ALPHA)),
            ),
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
    let clipped = |prims| SceneLayer {
        clip: Some(band),
        axes: false,
        prims,
    };
    if frame.collapsed {
        layers.push(clipped(heading(frame, band, view, measure)));
        return layers;
    }
    let Some((lo, hi)) = range else {
        let warming = format!("{} \u{2014} warming up", view.label());
        let centre = [
            (band.left + band.right) / 2.0,
            (band.top + band.bottom) / 2.0,
        ];
        let run = text(centre, warming, Align::Centre, FontRole::ChartLabel);
        layers.push(SceneLayer {
            prims: vec![ScenePrim::Text(run)],
            ..SceneLayer::default()
        });
        return layers;
    };
    let scale = PriceScale::from_range(lo, hi, pane.top, pane.bottom);
    let (grid, labels) = axis(frame, &scale, band);
    layers.push(clipped(grid));
    layers.push(SceneLayer {
        clip: None,
        axes: true,
        prims: labels,
    });
    let mut prims = Vec::new();
    // A zero line anchors flow panes (cvd, delta) visually.
    if lo < 0.0 && hi > 0.0 {
        prims.push(across(band, scale.y(0.0), rule(muted(ZERO_LINE_ALPHA))));
    }
    let pane_extents = |_slot: usize| {
        Some((
            pane.top + PANE_MARKER_INSET_PX,
            pane.bottom - PANE_MARKER_INSET_PX,
        ))
    };
    let y_of = |v| scale.y(v);
    view_plots(&mut prims, view, x, &y_of, window, &pane_extents);
    if let Some(lane) = &frame.lane {
        lane_plots(&mut prims, view, lane, &y_of);
    }
    let objects = super::ObjectFrame {
        x,
        y_of: &y_of,
        rows: (window.start, window.end),
        area: band,
        measure,
    };
    prims.extend(super::objects_scene([view], &objects));
    prims.extend(heading(frame, band, view, measure));
    layers.push(clipped(prims));
    layers
}

/// The pane's name and live value along its top (or across its collapsed
/// strip).
fn heading(
    frame: &PaneFrame<'_>,
    band: FlowRect,
    view: &IndicatorView,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let value = last_value(view).map(format_value).unwrap_or_default();
    let [value_w, _] = measure.measure(&value, FontRole::ChartAxis, PANE_LABEL_FONT_PX);
    let value_width = value_w.min(band.width() * 0.5);
    let [inset_x, inset_y] = PANE_LABEL_INSET_PX;
    let collapsed = frame.collapsed;
    let y = if collapsed {
        (band.top + band.bottom) / 2.0
    } else {
        band.top + inset_y
    };
    let (left, right) = if collapsed {
        (Align::Left, Align::Right)
    } else {
        (Align::TopLeft, Align::TopRight)
    };
    let title = format!("{} {}", frame.chevron, view.label());
    let name = text([band.left + inset_x, y], title, left, FontRole::ChartLabel);
    let live = text([band.right - inset_x, y], value, right, FontRole::ChartAxis);
    vec![
        ScenePrim::FittedText(name, band.width() - value_width - 3.0 * inset_x),
        ScenePrim::FittedText(live, value_width),
    ]
}

/// One pane's y-axis: round-number gridlines across the pane, and their
/// labels in the gutter beside it, which the pane's clip would cut; a gutter
/// closed with the price axis's takes a ruler tick for each instead.
fn axis(
    frame: &PaneFrame<'_>,
    scale: &PriceScale,
    band: FlowRect,
) -> (Vec<ScenePrim>, Vec<ScenePrim>) {
    let pane = frame.rect;
    let (lo, hi) = scale.range();
    let (mut lines, mut labels) = (Vec::new(), Vec::new());
    for (tick, label) in axis_labels(lo, hi, pane.height()) {
        let y = scale.y(tick);
        lines.push(across(band, y, rule(Ink::Rgba(frame.grid))));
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

/// A pane's line-shaped plots across the live lane: the committed steps of
/// the bars that closed inside the window, then the forming bar rung by rung.
///
/// Only line-shaped plots are drawn here. A histogram or a marker is a
/// statement about *a bar*, at the bar's own width, and the lane is a time
/// axis with no bar widths in it; those plots keep to the history pane.
pub(super) fn lane_plots(
    prims: &mut Vec<ScenePrim>,
    view: &IndicatorView,
    lane: &LaneFrame<'_>,
    y_of: &impl Fn(f64) -> f32,
) {
    for (index, spec) in view.descriptor.plots.iter().enumerate() {
        let drawn = spec.marker.is_none()
            && matches!(
                spec.style,
                PlotStyle::Line | PlotStyle::StepLine | PlotStyle::Area
            );
        let Some(column) = view.columns.get(index).filter(|_| drawn) else {
            continue;
        };
        // Same resolution the history pane uses, so a restyled plot cannot
        // look like one series on the chart and another in the live lane.
        let Some(resolved) = view.plot_style(index).filter(|style| style.visible) else {
            continue;
        };
        let stroke = Stroke {
            width: resolved.width,
            ink: Ink::Rgba(rgba(resolved.color)),
        };
        let mut segment: Vec<[f32; 2]> = Vec::new();
        // The value a closed bar committed holds until the next close: the
        // horizontal-then-vertical corner is the shape of "this was the value
        // for that whole stretch", and a straight line between two closes
        // would draw an intra-bar path nobody recorded.
        let mut held: Option<f32> = None;
        for &(close_ms, row) in lane.steps {
            let Some(value) = column.get(row).copied().filter(|v| !v.is_nan()) else {
                flush_segment(prims, &mut segment, stroke);
                held = None;
                continue;
            };
            let point = [lane.x(close_ms), y_of(value)];
            if let Some(previous) = held {
                segment.push([point[0], previous]);
            }
            segment.push(point);
            held = Some(point[1]);
        }
        // The rungs: real evaluations of real prefixes, so they join point to
        // point like any other line.
        let mut first_rung = true;
        for sample in &view.lane {
            let Some(value) = sample.values.get(index).copied().filter(|v| !v.is_nan()) else {
                flush_segment(prims, &mut segment, stroke);
                held = None;
                first_rung = false;
                continue;
            };
            let point = [lane.x(sample.close_time), y_of(value)];
            // The last committed value holds right up to the forming bar's
            // first print: the bar had not opened yet.
            if first_rung && let Some(previous) = held.take() {
                segment.push([point[0], previous]);
            }
            segment.push(point);
            first_rung = false;
        }
        // Nothing forming: the last committed value still holds out to the
        // live edge.
        if let Some(previous) = held {
            segment.push([lane.rect.right, previous]);
        }
        flush_segment(prims, &mut segment, stroke);
    }
}
