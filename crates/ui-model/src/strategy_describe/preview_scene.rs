//! Paint list for the strategy-describe historical close preview plot and its
//! buy/sell signal markers.

use quantick_appearance::Token;
use quantick_appearance::scene::{Ink, ScenePrim, Stroke};
use quantick_control_wire::held::Invariant as _;
use quantick_engine::Side;
use rust_decimal::prelude::ToPrimitive;

use super::{HistoricalClose, Marker};

/// Paint list for the preview plot inside `bounds` (`[left, top, right, bottom]`).
/// Returns empty when `history` is empty.
#[must_use]
pub fn plot_scene(
    bounds: [f32; 4],
    history: &[HistoricalClose],
    markers: &[Marker],
    bg: Ink,
    line: Ink,
) -> Vec<ScenePrim> {
    let (Some(first), Some(last)) = (history.first(), history.last()) else {
        return Vec::new();
    };
    let [left, top, right, bottom] = bounds;
    let inner = [left + 7.0, top + 7.0, right - 7.0, bottom - 7.0];
    let inner_w = inner[2] - inner[0];
    let inner_h = inner[3] - inner[1];

    let mut prims = Vec::with_capacity(2 + markers.len());
    prims.push(ScenePrim::Rect(bounds, 3.0, bg));

    let prices: Vec<f64> = history
        .iter()
        .map(|s| s.close.bar.close.to_f64().invariant("a Decimal always converts to f64 (rust_decimal returns Some)"))
        .collect();
    let (low, high) = prices
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), &p| {
            (low.min(p), high.max(p))
        });
    let start = first.close.slot;
    let span = last.close.slot.saturating_sub(start).max(1);

    let points: Vec<[f32; 2]> = history
        .iter()
        .zip(prices)
        .map(|(sample, price)| {
            let x = sample.close.slot.saturating_sub(start) as f32 / span as f32;
            let y = if high > low {
                ((price - low) / (high - low)) as f32
            } else {
                0.5
            };
            [inner[0] + x * inner_w, inner[3] - y * inner_h]
        })
        .collect();

    if points.len() >= 2 {
        prims.push(ScenePrim::Line(
            points.clone(),
            Stroke {
                width: 1.0,
                ink: line,
            },
        ));
    }

    for marker in markers {
        let Ok(at) = history.binary_search_by_key(&marker.slot, |s| s.close.slot) else {
            continue;
        };
        let [tx, ty] = points[at];
        let (dy, token) = match marker.side {
            Side::Buy => (6.0, Token::Buy),
            Side::Sell => (-6.0, Token::Sell),
        };
        prims.push(ScenePrim::Polygon(
            vec![[tx, ty], [tx - 4.0, ty + dy], [tx + 4.0, ty + dy]],
            token.into(),
        ));
    }

    prims
}

#[cfg(test)]
#[path = "preview_scene_tests.rs"]
mod tests;
