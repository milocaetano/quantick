//! The `book now` column: the size resting in the book this instant, by price.
//!
//! One bar per row of the depth map's own price step, from the left edge, on
//! the bubbles' square-root area rule against the biggest row in the column.
//! Only published levels are drawn. Where a side reached the most levels the
//! published ladder carries, its last row may be cut, so it is left out and a
//! line marks where the reading ends.
use std::collections::BTreeMap;

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, Token};
use quantick_layers::{
    ChartLayer, LayerDescriptor, LayerScope, LayerSource, Persistence, Requirement,
};
use quantick_orderbook::{BookLevel, BookSide};
use quantick_orderflow::config::theme::heat_fill_parts;
use quantick_orderflow::engine::{BookLadder, CaptureStatus, LADDER_LEVELS_PER_SIDE};
use quantick_orderflow::projection::normalized_area_size;

use super::{ColumnInputs, SideColumn};
use crate::constants::{HISTOGRAM_MAX_HALF_FRAC, STRIP_BORDER_ALPHA, STRIP_ROW_INSET_PX};
use crate::flow_geometry::FlowRect;
use crate::indicator_scene::SceneLayer;

/// Width of the column, in pixels.
const BOOK_NOW_WIDTH_PX: f32 = 72.0;

/// The one step of the depth map's ramp every bar wears. Length alone says size
/// here: a second colour scale beside the map's would disagree with it.
const BAR_HEAT: f32 = 0.45;

pub(super) const COLUMN: SideColumn = SideColumn {
    layer: ChartLayer(&LAYER),
    name: "book now",
    width_px: BOOK_NOW_WIDTH_PX,
    scene,
};

const LAYER: LayerDescriptor = LayerDescriptor {
    id: "column_book_now",
    label: "book now",
    hint: "the size resting in the order book this instant, by price, as bars beside the \
           candles. Longer is bigger, against the biggest row in the column",
    source: LayerSource::Local,
    scope: LayerScope::FlowPane,
    persistence: Persistence::Layers,
    requirement: Requirement::Book,
    on_tape: false,
    needs_tape: false,
    needs_depth: true,
    capture_gates_visibility: false,
    default_on: false,
    projection_demand: false,
};

/// One side's rows at `step`, by lower price edge, and the price its reading
/// ends at when it holds as many levels as a ladder carries.
fn rows(levels: &[BookLevel], step: Decimal) -> (BTreeMap<Decimal, Decimal>, Option<Decimal>) {
    let row = |price: Decimal| (price / step).floor() * step;
    let mut rows = BTreeMap::new();
    for level in levels {
        *rows.entry(row(level.price())).or_insert(Decimal::ZERO) += level.quantity();
    }
    let cut = levels
        .last()
        .filter(|_| levels.len() >= LADDER_LEVELS_PER_SIDE);
    let end = cut.map(|level| level.price());
    if let Some(price) = end {
        rows.remove(&row(price));
    }
    (rows, end)
}

fn scene(inputs: &ColumnInputs<'_>) -> [SceneLayer; 2] {
    let published = inputs.facts.published;
    let live = matches!(published.status, CaptureStatus::Live { .. });
    let ladder = published.ladder.as_deref().filter(|_| live);
    let step = inputs
        .facts
        .frame
        .map_or(published.base_price_grouping, |frame| {
            frame.effective_grouping.bucket_width
        });
    let strip = inputs.rect;
    let mut frame = vec![
        ScenePrim::Rect(
            [strip.left, strip.top, strip.right, strip.bottom],
            0.0,
            Ink::Rgba(inputs.background),
        ),
        ScenePrim::Segment(
            [[strip.left, strip.top], [strip.left, strip.bottom]],
            Stroke {
                width: 1.0,
                ink: Ink::Token(Token::TextMuted, STRIP_BORDER_ALPHA),
            },
        ),
    ];
    if ladder.is_none() {
        frame.push(ScenePrim::Text(TextRun {
            at: [f32::midpoint(strip.left, strip.right), strip.top + 10.0],
            text: "no live book".to_owned(),
            ink: Ink::Token(Token::TextMuted, 0.6),
            align: Align::Centre,
            font: FontRole::ChartLabel,
            size: 10.0,
        }));
    }
    let bars = ladder
        .filter(|_| step > Decimal::ZERO)
        .map_or_else(Vec::new, |ladder| bars(inputs, ladder, step));
    [
        SceneLayer {
            clip: None,
            axes: false,
            prims: frame,
        },
        SceneLayer {
            clip: Some(strip),
            axes: false,
            prims: bars,
        },
    ]
}

fn bars(inputs: &ColumnInputs<'_>, ladder: &BookLadder, step: Decimal) -> Vec<ScenePrim> {
    let strip = inputs.rect;
    let left = strip.left + STRIP_ROW_INSET_PX;
    let room = (strip.right - left) * HISTOGRAM_MAX_HALF_FRAC;
    let y = |price: Decimal| inputs.scale.y(price.to_f64().unwrap_or(f64::NAN));
    let sides = [
        (BookSide::Bid, rows(&ladder.bids, step)),
        (BookSide::Ask, rows(&ladder.asks, step)),
    ];
    let biggest = (sides.iter().flat_map(|(_, (rows, _))| rows.values()))
        .max()
        .copied()
        .unwrap_or_default();
    let mut prims = Vec::new();
    for (side, (rows, end)) in &sides {
        let ink =
            heat_fill_parts(inputs.style, *side, BAR_HEAT, BAR_HEAT).map(|([r, g, b], alpha)| {
                Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b).gamma_multiply(alpha))
            });
        for (price, size) in rows {
            let share = normalized_area_size(*size, biggest);
            // Ordered on screen, not by price: an inverted scale turns them over.
            let (a, b) = (y(price + step), y(*price));
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            let bar = FlowRect {
                left,
                top: a.min(b),
                right: left + share * room,
                bottom: a.max(b),
            }
            .intersect(strip);
            if let Some(ink) = ink.filter(|_| bar.is_positive()) {
                let bounds = [bar.left, bar.top, bar.right, bar.bottom];
                prims.push(ScenePrim::Rect(bounds, 0.0, ink));
            }
        }
        if let Some(end) = end.map(y).filter(|end| end.is_finite()) {
            prims.push(ScenePrim::Dashed(
                vec![[left, end], [strip.right, end]],
                Stroke {
                    width: 1.0,
                    ink: Ink::Token(Token::TextMuted, STRIP_BORDER_ALPHA),
                },
                3.0,
                3.0,
            ));
        }
    }
    prims
}

#[cfg(test)]
#[path = "book_now_tests.rs"]
mod tests;
