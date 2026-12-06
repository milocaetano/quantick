//! The live strip: a narrow column between the chart body and the price
//! gutter showing the forming bar's aggression histogram.
//!
//! Buys grow rightward from the strip's centre, sells leftward, on the bubbles'
//! square-root area rule, normalized by the forming bar's own biggest bucket.
//! The rows and the strip's whole look are decided here, as a scene
//! ([`strip_scene`]); the window only paints it.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use quantick_appearance::color::{PremultipliedRgba, RgbaExt as _};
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

pub use crate::constants::{
    HISTOGRAM_ALPHA, HISTOGRAM_MAX_HALF_FRAC, LIVE_STRIP_WIDTH_PX, STRIP_BORDER_ALPHA,
    STRIP_ROW_INSET_PX, TOUCH_MARKER_STROKE_PX,
};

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
/// spread). With neither a book nor rows the strip says "no book" rather than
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
            text: "no book".to_owned(),
            ink: Ink::Token(Token::TextMuted, 1.0),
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
#[path = "live_strip_tests.rs"]
mod live_strip_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use quantick_engine::Side;
    use std::str::FromStr as _;

    fn dec(value: &str) -> Decimal {
        Decimal::from_str(value).unwrap()
    }

    /// A minimal cluster: only the fields the histogram reads carry data.
    fn cluster(side: Side, bucket: &str, quantity: &str, last_ms: i64) -> AggressionPrimitive {
        AggressionPrimitive {
            agg_id: 1,
            agg_ids: vec![1],
            generation: None,
            side,
            consumed_side: match side {
                Side::Buy => quantick_orderbook::BookSide::Ask,
                Side::Sell => quantick_orderbook::BookSide::Bid,
            },
            quantity: dec(quantity),
            buy_share: match side {
                Side::Buy => 1.0,
                Side::Sell => 0.0,
            },
            live: false,
            price_bucket: dec(bucket),
            price: dec(bucket),
            price_span: Decimal::ONE,
            trade_count: 1,
            first_timestamp_ms: last_ms,
            last_timestamp_ms: last_ms,
            timestamp_quantity: Decimal::from(last_ms) * dec(quantity),
            matched_quantity: Decimal::ZERO,
            buy_quantity: match side {
                Side::Buy => dec(quantity),
                Side::Sell => Decimal::ZERO,
            },
            matched_fraction: 0.0,
            liquidity_event_ids: Vec::new(),
            x: 0.5,
            y: 0.5,
            size: 0.5,
            folded_marks: 0,
        }
    }

    /// The strip reads the forming bar from the candles' marks even when the
    /// candles are hidden, so a tape alone on the pane may not fold those marks
    /// down to the two a pane always keeps.
    #[test]
    fn a_tape_alone_keeps_every_row_of_the_forming_bar() {
        use quantick_engine::{Bar, Trade};
        use quantick_orderflow::config::{DisplayGrouping, HeatmapConfig, LiveLaneStyle};
        use quantick_orderflow::history::LiquidityHistory;
        use quantick_orderflow::projection::{PriceWindow, project_live, project_settled};
        use quantick_orderflow::{BarTimeline, LiveEdge};

        const OPEN_MS: i64 = 15_000;
        const PRICES: u32 = 20;
        let bar = |open_time, close_time| Bar {
            open_time,
            close_time,
            open: dec("100"),
            high: dec("120"),
            low: dec("100"),
            close: dec("100"),
            buy_volume: Decimal::ONE,
            sell_volume: Decimal::ONE,
            trade_count: 2,
        };
        let mut history = LiquidityHistory::new(HeatmapConfig {
            enabled: false,
            show_aggressions: true,
            price_grouping: Decimal::ONE,
            display_grouping: DisplayGrouping::Native,
            bubble_cluster_ms: 0,
            bubble_dust_merge_ms: 0,
            bubble_candle_summary: true,
            max_aggression_primitives: 100,
            live_lane: LiveLaneStyle {
                enabled: true,
                tape_only: true,
                ..LiveLaneStyle::default()
            },
            ..HeatmapConfig::default()
        });
        for row in 0..PRICES {
            history.record_aggression(&Trade {
                agg_id: u64::from(row) + 1,
                timestamp_ms: OPEN_MS + 100 + i64::from(row),
                price: Decimal::from(100 + row),
                quantity: Decimal::ONE,
                side: Side::Buy,
            });
        }
        let closed = [bar(0, 5_000), bar(5_000, 10_000), bar(10_000, OPEN_MS)];
        let timeline = BarTimeline::from_bars(
            0,
            &closed,
            Some(&bar(OPEN_MS, 20_000)),
            Some(LiveEdge {
                now_ms: 20_000,
                window_ms: 5_000,
                reference_ms: 5_000,
                on_newest_bar: true,
            }),
        );
        let prices = PriceWindow::new(dec("95"), dec("125")).unwrap();
        let settled = project_settled(&history, &timeline, prices, None);
        let live = project_live(&history, &timeline, prices, &settled, None);
        let frame = settled.with_live(live, history.config());

        let rows = forming_rows(Some(&frame), Decimal::ONE, Some(OPEN_MS), None);
        assert_eq!(rows.len(), PRICES as usize, "{rows:?}");
        assert_eq!(frame.folded_aggressions, 0, "nothing to fold under budget");
    }

    #[test]
    fn the_histogram_keeps_only_the_forming_bar_and_sums_per_bucket() {
        let clusters = vec![
            // Closed-bar cluster: ended before the forming bar opened.
            cluster(Side::Buy, "100", "50", 900),
            // Forming bar: two buys in one bucket, one sell in another.
            cluster(Side::Buy, "100", "2", 1_100),
            cluster(Side::Buy, "100", "3", 1_200),
            cluster(Side::Sell, "99", "4", 1_150),
        ];
        let rows = aggression_rows(&clusters, 1_000, false, Decimal::ONE);
        assert_eq!(
            rows,
            vec![
                HistogramRow {
                    price_bucket: dec("99"),
                    price_span: Decimal::ONE,
                    buy: Decimal::ZERO,
                    sell: dec("4"),
                },
                HistogramRow {
                    price_bucket: dec("100"),
                    price_span: Decimal::ONE,
                    buy: dec("5"),
                    sell: Decimal::ZERO,
                },
            ]
        );
        // The bar's heaviest single-side bucket sets full width.
        assert_eq!(histogram_reference(&rows), dec("5"));
        assert_eq!(histogram_reference(&[]), Decimal::ZERO);
    }
    /// A summarized frame carries the forming bar's prints twice on purpose —
    /// once on the tape, once inside the bar's pie — so the strip reads the
    /// pies alone. Summing both counted the same contract twice and quietly
    /// lengthened exactly the rows a trader is watching.
    #[test]
    fn a_summarized_frame_is_not_counted_twice() {
        let mut pie = cluster(Side::Buy, "100", "10", 1_500);
        pie.live = false;
        pie.buy_share = 0.6;
        pie.buy_quantity = dec("6");
        let mut tape = cluster(Side::Buy, "100", "6", 1_500);
        tape.live = true;

        let summarized = aggression_rows(&[pie.clone(), tape.clone()], 1_000, true, Decimal::ONE);
        assert_eq!(summarized.len(), 1);
        assert_eq!(
            summarized[0].buy + summarized[0].sell,
            dec("10"),
            "the pie already holds the tape's prints"
        );
        assert_eq!(
            (summarized[0].buy, summarized[0].sell),
            (dec("6"), dec("4")),
            "a two-sided mark is split by its buy share, not dumped on one column"
        );

        // Without the summary the two panes are disjoint, so both are read.
        let raw = aggression_rows(&[pie, tape], 1_000, false, Decimal::ONE);
        assert_eq!(raw[0].buy + raw[0].sell, dec("16"));
    }

    /// The tape clusters at capture resolution and the candles at the display
    /// grouping, so one price arrives as two keys. The strip snaps both to the
    /// frame's own row height or it draws two rows for one price, each sized
    /// against a width that matches neither.
    #[test]
    fn marks_from_both_panes_land_in_one_row() {
        let mut fine = cluster(Side::Buy, "100.03", "2", 1_500);
        fine.live = true;
        let mut coarse = cluster(Side::Buy, "100.00", "3", 1_500);
        coarse.live = false;
        let rows = aggression_rows(&[fine, coarse], 1_000, false, dec("0.04"));
        assert_eq!(rows.len(), 1, "one price, one row");
        assert_eq!(rows[0].price_bucket, dec("100.00"));
        assert_eq!(rows[0].buy, dec("5"));
    }

    /// A pie is split by its exact bought quantity, never by the `f32` share,
    /// which cannot hold a third of a contract.
    #[test]
    fn a_pie_splits_by_its_exact_buy_quantity() {
        let mut pie = cluster(Side::Sell, "100", "3", 1_500);
        pie.buy_quantity = Decimal::ONE;
        pie.buy_share = 0.333_333_34;
        let rows = aggression_rows(&[pie], 1_000, false, Decimal::ONE);
        assert_eq!((rows[0].buy, rows[0].sell), (Decimal::ONE, dec("2")));
    }

    /// A volume dot many ticks tall is filed across its level, the way a
    /// regional fold is: one row spanning the level, never the whole quantity
    /// in the row of its weighted price, where nothing may have traded.
    #[test]
    fn a_volume_dot_is_filed_across_its_level() {
        let mut dot = cluster(Side::Buy, "100", "4", 1_500);
        dot.price_span = dec("5");
        dot.price = dec("102");
        let rows = aggression_rows(&[dot], 1_000, false, Decimal::ONE);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].price_bucket, dec("100"));
        assert_eq!(rows[0].price_span, dec("5"), "the whole level");
        assert_eq!(rows[0].buy, dec("4"));
    }

    /// A footprint's levels become rows on the frame's grouping: two
    /// one-tick levels inside one row sum, each side apart.
    #[test]
    fn a_footprint_is_summed_into_the_frames_rows() {
        let mut ladder = quantick_engine::FootprintBuilder::new(Decimal::ONE, 100);
        for (agg_id, price, quantity, side) in [
            (1, "100", "2", Side::Buy),
            (2, "101", "3", Side::Sell),
            (3, "102", "1", Side::Buy),
        ] {
            ladder.push(&quantick_engine::Trade {
                agg_id,
                timestamp_ms: 1_000,
                price: dec(price),
                quantity: dec(quantity),
                side,
            });
        }
        let rows = footprint_rows(ladder.partial().expect("a ladder"), dec("2"));
        let read: Vec<_> = rows
            .iter()
            .map(|row| (row.price_bucket, row.price_span, row.buy, row.sell))
            .collect();
        assert_eq!(
            read,
            vec![
                (dec("100"), dec("2"), dec("2"), dec("3")),
                (dec("102"), dec("2"), dec("1"), Decimal::ZERO),
            ]
        );
    }
}
