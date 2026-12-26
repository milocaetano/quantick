//! The `candle` column, the live strip: the forming bar's aggression histogram.
//!
//! Buys grow rightward from the strip's centre, sells leftward, on the bubbles'
//! square-root area rule, normalized by the forming bar's own biggest bucket.
//! The rows and the strip's whole look are decided here, as a scene
//! ([`strip_scene`]); the window only paints it.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use quantick_appearance::color::PremultipliedRgba;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, Token};
use quantick_engine::BarFootprint;
use quantick_orderflow::config::theme::ThemeBubbleRgb;
use quantick_orderflow::projection::{
    AggressionPrimitive, HeatmapProjection, normalized_area_size,
};

use crate::flow_geometry::FlowRect;
use crate::geometry::PriceScale;
use crate::indicator_scene::SceneLayer;

use super::{ColumnFacts, ColumnInputs, SideColumn};

pub use crate::constants::{
    HISTOGRAM_ALPHA, HISTOGRAM_MAX_HALF_FRAC, LIVE_STRIP_WIDTH_PX, STRIP_BORDER_ALPHA,
    STRIP_ROW_INSET_PX, TOUCH_MARKER_STROKE_PX,
};

/// The live strip under its built-in layer, so a saved switch and the layer
/// menu's "live strip" row keep meaning it.
pub(super) const COLUMN: SideColumn = SideColumn {
    layer: quantick_layers::ChartLayer::LiveStrip,
    name: "candle",
    width_px: LIVE_STRIP_WIDTH_PX,
    scene,
};

fn scene(inputs: &ColumnInputs<'_>) -> [SceneLayer; 2] {
    let published = inputs.facts.published;
    strip_scene(&StripInputs {
        strip: inputs.rect,
        scale: inputs.scale,
        background: inputs.background,
        colors: inputs.colors,
        rows: &rows(&inputs.facts),
        bucket_width: published.frame.as_deref().map_or_else(
            || published.base_price_grouping,
            |frame| frame.projection.effective_grouping.bucket_width,
        ),
        book: published.ladder.as_deref().map(|ladder| Touch {
            best_bid: ladder.best_bid.map(|level| level.price()),
            best_ask: ladder.best_ask.map(|level| level.price()),
        }),
    })
}

/// The forming bar's rows this frame: see [`forming_rows`].
#[must_use]
pub fn rows(facts: &ColumnFacts<'_>) -> Vec<HistogramRow> {
    let footprint = facts.forming.filter(|_| facts.native_tape);
    let grouping = facts.published.base_price_grouping;
    forming_rows(facts.frame, grouping, facts.bar_open_ms, footprint)
}

/// One histogram row: the forming bar's aggression at one price bucket,
/// both sides together because the drawing mirrors them around one centre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistogramRow {
    /// Inclusive lower price edge, in the projection's own bucket space.
    pub price_bucket: Decimal,
    /// Price height the row covers from its lower edge — the widest span any
    /// contributing mark declared, so a four-row region's quantity is never drawn
    /// as one row's bar.
    pub price_span: Decimal,
    /// Summed buy-aggression quantity in the bucket.
    pub buy: Decimal,
    /// Summed sell-aggression quantity in the bucket.
    pub sell: Decimal,
}

/// Split one mark's quantity into the two sides it actually carries, by its
/// exact bought quantity: a pie's `f32` share cannot hold a third of a contract.
fn split_by_side(cluster: &AggressionPrimitive) -> (Decimal, Decimal) {
    let buy = cluster.buy_quantity.clamp(Decimal::ZERO, cluster.quantity);
    (buy, cluster.quantity - buy)
}

/// Sum the forming bar's aggression clusters per price bucket. `bar_open_ms`
/// is the forming bar's open time: clusters that ended before it belong to
/// closed bars and are dropped, which is the whole "resets on close" rule.
/// Ascending bucket order, deterministic.
///
/// When `summarized`, the candle marks are bar summaries that carry a tape-window
/// print twice, so only the pies are read. Every mark is snapped to `grouping`,
/// the frame's row height, so one price never arrives as two rows; a mark
/// spanning several rows is one row over its whole range.
pub fn aggression_rows(
    aggressions: &[AggressionPrimitive],
    bar_open_ms: i64,
    summarized: bool,
    grouping: Decimal,
) -> Vec<HistogramRow> {
    let mut buckets: std::collections::BTreeMap<Decimal, (Decimal, Decimal, Decimal)> =
        std::collections::BTreeMap::new();
    let width = if grouping > Decimal::ZERO {
        grouping
    } else {
        Decimal::ONE
    };
    for cluster in aggressions {
        if cluster.last_timestamp_ms < bar_open_ms {
            continue;
        }
        if summarized && cluster.live {
            continue;
        }
        let row = (cluster.price_bucket / width).floor() * width;
        let entry = buckets
            .entry(row)
            .or_insert((Decimal::ZERO, Decimal::ZERO, Decimal::ZERO));
        // A summary mark carries both sides at once, and its `side` is only
        // the dominant one. Reading that as "all of it was buying" puts a
        // whole bar's volume in one column of a mirrored histogram.
        let (buy, sell) = split_by_side(cluster);
        entry.0 += buy;
        entry.1 += sell;
        entry.2 = entry.2.max(cluster.price_span.max(width));
    }
    buckets
        .into_iter()
        .map(|(price_bucket, (buy, sell, price_span))| HistogramRow {
            price_bucket,
            price_span,
            buy,
            sell,
        })
        .collect()
}

/// The live strip's rows: the forming bar's aggression per price.
/// `bar_open_ms` is the forming bar's open (`None` hides the histogram);
/// `grouping` the row height when no frame is published.
/// `footprint` is the forming candle's ladder when the candles key no mark of
/// their own (beside a native tape), and the rows are read from it; otherwise
/// the frame's marks hold the forming bar.
#[must_use]
pub fn forming_rows(
    frame: Option<&HeatmapProjection>,
    grouping: Decimal,
    bar_open_ms: Option<i64>,
    footprint: Option<&BarFootprint>,
) -> Vec<HistogramRow> {
    let Some(open_ms) = bar_open_ms else {
        return Vec::new();
    };
    let grouping = frame.map_or(grouping, |frame| frame.effective_grouping.bucket_width);
    match (footprint, frame) {
        (Some(ladder), _) => footprint_rows(ladder, grouping),
        (None, Some(frame)) => aggression_rows(
            &frame.aggressions,
            open_ms,
            frame.candles_hold_every_print(),
            grouping,
        ),
        (None, None) => Vec::new(),
    }
}

/// The forming bar's histogram from its footprint, for a pane whose candles
/// key no aggression mark of their own (beside a native tape). Each ladder level
/// is snapped to `grouping` like a mark; a level wider than a row covers its
/// whole width. Ascending bucket order, deterministic.
#[must_use]
pub fn footprint_rows(ladder: &BarFootprint, grouping: Decimal) -> Vec<HistogramRow> {
    let width = if grouping > Decimal::ZERO {
        grouping
    } else {
        Decimal::ONE
    };
    let span = ladder.group().max(width);
    let mut buckets: std::collections::BTreeMap<Decimal, (Decimal, Decimal)> =
        std::collections::BTreeMap::new();
    for (bucket, level) in ladder.levels() {
        let row = (ladder.bucket_price(*bucket) / width).floor() * width;
        let entry = buckets.entry(row).or_insert((Decimal::ZERO, Decimal::ZERO));
        entry.0 += level.buy;
        entry.1 += level.sell;
    }
    buckets
        .into_iter()
        .filter(|(_, (buy, sell))| *buy > Decimal::ZERO || *sell > Decimal::ZERO)
        .map(|(price_bucket, (buy, sell))| HistogramRow {
            price_bucket,
            price_span: span,
            buy,
            sell,
        })
        .collect()
}

/// Full-width reference for the histogram: the forming bar's own biggest
/// single-side bucket, so the bar's heaviest price level always reaches full width.
pub fn histogram_reference(rows: &[HistogramRow]) -> Decimal {
    rows.iter()
        .map(|row| row.buy.max(row.sell))
        .max()
        .unwrap_or(Decimal::ZERO)
}

/// The published book's touch the strip marks; a side with no price draws
/// no line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Touch {
    pub best_bid: Option<Decimal>,
    pub best_ask: Option<Decimal>,
}

/// Everything one strip is laid out from, read before the build.
pub struct StripInputs<'a> {
    pub strip: FlowRect,
    /// The chart's own price scale, so the rows line up 1:1 with the chart.
    pub scale: &'a PriceScale,
    pub background: PremultipliedRgba,
    /// The bubbles' buy and sell colours.
    pub colors: ThemeBubbleRgb,
    /// The forming bar's rows ([`forming_rows`]); empty hides the histogram.
    pub rows: &'a [HistogramRow],
    /// Row height for a row that declares no span (older projections).
    pub bucket_width: Decimal,
    /// `None` when no book is published.
    pub book: Option<Touch>,
}

/// The live strip as a scene: the forming bar's aggression histogram, buys
/// growing rightward from the centre and sells leftward, on the bubbles'
/// square-root area rule normalized by the bar itself, so it resets on bar
/// close. The book contributes only the best bid/ask touch lines (the real
/// spread). With neither a book nor rows the strip says "no book yet" rather than
/// show an empty column that reads as "no liquidity".
///
/// Two layers: the frame (background, left border, the empty caption) under
/// the painter's own clip, so the border's left half is not cut away, then
/// the rows and touch lines cut at the strip.
#[must_use]
pub fn strip_scene(inputs: &StripInputs<'_>) -> [SceneLayer; 2] {
    let strip = inputs.strip;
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
    if inputs.book.is_none() && inputs.rows.is_empty() {
        frame.push(ScenePrim::Text(TextRun {
            at: [f32::midpoint(strip.left, strip.right), strip.top + 10.0],
            text: "no book yet".to_owned(),
            ink: Ink::Token(Token::TextMuted, 0.6),
            align: Align::Centre,
            font: FontRole::ChartLabel,
            size: 10.0,
        }));
    }
    let mut rows = histogram_rects(inputs);
    // Touch markers last, readable over the rows.
    if let Some(book) = inputs.book {
        let rows_left = strip.left + STRIP_ROW_INSET_PX;
        for (price, [r, g, b]) in [
            (book.best_ask, inputs.colors.sell),
            (book.best_bid, inputs.colors.buy),
        ] {
            let Some(price) = price.and_then(|price| price.to_f64()) else {
                continue;
            };
            let y = inputs.scale.y(price);
            if y.is_finite() {
                rows.push(ScenePrim::Segment(
                    [[rows_left, y], [strip.right, y]],
                    Stroke {
                        width: TOUCH_MARKER_STROKE_PX,
                        ink: Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b)),
                    },
                ));
            }
        }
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
            prims: rows,
        },
    ]
}

/// The mirrored histogram's boxes, each cut to the strip.
fn histogram_rects(inputs: &StripInputs<'_>) -> Vec<ScenePrim> {
    let strip = inputs.strip;
    let rows_left = strip.left + STRIP_ROW_INSET_PX;
    let reference = histogram_reference(inputs.rows);
    let centre_x = f32::midpoint(rows_left, strip.right);
    let half_width = (strip.right - rows_left) / 2.0 * HISTOGRAM_MAX_HALF_FRAC;
    let fill = |[r, g, b]: [u8; 3]| {
        Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b).gamma_multiply(HISTOGRAM_ALPHA))
    };
    let (buy_fill, sell_fill) = (fill(inputs.colors.buy), fill(inputs.colors.sell));
    let mut prims = Vec::new();
    let mut push = |left: f32, top: f32, right: f32, bottom: f32, ink: Ink| {
        let rect = FlowRect {
            left,
            top,
            right,
            bottom,
        }
        .intersect(strip);
        if rect.is_positive() {
            prims.push(ScenePrim::Rect(
                [rect.left, rect.top, rect.right, rect.bottom],
                0.0,
                ink,
            ));
        }
    };
    for row in inputs.rows {
        // A plain row is one bucket tall; a regional mark declares the
        // whole region it covers. Zero-span marks fall back to the bucket.
        let row_span = if row.price_span > Decimal::ZERO {
            row.price_span
        } else {
            inputs.bucket_width
        };
        // Ordered on screen, not by price: on an inverted scale the row's
        // higher edge is the lower pixel.
        let price_y = |price: Decimal| inputs.scale.y(price.to_f64().unwrap_or(f64::NAN));
        let (a, b) = (
            price_y(row.price_bucket + row_span),
            price_y(row.price_bucket),
        );
        if !a.is_finite() || !b.is_finite() {
            continue;
        }
        let (top, bottom) = (a.min(b), a.max(b));
        let buy_extent = normalized_area_size(row.buy, reference) * half_width;
        if buy_extent > 0.0 {
            push(centre_x, top, centre_x + buy_extent, bottom, buy_fill);
        }
        let sell_extent = normalized_area_size(row.sell, reference) * half_width;
        if sell_extent > 0.0 {
            push(centre_x - sell_extent, top, centre_x, bottom, sell_fill);
        }
    }
    prims
}

#[cfg(test)]
#[path = "candle_tests.rs"]
mod candle_tests;

#[cfg(test)]
#[path = "candle_marks_tests.rs"]
mod candle_marks_tests;
