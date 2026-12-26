//! The `book now` column: the size resting in the book this instant, by price.
//!
//! One bar per row of the depth map's own price step, from the left edge, on
//! the bubbles' square-root area rule against the biggest row in the column.
//! Only published levels are drawn. Where a side is known only to a price, a
//! line marks it, the prices past it are shaded, and a last row that may be
//! cut there is left out.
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
use quantick_orderflow::engine::{BookLadder, CaptureStatus};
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

/// How strongly the prices past a side's known end are shaded.
const UNKNOWN_ALPHA: f32 = 0.12;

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
           candles. Longer is bigger, against the biggest row in the column. Prices this book \
           does not reach are shaded",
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

/// One side's rows at `step`, by lower price edge, without the one the side's
/// `known_to` price falls in, since more may rest there past it. Where every
/// level has a row to itself a row is one level, so that one stays, shaded
/// past its known end like the rest.
fn rows(
    levels: &[BookLevel],
    known_to: Option<Decimal>,
    step: Decimal,
) -> BTreeMap<Decimal, Decimal> {
    let row = |price: Decimal| (price / step).floor() * step;
    let mut rows = BTreeMap::new();
    for level in levels {
        *rows.entry(row(level.price())).or_insert(Decimal::ZERO) += level.quantity();
    }
    if let Some(price) = known_to.filter(|_| rows.len() < levels.len()) {
        rows.remove(&row(price));
    }
    rows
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
    let (caption, bars) = match ladder {
        Some(ladder) if step > Decimal::ZERO => bars(inputs, ladder, step),
        _ => (Some("no live book"), Vec::new()),
    };
    if let Some(caption) = caption {
        frame.push(ScenePrim::Text(TextRun {
            at: [f32::midpoint(strip.left, strip.right), strip.top + 10.0],
            text: caption.to_owned(),
            ink: Ink::Token(Token::TextMuted, 0.6),
            align: Align::Centre,
            font: FontRole::ChartLabel,
            size: 10.0,
        }));
    }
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

/// The bars, and what to say where levels rest in view but no whole row does.
fn bars(
    inputs: &ColumnInputs<'_>,
    ladder: &BookLadder,
    step: Decimal,
) -> (Option<&'static str>, Vec<ScenePrim>) {
    // The strip runs down to the time row, beside panes whose heights are not
    // prices; the scale's own rows are.
    let (top, bottom) = inputs.scale.rows();
    let strip = inputs.rect.intersect(FlowRect {
        top,
        bottom,
        ..inputs.rect
    });
    if !strip.is_positive() {
        return (None, Vec::new());
    }
    let left = strip.left + STRIP_ROW_INSET_PX;
    let room = (strip.right - left) * HISTOGRAM_MAX_HALF_FRAC;
    let y = |price: Decimal| inputs.scale.y(price.to_f64().unwrap_or(f64::NAN));
    // Ordered on screen, not by price: an inverted scale turns them over.
    let boxed = |[a, b]: [f32; 2], left: f32, right: f32| {
        let rect = FlowRect {
            left,
            top: a.min(b),
            right,
            bottom: a.max(b),
        }
        .intersect(strip);
        let drawn = a.is_finite() && b.is_finite() && rect.is_positive();
        drawn.then_some([rect.left, rect.top, rect.right, rect.bottom])
    };
    let [bids_to, asks_to] = ladder.known_to;
    // Bids run down the price axis and asks up it, so past a side's end is
    // where a price without bound that way lands.
    let (down, up) = if inputs.scale.is_inverted() {
        (strip.top, strip.bottom)
    } else {
        (strip.bottom, strip.top)
    };
    let sides = [
        (
            BookSide::Bid,
            rows(&ladder.bids, bids_to, step),
            bids_to,
            down,
        ),
        (
            BookSide::Ask,
            rows(&ladder.asks, asks_to, step),
            asks_to,
            up,
        ),
    ];
    let biggest = (sides.iter().flat_map(|(_, rows, ..)| rows.values()))
        .max()
        .copied()
        .unwrap_or_default();
    let muted = |alpha| Ink::Token(Token::TextMuted, alpha);
    let mut prims = Vec::new();
    for (side, rows, known_to, past) in &sides {
        let ink =
            heat_fill_parts(inputs.style, *side, BAR_HEAT, BAR_HEAT).map(|([r, g, b], alpha)| {
                Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b).gamma_multiply(alpha))
            });
        for (price, size) in rows {
            let share = normalized_area_size(*size, biggest);
            let bar = boxed([y(price + step), y(*price)], left, left + share * room);
            prims.extend(
                ink.zip(bar)
                    .map(|(ink, bar)| ScenePrim::Rect(bar, 0.0, ink)),
            );
        }
        let Some(end) = known_to.map(y).filter(|end| end.is_finite()) else {
            continue;
        };
        // An end off the strip leaves all of it unknown, or none.
        let from = end.clamp(strip.top, strip.bottom);
        let unknown = boxed([from, *past], strip.left, strip.right);
        prims.extend(unknown.map(|area| ScenePrim::Rect(area, 0.0, muted(UNKNOWN_ALPHA))));
        if (strip.top..=strip.bottom).contains(&end) {
            prims.push(ScenePrim::Dashed(
                vec![[left, end], [strip.right, end]],
                Stroke {
                    width: 1.0,
                    ink: muted(STRIP_BORDER_ALPHA),
                },
                3.0,
                3.0,
            ));
        }
    }
    let levels = !ladder.bids.is_empty() || !ladder.asks.is_empty();
    let caption = (biggest.is_zero() && levels).then_some("zoom in to read");
    (caption, prims)
}

#[cfg(test)]
#[path = "book_now_tests.rs"]
mod tests;
