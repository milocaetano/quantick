//! The appearance window's live preview as a paint list: the canvas with its
//! grids, a few liquidity bands that show transparency, one rising and one
//! falling candle, and two aggression bubbles on top, as on the real chart.
//!
//! The preview paints in a chart surface's palette, so every colour is
//! resolved to bytes here. Coordinates are the window's own; the painter
//! blits at the origin.

use quantick_appearance::color::{rgba_unmultiplied, with_opacity};
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_appearance::{ResolvedTheme, Token};

use crate::candle_pixels::{CandleYs, lone_candle};
use crate::candle_scene::pixel_prims;
use crate::style::{ChartStyle, ResolvedCandlePaint};

/// How tall the preview is, in points.
pub const PREVIEW_HEIGHT_PX: f32 = 112.0;
/// How wide the preview's candle bodies are drawn, in points.
const PREVIEW_BODY_PT: f32 = 30.0;
/// The liquidity bands' opacities, top down.
const BAND_ALPHAS: [u8; 4] = [36, 54, 78, 48];

fn ink([r, g, b, a]: [u8; 4]) -> Ink {
    Ink::Rgba(rgba_unmultiplied(r, g, b, a))
}

/// The renderer's `lerp` across `[from, to]`.
fn lerp(from: f32, to: f32, t: f32) -> f32 {
    (1.0 - t) * from + t * to
}

/// The preview of `style` in `rect` (`[left, top, right, bottom]`), in
/// `theme`'s colours where the style leaves one unset. On whole device
/// pixels at `pixels_per_point` when given, as the time chart draws them;
/// else from the candles' pure geometry, as the flow surfaces do.
#[must_use]
pub fn preview_scene(
    rect: [f32; 4],
    style: &ChartStyle,
    theme: &ResolvedTheme,
    pixels_per_point: Option<f32>,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let colour = |token| Ink::Rgba(theme.color(token));
    let background = if style.canvas.background_enabled {
        ink(style.canvas.background_rgba())
    } else {
        colour(Token::CandlePreviewBackground)
    };
    let mut prims = vec![ScenePrim::Rect(rect, 4.0, background)];
    if let Some(grid) = style.canvas.grid_rgba() {
        let line = Stroke {
            width: 1.0,
            ink: ink(grid),
        };
        for fraction in [0.25_f32, 0.5, 0.75] {
            let y = lerp(top, bottom, fraction);
            prims.push(ScenePrim::Segment([[left, y], [right, y]], line));
        }
    }
    if let Some(grid) = style.canvas.time_grid_rgba() {
        let line = Stroke {
            width: 1.0,
            ink: ink(grid),
        };
        for fraction in [0.2_f32, 0.4, 0.6, 0.8] {
            let x = lerp(left, right, fraction);
            prims.push(ScenePrim::Segment([[x, top], [x, bottom]], line));
        }
    }
    let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
    for (index, alpha) in BAND_ALPHAS.into_iter().enumerate() {
        let y = top + 22.0 + index as f32 * 19.0;
        let side = |token| Stroke {
            width: 2.0,
            ink: Ink::Rgba(with_opacity(theme.color(token), alpha)),
        };
        let bid = [[left + 12.0, y], [middle[0] - 6.0, y]];
        prims.push(ScenePrim::Segment(bid, side(Token::CandlePreviewBid)));
        let ask = [[middle[0] + 6.0, y], [right - 12.0, y]];
        prims.push(ScenePrim::Segment(ask, side(Token::CandlePreviewAsk)));
    }
    let width = right - left;
    let rising = CandleYs::new(top + 17.0, top + 41.0, bottom - 35.0, bottom - 14.0);
    let paint = style.candles.resolved(true, false);
    candle(
        &mut prims,
        left + width * 0.36,
        rising,
        &paint,
        pixels_per_point,
    );
    let falling = CandleYs::new(top + 14.0, top + 34.0, bottom - 29.0, bottom - 12.0);
    let paint = style.candles.resolved(false, true);
    candle(
        &mut prims,
        left + width * 0.64,
        falling,
        &paint,
        pixels_per_point,
    );
    // Aggression bubbles remain the top layer, mirroring the real chart.
    let buy = [left + width * 0.43, middle[1]];
    prims.push(ScenePrim::Circle(buy, 5.0, colour(Token::CandlePreviewBuy)));
    let sell = [left + width * 0.69, middle[1] + 8.0];
    prims.push(ScenePrim::Circle(
        sell,
        6.0,
        colour(Token::CandlePreviewSell),
    ));
    prims
}

/// One preview candle centred at `x`.
fn candle(
    prims: &mut Vec<ScenePrim>,
    x: f32,
    ys: CandleYs,
    paint: &ResolvedCandlePaint,
    pixels_per_point: Option<f32>,
) {
    if let Some(ppp) = pixels_per_point {
        let pixels = lone_candle(x, ys, PREVIEW_BODY_PT, ppp, paint);
        return pixel_prims(prims, &pixels, paint, ppp);
    }
    let CandleYs {
        high,
        body_top,
        body_bottom,
        low,
    } = ys;
    if let Some(wick) = paint.wick {
        let line = Stroke {
            width: paint.wick_width,
            ink: ink(wick),
        };
        prims.push(ScenePrim::Segment([[x, high], [x, body_top]], line));
        prims.push(ScenePrim::Segment([[x, body_bottom], [x, low]], line));
    }
    let half = PREVIEW_BODY_PT / 2.0;
    let body = [x - half, body_top, x + half, body_bottom];
    let radius = paint
        .corner_radius
        .min((body[2] - body[0]) / 2.0)
        .min((body[3] - body[1]) / 2.0);
    if let Some(fill) = paint.fill
        && fill[3] > 0
    {
        prims.push(ScenePrim::Rect(body, radius, ink(fill)));
    }
    if paint.outline[3] > 0 {
        let line = Stroke {
            width: paint.outline_width,
            ink: ink(paint.outline),
        };
        prims.push(ScenePrim::RectStroke(body, radius, line));
    }
}

#[cfg(test)]
#[path = "candle_preview_scene/golden_tests.rs"]
mod golden_tests;
