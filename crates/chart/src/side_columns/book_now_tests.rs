use super::*;
use crate::geometry::PriceScale;
use crate::side_columns::ColumnFacts;
use quantick_engine::test_support::dec;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, ThemeBubbleRgb};
use quantick_orderflow::engine::{BookPublished, SideRows};
use std::sync::Arc;

const RECT: FlowRect = FlowRect {
    left: 100.0,
    top: 0.0,
    right: 172.0,
    // Past the candles, down beside an indicator pane.
    bottom: 500.0,
};

/// One side's rows, `(lower price, size)`, known to `known_to`.
fn side(rows: &[(&str, &str)], known_to: Option<&str>) -> SideRows {
    SideRows {
        rows: rows
            .iter()
            .map(|(row, size)| (dec(row), dec(size)))
            .collect(),
        known_to: known_to.map(dec),
    }
}

fn published(sides: [SideRows; 2]) -> BookPublished {
    BookPublished {
        status: CaptureStatus::Live {
            generation: 1,
            last_update_id: 1,
        },
        rows: Some(Arc::new(BookRows {
            step: Decimal::ONE,
            sides,
        })),
        ..BookPublished::initial()
    }
}

/// The column's caption, its bars as `(top, bottom, length)`, the shaded spans
/// and the lines at a side's end, all in whole pixels up and down.
type Drawn = (
    Option<String>,
    Vec<(f32, f32, f32)>,
    Vec<[f32; 2]>,
    Vec<f32>,
);

fn draw(published: &BookPublished, inverted: bool) -> Drawn {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0).with_inverted(inverted);
    let [frame, rows] = scene(&ColumnInputs {
        rect: RECT,
        scale: &scale,
        background: PremultipliedRgba::from_rgb(1, 2, 3),
        colors: ThemeBubbleRgb {
            buy: [1; 3],
            sell: [2; 3],
            text: [3; 3],
        },
        style: &OrderflowRenderStyle::default(),
        facts: ColumnFacts {
            frame: None,
            published,
            native_tape: false,
            bar_open_ms: None,
            forming: None,
        },
    });
    let caption = frame.prims.iter().find_map(|prim| match prim {
        ScenePrim::Text(run) => Some(run.text.clone()),
        _ => None,
    });
    let (mut bars, mut shaded, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    for prim in &rows.prims {
        match prim {
            ScenePrim::Rect([_, top, _, bottom], _, Ink::Token(..)) => {
                shaded.push([top.round(), bottom.round()]);
            }
            ScenePrim::Rect([left, top, right, bottom], ..) => {
                bars.push((top.round(), bottom.round(), right - left));
            }
            ScenePrim::Dashed(points, ..) => lines.push(points[0][1].round()),
            other => panic!("an unexpected mark: {other:?}"),
        }
    }
    (caption, bars, shaded, lines)
}

#[test]
fn each_row_stands_at_its_price_and_the_biggest_reaches_furthest() {
    let book = published([
        side(&[("99", "4"), ("98", "1")], None),
        side(&[("101", "16")], None),
    ]);
    let room = (RECT.width() - STRIP_ROW_INSET_PX) * HISTOGRAM_MAX_HALF_FRAC;
    // The bids' two rows, then the ask's.
    let upright = [(200.0, 220.0), (220.0, 240.0), (160.0, 180.0)];
    let turned = [(180.0, 200.0), (160.0, 180.0), (220.0, 240.0)];
    for (inverted, rows) in [(false, upright), (true, turned)] {
        let (caption, bars, shaded, lines) = draw(&book, inverted);
        assert_eq!((caption, shaded, lines), (None, vec![], vec![]));
        assert_eq!(bars.len(), rows.len());
        for ((bar, row), share) in bars.iter().zip(rows).zip([0.5, 0.25, 1.0]) {
            assert_eq!((bar.0, bar.1), row, "inverted: {inverted}");
            assert!((bar.2 / room - share).abs() < 1e-4, "{} of {room}", bar.2);
        }
    }
}

#[test]
fn a_book_that_is_not_live_says_so_and_draws_no_size() {
    let mut book = published([side(&[("99", "3")], Some("99")), SideRows::default()]);
    book.status = CaptureStatus::Disconnected {
        error_class: "test",
    };
    let mute = (Some("no live book".to_owned()), vec![], vec![], vec![]);
    assert_eq!(draw(&book, false), mute);
    book.status = CaptureStatus::Live {
        generation: 1,
        last_update_id: 1,
    };
    book.rows = None;
    assert_eq!(draw(&book, false), mute);
}

#[test]
fn the_prices_a_side_does_not_reach_are_shaded() {
    // (what, bids known to, asks known to, inverted) to (shaded, lines)
    for (what, bids, asks, inverted, shaded, lines) in [
        (
            "under the bids",
            Some("98"),
            None,
            false,
            vec![[240.0, 400.0]],
            vec![240.0],
        ),
        (
            "over the asks",
            None,
            Some("102"),
            false,
            vec![[0.0, 160.0]],
            vec![160.0],
        ),
        (
            "turned over",
            Some("98"),
            None,
            true,
            vec![[0.0, 160.0]],
            vec![160.0],
        ),
        (
            "bids ending above the view",
            Some("120"),
            None,
            false,
            vec![[0.0, 400.0]],
            vec![],
        ),
        (
            "bids reaching past the view",
            Some("80"),
            None,
            false,
            vec![],
            vec![],
        ),
    ] {
        let drawn = draw(&published([side(&[], bids), side(&[], asks)]), inverted);
        assert_eq!((drawn.2, drawn.3), (shaded, lines), "{what}");
    }
}
