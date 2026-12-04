//! The plots of one indicator: lines, bars, markers, areas, fills and
//! `plotshape` marks, all against one shared y mapping.

use quantick_appearance::FontRole;
use quantick_appearance::PremultipliedRgba;
use quantick_appearance::color::rgba_unmultiplied;
use quantick_appearance::scene::{Align, Ink, Mesh, ScenePrim, Stroke, TextRun};
use quantick_indicators::{FillSpec, MarkerLocation, MarkerShape, MarkerSpec, PlotStyle};

use super::{PlotWindow, PlotX, rgba};
use crate::geometry::PriceScale;
use crate::indicator_views::{COLUMNS_WIDTH_FRAC, IndicatorView};

/// Marker radius for [`PlotStyle::Circles`] / arm length for
/// [`PlotStyle::Cross`], in pixels.
const MARKER_RADIUS_PX: f32 = 2.5;
/// Bar body fraction of one slot for [`PlotStyle::Histogram`] (thin bars).
const HISTOGRAM_WIDTH_FRAC: f32 = 0.3;
/// Fill opacity of the [`PlotStyle::Area`] body under its outline.
const AREA_FILL_ALPHA: u8 = 48;
/// Marker size (triangle half-height / circle radius), in pixels.
const MARKER_SIZE_PX: f32 = 4.0;
/// Gap between a bar's extreme and its above/below marker, in pixels.
pub(super) const MARKER_GAP_PX: f32 = 6.0;
/// Stroke width of a cross marker's arms, in pixels.
const MARKER_CROSS_STROKE_PX: f32 = 1.5;
/// Gap between a marker and the text drawn beside it, in pixels.
const MARKER_TEXT_GAP_PX: f32 = 2.0;
/// Text size of a marker's caption, in points.
const MARKER_TEXT_PX: f32 = 11.0;

/// A screen y per slot for the bar's two extremes, for above/below markers.
pub type BarExtents<'a> = &'a dyn Fn(usize) -> Option<(f32, f32)>;

/// One plot column made drawable: the visible committed cells plus the
/// preview cell at the forming bar's slot.
pub(super) struct VisiblePlot<'a> {
    pub column: &'a [f64],
    pub start: usize,
    pub end: usize,
    /// `Some((slot, value))`: the forming bar's previewed value.
    pub preview: Option<(usize, f64)>,
}

impl VisiblePlot<'_> {
    /// Every visible `(slot, value)` pair, preview last: exactly the candles'
    /// order, so lines join the forming bar seamlessly.
    pub(super) fn cells(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        let committed =
            (self.start..self.end.min(self.column.len())).map(|row| (row, self.column[row]));
        committed.chain(self.preview)
    }
}

/// Every visible overlay indicator on the price chart, for the candle pane's
/// painter: after candles and before aggression bubbles. `top` and `bottom`
/// are that painter's clip, which a bottom-anchored overlay scales into.
#[must_use]
pub fn overlays_scene<'a>(
    overlays: impl Iterator<Item = &'a IndicatorView>,
    x: &PlotX<'_>,
    scale: &PriceScale,
    window: PlotWindow,
    (top, bottom): (f32, f32),
    bar_extents: BarExtents<'_>,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    for view in overlays {
        let independent =
            view.bottom_scale(window.start, window.end, window.partial_slot, top, bottom);
        let y_of = |v| independent.map_or_else(|| scale.y(v), |scale| scale.y(v));
        view_plots(&mut prims, view, x, &y_of, window, bar_extents);
    }
    prims
}

/// All plots of one view with a shared y mapping.
pub(super) fn view_plots(
    prims: &mut Vec<ScenePrim>,
    view: &IndicatorView,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    window: PlotWindow,
    bar_extents: BarExtents<'_>,
) {
    // Fills first: bands read as background, never covering their plots.
    for fill in &view.descriptor.fills {
        fill_band(prims, view, fill, x, y_of, window);
    }
    for (index, spec) in view.descriptor.plots.iter().enumerate() {
        let Some(column) = view.columns.get(index) else {
            continue;
        };
        let preview = window.partial_slot.and_then(|slot| {
            // Only when the forming bar is the slot right after the last
            // committed cell. The columns are a worker round-trip behind the
            // bars, so on the frame after a close `slot` is one past the end;
            // joining the last committed point to the preview there would
            // interpolate a segment across a bar that has no value, the very
            // lie the NaN gaps exist to prevent.
            (slot == column.len()).then_some(())?;
            let value = view.preview.as_ref()?.values.get(index).copied()?;
            (!value.is_nan()).then_some((slot, value))
        });
        let visible = VisiblePlot {
            column,
            start: window.start,
            end: window.end,
            preview,
        };
        // The trader's style layer over the author's declaration. A plot they
        // switched off draws nothing at all: the eye in the legend hides the
        // whole indicator, this hides one series of several.
        let Some(resolved) = view.plot_style(index).filter(|style| style.visible) else {
            continue;
        };
        let color = rgba(resolved.color);
        let stroke = Stroke {
            width: resolved.width,
            ink: Ink::Rgba(color),
        };
        if let Some(marker) = &spec.marker {
            shape_markers(prims, &visible, x, y_of, color, marker, bar_extents);
            continue;
        }
        match spec.style {
            PlotStyle::Line => line(prims, &visible, x, y_of, stroke, false),
            PlotStyle::StepLine => line(prims, &visible, x, y_of, stroke, true),
            PlotStyle::Histogram => bars(prims, &visible, x, y_of, color, HISTOGRAM_WIDTH_FRAC),
            PlotStyle::Columns => bars(prims, &visible, x, y_of, color, COLUMNS_WIDTH_FRAC),
            PlotStyle::Circles => markers(prims, &visible, x, y_of, color, false),
            PlotStyle::Cross => markers(prims, &visible, x, y_of, color, true),
            PlotStyle::Area => area(prims, &visible, x, y_of, stroke, color),
        }
    }
}

/// Batched polyline(s); NaN starts a new segment. `stepped` inserts the
/// horizontal-then-vertical corner of a step line.
fn line(
    prims: &mut Vec<ScenePrim>,
    plot: &VisiblePlot<'_>,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    stroke: Stroke,
    stepped: bool,
) {
    let mut segment: Vec<[f32; 2]> = Vec::new();
    for (row, value) in plot.cells() {
        if value.is_nan() {
            flush_segment(prims, &mut segment, stroke);
            continue;
        }
        let point = [x.x(row), y_of(value)];
        if stepped && let Some(&previous) = segment.last() {
            segment.push([point[0], previous[1]]);
        }
        segment.push(point);
    }
    flush_segment(prims, &mut segment, stroke);
}

/// Close the open `segment` as a polyline; a lone point still marks the bar (a
/// 1-bar segment between gaps).
pub(super) fn flush_segment(
    prims: &mut Vec<ScenePrim>,
    segment: &mut Vec<[f32; 2]>,
    stroke: Stroke,
) {
    match segment.len() {
        0 => {}
        1 => prims.push(ScenePrim::Circle(
            segment[0],
            stroke.width.max(1.0),
            stroke.ink,
        )),
        _ => prims.push(ScenePrim::Line(std::mem::take(segment), stroke)),
    }
    segment.clear();
}

/// Append one axis-aligned quad to `mesh`: per-element prims cost a
/// tessellation pass each, so hundreds of same-coloured pieces go in one mesh.
fn push_quad(mesh: &mut Mesh, [left, top, right, bottom]: [f32; 4], color: PremultipliedRgba) {
    if ![left, top, right, bottom]
        .iter()
        .all(|edge| edge.is_finite())
    {
        return;
    }
    push_polygon(
        mesh,
        [[left, top], [right, top], [right, bottom], [left, bottom]],
        color,
    );
}

fn push_polygon(mesh: &mut Mesh, corners: [[f32; 2]; 4], color: PremultipliedRgba) {
    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
    mesh.vertices.extend(corners.map(|corner| (corner, color)));
    mesh.indices
        .extend([0, 1, 2, 0, 2, 3].map(|corner| base + corner));
}

fn push_mesh(prims: &mut Vec<ScenePrim>, mesh: Mesh) {
    if !mesh.vertices.is_empty() {
        prims.push(ScenePrim::Mesh(mesh));
    }
}

/// Vertical bars from the zero line (histogram/columns).
fn bars(
    prims: &mut Vec<ScenePrim>,
    plot: &VisiblePlot<'_>,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    color: PremultipliedRgba,
    width_frac: f32,
) {
    let half = (x.slot_width() * width_frac / 2.0).max(0.5);
    let zero_y = y_of(0.0);
    let mut mesh = Mesh::default();
    for (row, value) in plot.cells().filter(|(_, value)| !value.is_nan()) {
        let xc = x.x(row);
        let y = y_of(value);
        push_quad(
            &mut mesh,
            [xc - half, y.min(zero_y), xc + half, y.max(zero_y)],
            color,
        );
    }
    push_mesh(prims, mesh);
}

/// A dot or cross per bar.
fn markers(
    prims: &mut Vec<ScenePrim>,
    plot: &VisiblePlot<'_>,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    color: PremultipliedRgba,
    cross: bool,
) {
    for (row, value) in plot.cells().filter(|(_, value)| !value.is_nan()) {
        let center = [x.x(row), y_of(value)];
        if cross {
            cross_arms(prims, center, MARKER_RADIUS_PX, 1.0, color);
        } else {
            prims.push(ScenePrim::Circle(
                center,
                MARKER_RADIUS_PX,
                Ink::Rgba(color),
            ));
        }
    }
}

/// An X of two diagonals, `r` out from `center`.
fn cross_arms(
    prims: &mut Vec<ScenePrim>,
    [cx, cy]: [f32; 2],
    r: f32,
    width: f32,
    color: PremultipliedRgba,
) {
    let stroke = Stroke {
        width,
        ink: Ink::Rgba(color),
    };
    prims.push(ScenePrim::Segment(
        [[cx - r, cy - r], [cx + r, cy + r]],
        stroke,
    ));
    prims.push(ScenePrim::Segment(
        [[cx - r, cy + r], [cx + r, cy - r]],
        stroke,
    ));
}

/// Filled area between the line and zero, plus the outline on top.
fn area(
    prims: &mut Vec<ScenePrim>,
    plot: &VisiblePlot<'_>,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    stroke: Stroke,
    color: PremultipliedRgba,
) {
    let [r, g, b, _] = color.to_array();
    let fill = rgba_unmultiplied(r, g, b, AREA_FILL_ALPHA);
    let zero_y = y_of(0.0);
    let mut segment: Vec<[f32; 2]> = Vec::new();
    let flush = |prims: &mut Vec<ScenePrim>, segment: &mut Vec<[f32; 2]>| {
        // The region under a wiggly line is not convex, so it is filled one
        // quad per point pair; they all go into a single mesh, because at
        // full zoom-out that is over a thousand pieces per frame.
        let mut mesh = Mesh::default();
        for pair in segment.windows(2) {
            let corners = [pair[0], pair[1], [pair[1][0], zero_y], [pair[0][0], zero_y]];
            push_polygon(&mut mesh, corners, fill);
        }
        push_mesh(prims, mesh);
        if segment.len() >= 2 {
            prims.push(ScenePrim::Line(std::mem::take(segment), stroke));
        } else {
            segment.clear();
        }
    };
    for (row, value) in plot.cells() {
        if value.is_nan() {
            flush(prims, &mut segment);
            continue;
        }
        segment.push([x.x(row), y_of(value)]);
    }
    flush(prims, &mut segment);
}

/// A band between two plot columns: one convex quad per adjacent pair where
/// all four cells are finite. A pair whose sides cross inside one slot
/// renders as a pinched quad, acceptable at candle widths.
fn fill_band(
    prims: &mut Vec<ScenePrim>,
    view: &IndicatorView,
    fill: &FillSpec,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    window: PlotWindow,
) {
    let (Some(col_a), Some(col_b)) = (
        view.columns.get(fill.a.index()),
        view.columns.get(fill.b.index()),
    ) else {
        return;
    };
    let preview_pair = window.partial_slot.and_then(|slot| {
        let frame = view.preview.as_ref()?;
        let a = frame.values.get(fill.a.index()).copied()?;
        let b = frame.values.get(fill.b.index()).copied()?;
        Some((slot, a, b))
    });
    let ink = Ink::Rgba(rgba(fill.color));
    let cell = |row: usize| -> Option<(f32, f32, f32)> {
        let (a, b) = if row < col_a.len().min(col_b.len()) {
            (col_a[row], col_b[row])
        } else if let Some((slot, a, b)) = preview_pair
            && row == slot
        {
            (a, b)
        } else {
            return None;
        };
        (a.is_finite() && b.is_finite()).then(|| (x.x(row), y_of(a), y_of(b)))
    };
    let last = preview_pair.map_or(window.end.saturating_sub(1), |(slot, ..)| slot);
    let mut previous: Option<(f32, f32, f32)> = None;
    for row in window.start..=last {
        let current = cell(row);
        if let (Some((x0, a0, b0)), Some((x1, a1, b1))) = (previous, current) {
            prims.push(ScenePrim::Polygon(
                vec![[x0, a0], [x1, a1], [x1, b1], [x0, b0]],
                ink,
            ));
        }
        previous = current;
    }
}

/// Markers for a `plotshape`/`plotchar` column: na cells draw nothing;
/// above/below cells anchor to the bar's extremes, absolute cells to their
/// own value.
fn shape_markers(
    prims: &mut Vec<ScenePrim>,
    plot: &VisiblePlot<'_>,
    x: &PlotX<'_>,
    y_of: &impl Fn(f64) -> f32,
    color: PremultipliedRgba,
    marker: &MarkerSpec,
    bar_extents: BarExtents<'_>,
) {
    let ink = Ink::Rgba(color);
    for (row, value) in plot.cells().filter(|(_, value)| !value.is_nan()) {
        // Above/below are *screen* words, so the anchor reads the extents'
        // screen extremes rather than their price names: upside down the
        // high's pixel is the bar's bottom edge, and keying off it would
        // plant the marker inside the candle with above/below swapped.
        let cy = match marker.location {
            MarkerLocation::Absolute => y_of(value),
            MarkerLocation::AboveBar => match bar_extents(row) {
                Some((a, b)) => a.min(b) - MARKER_GAP_PX,
                None => continue,
            },
            MarkerLocation::BelowBar => match bar_extents(row) {
                Some((a, b)) => a.max(b) + MARKER_GAP_PX,
                None => continue,
            },
        };
        if !cy.is_finite() {
            continue;
        }
        let center = [x.x(row), cy];
        let r = MARKER_SIZE_PX;
        let [cx, cy] = center;
        match marker.shape {
            MarkerShape::TriangleUp | MarkerShape::LabelUp => prims.push(ScenePrim::Polygon(
                vec![[cx, cy - r], [cx + r, cy + r], [cx - r, cy + r]],
                ink,
            )),
            MarkerShape::TriangleDown | MarkerShape::LabelDown => prims.push(ScenePrim::Polygon(
                vec![[cx, cy + r], [cx - r, cy - r], [cx + r, cy - r]],
                ink,
            )),
            MarkerShape::Circle => prims.push(ScenePrim::Circle(center, r, ink)),
            MarkerShape::Cross => cross_arms(prims, center, r, MARKER_CROSS_STROKE_PX, color),
        }
        if let Some(text) = &marker.text {
            // A marker below the bar puts its text below itself.
            let below = matches!(marker.location, MarkerLocation::BelowBar);
            let gap = r + MARKER_TEXT_GAP_PX;
            prims.push(ScenePrim::Text(TextRun {
                at: [cx, cy + if below { gap } else { -gap }],
                text: text.clone(),
                ink,
                align: if below {
                    Align::TopCentre
                } else {
                    Align::BottomCentre
                },
                font: FontRole::Body,
                size: MARKER_TEXT_PX,
            }));
        }
    }
}
