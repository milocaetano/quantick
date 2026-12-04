//! One bar as scene prims: the body, the wick and the slot they occupy.

use quantick_appearance::color::rgba_unmultiplied;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};

use crate::candle_casing::LaidCandle;
use crate::candle_pixels::CandlePixels;
use crate::geometry::VerticalSegment;
use crate::style::ResolvedCandlePaint;

/// Where one candle's column sits on screen: the centre of its slot and half
/// the body width, both in pixels. The pair travels together because neither
/// says anything alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BarSlot {
    /// Centre x of the bar's slot.
    pub xc: f32,
    /// Half the body width.
    pub half_width: f32,
}

fn ink([r, g, b, a]: [u8; 4]) -> Ink {
    Ink::Rgba(rgba_unmultiplied(r, g, b, a))
}

/// Append one candle already laid out, in the paint resolved for it: on whole
/// device pixels (`pixels_per_point` maps them to points) where its run placed
/// it, else from its pure geometry.
///
/// The heatmap precedes it; regional FLOW circles, native Tape and ordinary
/// aggression layers follow. Candle body mode and alpha always come from the
/// configured style.
pub fn candle_prims(
    prims: &mut Vec<ScenePrim>,
    laid: &LaidCandle,
    paint: &ResolvedCandlePaint,
    pixels_per_point: f32,
) {
    let geometry = match laid {
        LaidCandle::Pixels(pixels) => return pixel_prims(prims, pixels, paint, pixels_per_point),
        LaidCandle::Geometry(geometry) => geometry,
    };
    let body = [
        geometry.body.left,
        geometry.body.top,
        geometry.body.right,
        geometry.body.bottom,
    ];

    if let Some(wick) = paint.wick {
        let stroke = Stroke {
            width: paint.wick_width,
            ink: ink(wick),
        };
        for segment in [geometry.upper_wick, geometry.lower_wick]
            .into_iter()
            .flatten()
        {
            vertical_segment(prims, segment, stroke);
        }
    }

    let body_width = geometry.body.width();
    let body_height = geometry.body.height();
    let radius = paint
        .corner_radius
        .min(body_width / 2.0)
        .min(body_height / 2.0)
        .max(0.0);
    if let Some(fill) = paint.fill
        && fill[3] > 0
    {
        prims.push(ScenePrim::Rect(body, radius, ink(fill)));
    }

    if paint.outline[3] > 0 {
        // Keep very thick strokes from swallowing candles at the minimum zoom.
        let width = paint
            .outline_width
            .min(body_width.max(0.5))
            .min(body_height.max(0.5));
        let line = Stroke {
            width,
            ink: ink(paint.outline),
        };
        prims.push(ScenePrim::RectStroke(body, radius, line));
    }
}

/// One candle's whole-pixel rectangles, as the time chart draws them.
pub fn pixel_prims(
    prims: &mut Vec<ScenePrim>,
    pixels: &CandlePixels,
    paint: &ResolvedCandlePaint,
    pixels_per_point: f32,
) {
    for (rect, color) in pixels.paints(paint).into_iter().flatten() {
        let rect = rect.in_points(pixels_per_point);
        let bounds = [rect.left, rect.top, rect.right, rect.bottom];
        prims.push(ScenePrim::Rect(bounds, 0.0, ink(color)));
    }
}

fn vertical_segment(prims: &mut Vec<ScenePrim>, segment: VerticalSegment, stroke: Stroke) {
    if segment.length() > 0.0 {
        let line = [[segment.x, segment.top], [segment.x, segment.bottom]];
        prims.push(ScenePrim::Segment(line, stroke));
    }
}
