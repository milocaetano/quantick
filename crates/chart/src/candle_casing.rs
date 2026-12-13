//! The plate a candle sits on where its surface cases candles: the lit flow
//! pane lays each one on a white plate so the heat under it never touches the
//! body or the wick. A surface without a casing width draws no plate.
use crate::candle_pixels::CandlePixels;
use crate::geometry::{CandleGeometry, PixelRect, VerticalSegment};
use crate::style::ResolvedCandlePaint;

/// The wick's plate reaches this far either side of the wick beyond the width.
const WICK_PLATE_EXTRA_PX: f32 = 0.5;

/// The two plates under a candle of this geometry, centred on `xc`: the body
/// grown by `width` on every side, then the wick's span from high to low,
/// grown by `width` at both ends.
#[must_use]
pub fn candle_casing(geometry: &CandleGeometry, xc: f32, width: f32) -> [PixelRect; 2] {
    let body = geometry.body;
    let top = geometry.upper_wick.map_or(body.top, |wick| wick.top);
    let bottom = geometry.lower_wick.map_or(body.bottom, |wick| wick.bottom);
    let half = width + WICK_PLATE_EXTRA_PX;
    [
        PixelRect {
            left: body.left - width,
            right: body.right + width,
            top: body.top - width,
            bottom: body.bottom + width,
        },
        PixelRect {
            left: xc - half,
            right: xc + half,
            top: top - width,
            bottom: bottom + width,
        },
    ]
}

/// Where a candle was laid out: on its run's whole device pixels, or where
/// its geometry falls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LaidCandle {
    Pixels(CandlePixels),
    Geometry(CandleGeometry),
}

/// The plates under a candle laid out as `laid`, centred on `xc`, `width`
/// wide: on whole pixels a plate hugs the snapped body and wick. The wick's
/// plate is `None` where `paint` draws no wick.
#[must_use]
pub fn bar_casing(
    laid: &LaidCandle,
    xc: f32,
    paint: &ResolvedCandlePaint,
    (pixels_per_point, width): (f32, f32),
) -> [Option<PixelRect>; 2] {
    let [body, wick] = match laid {
        LaidCandle::Pixels(pixels) => pixel_casing(pixels, pixels_per_point, width),
        LaidCandle::Geometry(geometry) => candle_casing(geometry, xc, width),
    };
    let wick_shows = paint.wick.is_some_and(|[.., alpha]| alpha > 0);
    [Some(body), wick_shows.then_some(wick)]
}

/// The plates under a whole-pixel candle, from the very pixels its run placed.
fn pixel_casing(pixels: &CandlePixels, pixels_per_point: f32, width: f32) -> [PixelRect; 2] {
    let body = pixels.body.in_points(pixels_per_point);
    let [upper, lower] = [pixels.upper_wick, pixels.lower_wick]
        .map(|wick| wick.map(|wick| wick.in_points(pixels_per_point)));
    let column = upper.or(lower).unwrap_or(body);
    let xc = (column.left + column.right) / 2.0;
    let segment = |wick: PixelRect| VerticalSegment {
        x: xc,
        top: wick.top,
        bottom: wick.bottom,
    };
    let geometry = CandleGeometry {
        body,
        upper_wick: upper.map(segment),
        lower_wick: lower.map(segment),
    };
    candle_casing(&geometry, xc, width)
}

#[cfg(test)]
#[path = "candle_casing_tests.rs"]
mod candle_casing_tests;
