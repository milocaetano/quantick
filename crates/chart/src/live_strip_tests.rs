//! The live strip's scene: what [`strip_scene`] lays out for one strip.

use super::*;
use crate::geometry::PriceScale;
use quantick_appearance::scene::{Align, Ink, ScenePrim};
use quantick_appearance::{FontRole, Token};

const BUY: [u8; 3] = [10, 200, 30];
const SELL: [u8; 3] = [220, 20, 40];

fn strip() -> FlowRect {
    FlowRect {
        left: 0.0,
        top: 0.0,
        right: 84.0,
        bottom: 400.0,
    }
}

fn scale() -> PriceScale {
    PriceScale::from_range(95.0, 105.0, 0.0, 400.0)
}

fn row(bucket: i64, buy: i64, sell: i64) -> HistogramRow {
    HistogramRow {
        price_bucket: Decimal::from(bucket),
        price_span: Decimal::ONE,
        buy: Decimal::from(buy),
        sell: Decimal::from(sell),
    }
}

fn colors() -> ThemeBubbleRgb {
    ThemeBubbleRgb {
        buy: BUY,
        sell: SELL,
        front: [0, 0, 0],
        text: [255, 255, 255],
    }
}

fn scene(scale: &PriceScale, rows: &[HistogramRow], book: Option<Touch>) -> [SceneLayer; 2] {
    strip_scene(&StripInputs {
        strip: strip(),
        scale,
        background: PremultipliedRgba::from_rgb(1, 2, 3),
        colors: colors(),
        rows,
        bucket_width: Decimal::ONE,
        book,
    })
}

fn rects(layer: &SceneLayer) -> Vec<([f32; 4], Ink)> {
    layer
        .prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Rect(bounds, _, ink) => Some((*bounds, *ink)),
            _ => None,
        })
        .collect()
}

fn segments(layer: &SceneLayer) -> Vec<([[f32; 2]; 2], f32, Ink)> {
    layer
        .prims
        .iter()
        .filter_map(|prim| match prim {
            ScenePrim::Segment(points, stroke) => Some((*points, stroke.width, stroke.ink)),
            _ => None,
        })
        .collect()
}

fn texts(layers: &[SceneLayer]) -> Vec<String> {
    layers
        .iter()
        .flat_map(|layer| &layer.prims)
        .filter_map(|prim| match prim {
            ScenePrim::Text(run) => Some(run.text.clone()),
            _ => None,
        })
        .collect()
}

fn fill(rgb: [u8; 3]) -> Ink {
    Ink::Rgba(PremultipliedRgba::from_rgb(rgb[0], rgb[1], rgb[2]).gamma_multiply(HISTOGRAM_ALPHA))
}

/// The frame is the strip's own background and a muted left border, painted
/// under the painter's clip so the border's left half is not cut away; the
/// rows and touch lines are cut at the strip.
#[test]
fn the_frame_is_unclipped_and_the_rows_are_cut_at_the_strip() {
    let [frame, rows] = scene(&scale(), &[row(100, 1, 1)], None);
    assert_eq!(frame.clip, None);
    assert_eq!(rows.clip, Some(strip()));
    assert_eq!(
        rects(&frame),
        vec![(
            [0.0, 0.0, 84.0, 400.0],
            Ink::Rgba(PremultipliedRgba::from_rgb(1, 2, 3))
        )]
    );
    assert_eq!(
        segments(&frame),
        vec![(
            [[0.0, 0.0], [0.0, 400.0]],
            1.0,
            Ink::Token(Token::TextMuted, STRIP_BORDER_ALPHA)
        )]
    );
}

/// Buys grow rightward from the centre, sells leftward, and the bar's
/// heaviest side reaches the full half width.
#[test]
fn buys_and_sells_fall_on_both_sides_of_the_centre() {
    let [_, layer] = scene(&scale(), &[row(100, 4, 1)], None);
    let rows_left = STRIP_ROW_INSET_PX;
    let centre = f32::midpoint(rows_left, 84.0);
    let half = (84.0 - rows_left) / 2.0 * HISTOGRAM_MAX_HALF_FRAC;
    let drawn = rects(&layer);
    assert_eq!(drawn.len(), 2, "{drawn:?}");
    let (buy, buy_ink) = drawn[0];
    let (sell, sell_ink) = drawn[1];
    assert_eq!(buy_ink, fill(BUY));
    assert_eq!(sell_ink, fill(SELL));
    assert_eq!(buy[0], centre);
    assert!((buy[2] - (centre + half)).abs() < 1e-3, "{buy:?}");
    assert_eq!(sell[2], centre);
    assert!(sell[0] < centre && sell[0] > centre - half, "{sell:?}");
    // The row spans its bucket: 100..101 on a 95..105 scale over 400 px.
    assert!((buy[1] - scale().y(101.0)).abs() < 1e-3);
    assert!((buy[3] - scale().y(100.0)).abs() < 1e-3);
}

/// A row past the strip's edge is cut to it; a side with nothing draws nothing.
#[test]
fn a_row_is_cut_to_the_strip_and_an_empty_side_draws_nothing() {
    let mut tall = row(104, 3, 0);
    tall.price_span = Decimal::TWO;
    let [_, layer] = scene(&scale(), &[tall], None);
    let drawn = rects(&layer);
    assert_eq!(drawn.len(), 1, "only the buy side traded");
    assert_eq!(drawn[0].0[1], 0.0, "104..106 is cut at the strip's top");
    let past = scene(&scale(), &[row(110, 3, 3)], None);
    assert!(
        rects(&past[1]).is_empty(),
        "a row off the scale is cut away"
    );
}

/// A row with no declared span is one bucket tall.
#[test]
fn a_spanless_row_falls_back_to_the_bucket_width() {
    let mut spanless = row(100, 2, 0);
    spanless.price_span = Decimal::ZERO;
    let [_, layer] = scene(&scale(), &[spanless], None);
    let (bounds, _) = rects(&layer)[0];
    assert!((bounds[3] - bounds[1] - 40.0).abs() < 1e-3, "{bounds:?}");
}

/// On an inverted scale a row's higher edge is the lower pixel, so the rect is
/// still ordered top to bottom on screen and the higher price sits lower.
#[test]
fn an_inverted_scale_orders_rows_on_screen() {
    let inverted = scale().with_inverted(true);
    let [_, layer] = scene(&inverted, &[row(99, 1, 0), row(101, 1, 0)], None);
    let drawn = rects(&layer);
    assert_eq!(drawn.len(), 2);
    for (bounds, _) in &drawn {
        assert!(bounds[1] < bounds[3], "top above bottom: {bounds:?}");
    }
    assert!(
        drawn[1].0[1] > drawn[0].0[1],
        "the higher price is lower on an inverted scale"
    );
}

/// The touch lines sit at the best bid and best ask, in the buy and sell
/// colours, across the rows' span of the strip.
#[test]
fn the_touch_lines_sit_at_the_best_bid_and_ask() {
    let book = Touch {
        best_bid: Some(Decimal::from(99)),
        best_ask: Some(Decimal::from(101)),
    };
    let [_, layer] = scene(&scale(), &[], Some(book));
    let rgb = |c: [u8; 3]| Ink::Rgba(PremultipliedRgba::from_rgb(c[0], c[1], c[2]));
    let (ask_y, bid_y) = (scale().y(101.0), scale().y(99.0));
    assert_eq!(
        segments(&layer),
        vec![
            (
                [[STRIP_ROW_INSET_PX, ask_y], [84.0, ask_y]],
                TOUCH_MARKER_STROKE_PX,
                rgb(SELL)
            ),
            (
                [[STRIP_ROW_INSET_PX, bid_y], [84.0, bid_y]],
                TOUCH_MARKER_STROKE_PX,
                rgb(BUY)
            ),
        ]
    );
}

/// With no book and no forming-bar aggression the strip says "no book" rather
/// than show an empty column that reads as "no liquidity". A book, or rows,
/// silences it.
#[test]
fn an_empty_strip_says_no_book() {
    let empty = scene(&scale(), &[], None);
    assert_eq!(texts(&empty), vec!["no book".to_owned()]);
    let ScenePrim::Text(run) = empty[0].prims.last().expect("the caption") else {
        panic!("the caption is the frame's last prim");
    };
    assert_eq!((run.at, run.align), ([42.0, 10.0], Align::Centre));
    assert_eq!((run.font, run.size), (FontRole::ChartLabel, 10.0));
    assert_eq!(run.ink, Ink::Token(Token::TextMuted, 1.0));

    let quiet_book = scene(&scale(), &[], Some(Touch::default()));
    assert!(
        texts(&quiet_book).is_empty(),
        "a book with no touch is a book"
    );
    let rows_only = scene(&scale(), &[row(100, 1, 0)], None);
    assert!(texts(&rows_only).is_empty(), "rows are data");
}
