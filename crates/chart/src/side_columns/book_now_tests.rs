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
    bottom: 400.0,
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
        })),
        ..BookPublished::initial()
    }
}

/// The column's caption, its bars as `(top, bottom, length)`, and its lines.
type Drawn = (Option<String>, Vec<(f32, f32, f32)>, Vec<f32>);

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
    let (mut bars, mut lines) = (Vec::new(), Vec::new());
    for prim in &rows.prims {
        match prim {
            ScenePrim::Rect([left, top, right, bottom], ..) => {
                bars.push((*top, *bottom, right - left));
            }
            ScenePrim::Dashed(points, ..) => lines.push(points[0][1]),
            other => panic!("an unexpected mark: {other:?}"),
        }
    }
    (caption, bars, lines)
}

#[test]
fn each_row_sums_the_levels_resting_in_it_and_the_biggest_reaches_furthest() {
    let book = published(
        side(&[("99.5", "3"), ("99.0", "1"), ("98.0", "1")]),
        side(&[("101.0", "16")]),
    );
    let room = (RECT.width() - STRIP_ROW_INSET_PX) * HISTOGRAM_MAX_HALF_FRAC;
    let (caption, bars, lines) = draw(&book, false);
    assert_eq!((caption, lines), (None, vec![]));
    let spans: Vec<_> = bars
        .iter()
        .map(|(top, bottom, _)| (*top, *bottom))
        .collect();
    assert_eq!(spans, [(220.0, 240.0), (200.0, 220.0), (160.0, 180.0)]);
    let shares: Vec<_> = bars.iter().map(|(.., length)| length / room).collect();
    for (share, expected) in shares.into_iter().zip([0.25, 0.5, 1.0]) {
        assert!((share - expected).abs() < 1e-4, "{share} for {expected}");
    }
    let (_, turned, _) = draw(&book, true);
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
    assert_eq!(draw(&book, false), (words.clone(), vec![], vec![]));
    book.status = CaptureStatus::Live {
        generation: 1,
        last_update_id: 1,
    };
    book.ladder = None;
    assert_eq!(draw(&book, false), (words, vec![], vec![]));
}

#[test]
fn a_side_cut_at_the_most_levels_marks_where_its_reading_ends() {
    let tenth = |index: usize| dec("100") - Decimal::new(index as i64, 1);
    let bids = |count| (0..count).map(|index| level(tenth(index), "1")).collect();
    let (_, whole, lines) = draw(&published(bids(LADDER_LEVELS_PER_SIDE - 1), vec![]), false);
    assert_eq!(lines, [], "a side under the cap is read to its end");
    let (_, cut, lines) = draw(&published(bids(LADDER_LEVELS_PER_SIDE), vec![]), false);
    assert_eq!(lines.len(), 1);
    assert_eq!(
        cut.len() + 1,
        whole.len(),
        "the row the cut fell in is left out"
    );
}
