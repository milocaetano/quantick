//! One bar as scene prims: the body, the wick, the slot they occupy, the
//! depth-clearing plate, the lit-flow casing plate and the candle-aggression
//! summary dots.

use quantick_appearance::color::{PremultipliedRgba, RgbaExt as _, rgba_unmultiplied};
use quantick_appearance::scene::{Ink, Mesh, ScenePrim, Stroke};
use quantick_appearance::{ResolvedTheme, Token};
use quantick_orderflow::config::painting::PIE_START_ANGLE;
use quantick_orderflow::projection::CandleDot;
use rust_decimal::prelude::ToPrimitive as _;

use crate::candle_casing::{LaidCandle, bar_casing};
use crate::candle_pixels::CandlePixels;
use crate::flow_scene::bubble::{SphereShading, add_shaded_sector};
use crate::geometry::{PriceScale, VerticalSegment};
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

/// One bar's depth-clearing plate behind its body and wicks.
#[must_use]
pub fn clear_bar_prim(
    xc: f32,
    half_width: f32,
    (top, bottom): (f32, f32),
    background: PremultipliedRgba,
) -> ScenePrim {
    ScenePrim::Rect(
        [xc - half_width, top, xc + half_width, bottom],
        0.0,
        Ink::Rgba(background),
    )
}

/// Append one candle's casing plates, painted under the candles on lit flow
/// panes so heat never touches a body or wick.
pub fn casing_prims(
    prims: &mut Vec<ScenePrim>,
    laid: &LaidCandle,
    xc: f32,
    paint: &ResolvedCandlePaint,
    casing: (f32, f32),
) {
    let ink = Ink::from(Token::Casing);
    for plate in bar_casing(laid, xc, paint, casing).into_iter().flatten() {
        let bounds = [plate.left, plate.top, plate.right, plate.bottom];
        prims.push(ScenePrim::Rect(bounds, 0.0, ink));
    }
}

/// One quiet, opt-in weighted-price dot per candle (or candle group):
/// single-sided dots paint as circles and two-sided dots share one flat pie
/// mesh painted after them.
#[must_use]
pub fn candle_aggression_prims(
    marks: &[CandleDot],
    scale: &PriceScale,
    x_center: impl Fn(usize) -> f32,
    theme: &ResolvedTheme,
    opacity: f32,
) -> Vec<ScenePrim> {
    let buy = theme.color(Token::Buy).gamma_multiply(opacity);
    let sell = theme.color(Token::Sell).gamma_multiply(opacity);
    let mut prims = Vec::new();
    let mut mesh = Mesh::default();
    for dot in marks {
        let Some(price) = dot.price.to_f64() else {
            continue;
        };
        // The group's centre: its first and last candle, halfway.
        let x = (x_center(dot.slot) + x_center(dot.last_slot)) / 2.0;
        let center = [x, scale.y(price)];
        if dot.buy_quantity.is_zero() || dot.sell_quantity.is_zero() {
            let color = if dot.buy_quantity.is_zero() {
                sell
            } else {
                buy
            };
            prims.push(ScenePrim::Circle(center, dot.radius_px, Ink::Rgba(color)));
        } else {
            let total = dot.buy_quantity.saturating_add(dot.sell_quantity);
            let share = dot
                .buy_quantity
                .checked_div(total)
                .and_then(|ratio| ratio.to_f32())
                .unwrap_or(0.5);
            let sweep = share * std::f32::consts::TAU;
            add_shaded_sector(
                &mut mesh,
                center,
                dot.radius_px,
                PIE_START_ANGLE,
                sweep,
                SphereShading::flat(buy),
            );
            add_shaded_sector(
                &mut mesh,
                center,
                dot.radius_px,
                PIE_START_ANGLE + sweep,
                std::f32::consts::TAU - sweep,
                SphereShading::flat(sell),
            );
        }
    }
    if !mesh.vertices.is_empty() {
        prims.push(ScenePrim::Mesh(mesh));
    }
    prims
}

#[cfg(test)]
#[path = "candle_scene/golden_tests.rs"]
mod golden_tests;
