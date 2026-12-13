//! The measurement readout the Measure family shares: ruler, price range and date range
//! word a move once here, with different axes suppressed
//! (`docs/ux/drawing-tools-2026-08.md` §D5).
//!
//! No ticks: a tick count needs a tick size several feeds never declare. Points and percent
//! are computable from the anchors alone.

use crate::icons;
use crate::{Align2, FontSpec, MarkScene, Px, PxRect, Stroke, TextMetrics, pos2, vec2};
use quantick_chart::style::PremultipliedRgba;

use super::{
    ChartPoint, DrawingStyle, ToolFamily, ValueUnit, dashed_segment_within, drawing_fill,
    drawing_stroke,
};
use quantick_appearance::{FontRole, ResolvedTheme, Token, paper};

/// The one rail family every measurement tool declares.
pub(super) const MEASURE_FAMILY: ToolFamily = ToolFamily {
    id: "measure",
    title: "Measure",
    icon: icons::RULER,
    icon_strokes: &[],
    icon_dots: &[],
    icon_letter: None,
};

/// Which axes a measurement reports. Price range suppresses time, date range
/// suppresses price; the ruler reports both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Axes {
    pub price: bool,
    pub time: bool,
}

pub(super) const BOTH_AXES: Axes = Axes {
    price: true,
    time: true,
};
pub(super) const PRICE_ONLY: Axes = Axes {
    price: true,
    time: false,
};
pub(super) const TIME_ONLY: Axes = Axes {
    price: false,
    time: true,
};

const READOUT_TEXT_PX: f32 = 10.0;
const READOUT_LINE_GAP_PX: f32 = 2.0;
const READOUT_PAD_X_PX: f32 = 5.0;
const READOUT_PAD_Y_PX: f32 = 3.0;
const READOUT_RADIUS_PX: f32 = 3.0;
/// A light chart's readout edge (`paper::paper_readout`).
const READOUT_EDGE_PX: f32 = 1.0;
/// The ruler's anchor dots: small enough to stay under the selection ring.
const RULER_DOT_RADIUS_PX: f32 = 3.0;
/// The ruler's box is a hint, so it never outweighs the leg.
const RULER_BOX_WIDTH_PX: f32 = 1.0;
const RULER_BOX_DASH_PX: f32 = 4.0;
const RULER_BOX_GAP_PX: f32 = 3.0;
/// Narrower than this the box lies on the leg and says nothing.
const RULER_BOX_MIN_SIDE_PX: f32 = 1.0;

/// What the measured leg says, already worded. A suppressed axis contributes no line.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Readout {
    pub lines: Vec<String>,
    /// `None` when the move is flat or the price axis is suppressed; the readout then uses
    /// the object's own colour.
    pub rising: Option<bool>,
}

/// Percent of the *starting* price, so a round trip reads as zero. None for a start price
/// at or below zero.
fn percent_move(from: f64, to: f64) -> Option<f64> {
    (from > 0.0).then(|| (to - from) / from * 100.0)
}

fn format_points(delta: f64) -> String {
    quantick_engine::display::display_signed_f64(delta)
}

/// Elapsed market time, coarsened to the largest informative unit ("4m 21s").
fn format_elapsed(ms: i64) -> String {
    let total = ms.unsigned_abs();
    let seconds = total / 1_000;
    let (days, hours, minutes, secs) = (
        seconds / 86_400,
        (seconds % 86_400) / 3_600,
        (seconds % 3_600) / 60,
        seconds % 60,
    );
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m {secs}s")
    } else if seconds > 0 {
        format!("{seconds}s")
    } else {
        format!("{total}ms")
    }
}

#[must_use]
pub(super) fn readout(anchors: &[ChartPoint], axes: Axes, unit: ValueUnit<'_>) -> Option<Readout> {
    let [from, to, ..] = anchors else {
        return None;
    };
    let mut lines = Vec::with_capacity(2);
    let mut rising = None;
    // Exactly level (Shift copies the price) has no move to word: bars and elapsed only.
    let level = to.price == from.price;

    if axes.price && !(axes.time && level) {
        let delta = to.price - from.price;
        rising = (delta != 0.0).then_some(delta > 0.0);
        let mut price_line = format_points(delta);
        match unit {
            ValueUnit::Price => {
                price_line.push_str(" pts");
                if let Some(percent) = percent_move(from.price, to.price) {
                    price_line.push_str(&format!("   {percent:+.2}%"));
                }
            }
            // On an indicator's own axis both price words are wrong: `pts` names a price unit
            // and a percent of a signed cumulative series is false. The delta alone is honest.
            ValueUnit::Indicator(label) => {
                price_line.push_str(&format!("  ·  {label}"));
            }
        }
        lines.push(price_line);
    }

    if axes.time {
        let bars = (to.bar - from.bar).abs().round() as i64;
        let mut time_line = format!("{bars} bar{}", if bars == 1 { "" } else { "s" });
        // An anchor past the newest bar has no instant behind it, so no elapsed time.
        if let (Some(start), Some(end)) = (from.time_ms, to.time_ms) {
            time_line.push_str(&format!("   {}", format_elapsed(end - start)));
        }
        lines.push(time_line);
    }

    (!lines.is_empty()).then_some(Readout { lines, rising })
}

/// The colour a readout is spoken in: the direction of the move.
#[must_use]
pub(super) fn readout_color(
    readout: &Readout,
    style: DrawingStyle,
    appearance: &ResolvedTheme,
) -> PremultipliedRgba {
    match readout.rising {
        Some(true) => appearance.color(Token::Buy),
        Some(false) => appearance.color(Token::Sell),
        None => appearance.legible_readout(style.color),
    }
}

/// What is being measured: the anchors, which axes take part, what the value axis means,
/// and whether this is the halo pass. Bundled so a tool cannot word a CVD move in points.
#[derive(Clone, Copy)]
pub(super) struct Measured<'a> {
    pub appearance: &'a ResolvedTheme,
    pub anchors: &'a [ChartPoint],
    pub axes: Axes,
    pub unit: ValueUnit<'a>,
    pub halo: bool,
    /// Whether this is the band that prints the readout — see
    /// [`crate::DrawContext::primary_band`].
    pub primary_band: bool,
    pub text: &'a dyn TextMetrics,
}

/// Paint the measured area, its leg and the readout plate. `points` are the two screen
/// anchors; the plate is centred on the leg and nudged to stay inside the chart.
pub(super) fn paint_measure(
    painter: &mut MarkScene,
    chart_rect: PxRect,
    style: DrawingStyle,
    points: &[Px],
    measured: Measured<'_>,
) {
    let Measured {
        appearance,
        anchors,
        axes,
        unit,
        halo,
        primary_band,
        text,
    } = measured;
    let [from, to, ..] = points else {
        return;
    };
    let area = span_rect(chart_rect, *from, *to, axes);
    let stroke = drawing_stroke(style);

    if axes == BOTH_AXES {
        paint_ruler(painter, chart_rect, area, [*from, *to], stroke, halo);
    } else {
        // The halo pass is stroke-only, like every other tool: no fill, no plate.
        if !halo && style.fill_alpha > 0 {
            painter.rect_filled(area, 0.0, drawing_fill(style));
        }
        painter.rect_stroke(area, 0.0, stroke);
        painter.line_segment([*from, *to], stroke);
    }
    // The stroke crosses every band a time-only measurement passes through; the
    // plate is stamped once.
    if halo || !primary_band {
        return;
    }

    let Some(readout) = readout(anchors, axes, unit) else {
        return;
    };
    paint_plate(
        painter,
        text,
        chart_rect,
        area.center(),
        &readout,
        readout_color(&readout, style, appearance),
        appearance,
    );
}

/// The ruler: a solid leg with a dot on each anchor inside a thin dashed box. Never filled,
/// so the candles stay visible. The halo widens the leg alone (widened dashes smear).
fn paint_ruler(
    painter: &mut MarkScene,
    chart_rect: PxRect,
    area: PxRect,
    leg: [Px; 2],
    stroke: Stroke,
    halo: bool,
) {
    painter.line_segment(leg, stroke);
    if halo {
        return;
    }
    let outline = Stroke::new(stroke.width.min(RULER_BOX_WIDTH_PX), stroke.color);
    let corners = [
        area.left_top(),
        area.right_top(),
        area.right_bottom(),
        area.left_bottom(),
    ];
    let boxed = area.width().min(area.height()) >= RULER_BOX_MIN_SIDE_PX;
    for (index, start) in corners.iter().enumerate().filter(|_| boxed) {
        dash_visible(
            painter,
            chart_rect,
            [*start, corners[(index + 1) % 4]],
            outline,
        );
    }
    for anchor in leg {
        painter.circle_filled(anchor, RULER_DOT_RADIUS_PX, stroke.color);
    }
}

/// Dash the part of a box side inside `clip`, in the whole side's phase, so off-screen
/// sides cost nothing and the dashes never crawl.
fn dash_visible(painter: &mut MarkScene, clip: PxRect, side: [Px; 2], stroke: Stroke) {
    let [from, to] = side;
    dashed_segment_within(
        painter,
        clip,
        from,
        to,
        stroke,
        RULER_BOX_DASH_PX,
        RULER_BOX_GAP_PX,
    );
}

/// The rectangle a measurement covers, with a suppressed axis spanning the
/// whole chart instead of the anchors.
fn span_rect(chart_rect: PxRect, from: Px, to: Px, axes: Axes) -> PxRect {
    let x = if axes.time {
        (from.x.min(to.x), from.x.max(to.x))
    } else {
        (chart_rect.left(), chart_rect.right())
    };
    let y = if axes.price {
        (from.y.min(to.y), from.y.max(to.y))
    } else {
        (chart_rect.top(), chart_rect.bottom())
    };
    PxRect::from_min_max(pos2(x.0, y.0), pos2(x.1, y.1))
}

fn paint_plate(
    painter: &mut MarkScene,
    metrics: &dyn TextMetrics,
    chart_rect: PxRect,
    centre: Px,
    readout: &Readout,
    color: PremultipliedRgba,
    appearance: &ResolvedTheme,
) {
    let font = FontSpec::themed(appearance, FontRole::Monospace, READOUT_TEXT_PX);
    let sizes: Vec<Px> = readout
        .lines
        .iter()
        .map(|line| metrics.size(line, font))
        .collect();
    let width = sizes
        .iter()
        .fold(0.0_f32, |widest, size| widest.max(size.x));
    let height: f32 = sizes.iter().map(|size| size.y).sum::<f32>()
        + READOUT_LINE_GAP_PX * (sizes.len().saturating_sub(1)) as f32;
    let size = vec2(
        width + 2.0 * READOUT_PAD_X_PX,
        height + 2.0 * READOUT_PAD_Y_PX,
    );

    let mut plate = PxRect::from_center_size(centre, size);
    // Nudge, never clamp to a corner: the readout stays attached to its leg.
    plate = plate.translate(vec2(
        (chart_rect.left() - plate.left()).max(0.0) + (chart_rect.right() - plate.right()).min(0.0),
        (chart_rect.top() - plate.top()).max(0.0) + (chart_rect.bottom() - plate.bottom()).min(0.0),
    ));

    // A light chart lays the paper readout (`paper_readout`); elsewhere the plate
    // follows the surface's `drawing_label_plates`.
    let paper = paper::paper_readout(appearance);
    if paper.is_some() || appearance.drawing_label_plates {
        painter.rect_filled(
            plate,
            READOUT_RADIUS_PX,
            appearance.color(Token::DrawingReadoutPlate),
        );
    }
    if let Some(paper) = paper {
        let edge = Stroke::new(READOUT_EDGE_PX, appearance.color(paper.edge));
        painter.rect_stroke(plate, READOUT_RADIUS_PX, edge);
    }
    let mut cursor = plate.min + vec2(READOUT_PAD_X_PX, READOUT_PAD_Y_PX);
    for (index, (line, size)) in readout.lines.iter().zip(&sizes).enumerate() {
        let advance = size.y + READOUT_LINE_GAP_PX;
        let color = match (paper, readout.rising) {
            (Some(paper), rising) => appearance.color(match (index, rising) {
                (0, Some(true)) => paper.gain,
                (0, Some(false)) => paper.loss,
                _ => paper.ink,
            }),
            (None, _) => color,
        };
        painter.text(cursor, Align2::LEFT_TOP, line, font, color);
        cursor.y += advance;
    }
}

/// Hit-test a measurement: its border and its leg, plus the interior while the fill is
/// visible. The ruler is never filled.
pub(super) fn hit_measure(
    chart_rect: PxRect,
    style: DrawingStyle,
    points: &[Px],
    position: Px,
    radius_px: f32,
    axes: Axes,
) -> bool {
    let [from, to, ..] = points else {
        return false;
    };
    let area = span_rect(chart_rect, *from, *to, axes);
    if super::distance_to_segment(position, *from, *to) <= radius_px {
        return true;
    }
    if !area.expand(radius_px).contains(position) {
        return false;
    }
    (axes != BOTH_AXES && style.fill_alpha > 0) || !area.shrink(radius_px).contains(position)
}

#[cfg(test)]
#[path = "measure_core_tests.rs"]
mod measure_core_tests;
