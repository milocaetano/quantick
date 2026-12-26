use super::*;
use crate::geometry::PriceScale;
use crate::side_columns::ColumnFacts;
use quantick_engine::test_support::dec;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, ThemeBubbleRgb};
use quantick_orderflow::engine::BookPublished;
use std::sync::Arc;

const RECT: FlowRect = FlowRect {
    left: 100.0,
    top: 0.0,
    right: 172.0,
    // Past the candles, down beside an indicator pane.
    bottom: 500.0,
};

fn level(price: Decimal, size: &str) -> BookLevel {
    BookLevel::new(price, dec(size)).expect("a valid level")
}

fn side(levels: &[(&str, &str)]) -> Vec<BookLevel> {
    (levels.iter())
        .map(|(price, size)| level(dec(price), size))
        .collect()
}

fn published(bids: Vec<BookLevel>, asks: Vec<BookLevel>) -> BookPublished {
    BookPublished {
        status: CaptureStatus::Live {
            generation: 1,
            last_update_id: 1,
        },
        base_price_grouping: Decimal::ONE,
        ladder: Some(Arc::new(BookLadder {
            best_bid: bids.first().copied(),
            best_ask: asks.first().copied(),
            bids,
            asks,
            known_to: [None; 2],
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
fn each_row_sums_the_levels_resting_in_it_and_the_biggest_reaches_furthest() {
    let book = published(
        side(&[("99.5", "3"), ("99.0", "1"), ("98.0", "1")]),
        side(&[("101.0", "16")]),
    );
    let room = (RECT.width() - STRIP_ROW_INSET_PX) * HISTOGRAM_MAX_HALF_FRAC;
    let (caption, bars, shaded, lines) = draw(&book, false);
    assert_eq!((caption, shaded, lines), (None, vec![], vec![]));
    let spans: Vec<_> = bars
        .iter()
        .map(|(top, bottom, _)| (*top, *bottom))
        .collect();
    assert_eq!(spans, [(220.0, 240.0), (200.0, 220.0), (160.0, 180.0)]);
    let shares: Vec<_> = bars.iter().map(|(.., length)| length / room).collect();
    for (share, expected) in shares.into_iter().zip([0.25, 0.5, 1.0]) {
        assert!((share - expected).abs() < 1e-4, "{share} for {expected}");
    }
    let (_, turned, ..) = draw(&book, true);
    assert_eq!(
        (turned[2].0, turned[2].1),
        (220.0, 240.0),
        "over an inverted axis"
    );
}

#[test]
fn a_book_that_is_not_live_says_so_and_draws_no_size() {
    let mut book = published(side(&[("99", "3")]), side(&[("101", "2")]));
    book.status = CaptureStatus::Disconnected {
        error_class: "test",
    };
    let words = Some("no live book".to_owned());
    assert_eq!(draw(&book, false), (words.clone(), vec![], vec![], vec![]));
    book.status = CaptureStatus::Live {
        generation: 1,
        last_update_id: 1,
    };
    book.ladder = None;
    assert_eq!(draw(&book, false), (words, vec![], vec![], vec![]));
}

#[test]
fn past_the_price_a_side_is_known_to_the_column_is_shaded_and_no_cut_row_drawn() {
    let split = side(&[("99.5", "3"), ("98.5", "1"), ("98.0", "1")]);
    let alone = side(&[("99", "3"), ("98", "1")]);
    let one_row = side(&[("98.5", "1"), ("98.0", "1")]);
    // (what, bids, known to, inverted) to (bars, shaded, line, caption)
    for (what, bids, known_to, inverted, bars, shaded, line, caption) in [
        (
            "a cut row goes",
            &split,
            "98.0",
            false,
            1,
            [240.0, 400.0],
            vec![240.0],
            None,
        ),
        (
            "a row of one level stays",
            &alone,
            "98",
            false,
            2,
            [240.0, 400.0],
            vec![240.0],
            None,
        ),
        (
            "over an inverted axis",
            &alone,
            "98",
            true,
            2,
            [0.0, 160.0],
            vec![160.0],
            None,
        ),
        (
            "no whole row",
            &one_row,
            "98.0",
            false,
            0,
            [240.0, 400.0],
            vec![240.0],
            Some("zoom in to read"),
        ),
        (
            "an end above the view",
            &vec![],
            "120",
            false,
            0,
            [0.0, 400.0],
            vec![],
            None,
        ),
    ] {
        let mut book = published(bids.clone(), vec![]);
        let mut ladder = book.ladder.as_deref().cloned().expect("a ladder");
        ladder.known_to = [Some(dec(known_to)), None];
        book.ladder = Some(Arc::new(ladder));
        let drawn = draw(&book, inverted);
        assert_eq!(drawn.0.as_deref(), caption, "{what}");
        assert_eq!(
            (drawn.1.len(), drawn.2, drawn.3),
            (bars, vec![shaded], line),
            "{what}"
        );
    }
}
