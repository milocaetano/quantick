use super::*;
use crate::config::HeatmapConfig;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

fn history() -> LiquidityHistory {
    let mut history = LiquidityHistory::new(HeatmapConfig::default());
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(
                10,
                vec![BookLevel::new(Decimal::from(95), Decimal::from(5)).unwrap()],
                Vec::new(),
                BookCoverage::Limited {
                    levels_per_side: 10,
                },
            ),
        )
        .unwrap();
    history
}

#[test]
fn a_book_is_carried_to_the_edge_however_long_ago_its_last_update() {
    let history = history();
    for edge_ms in [1_001, 1_500, 1_501, 61_000, 3_601_000] {
        assert_eq!(
            book_carry(&history, edge_ms),
            Some(BookCarry {
                from_ms: 1_000,
                until_ms: edge_ms
            })
        );
    }
}

#[test]
fn nothing_is_carried_onto_the_last_update_or_behind_it() {
    let history = history();
    assert_eq!(book_carry(&history, 1_000), None, "nothing to carry");
    assert_eq!(book_carry(&history, 900), None, "an edge behind the book");
}

#[test]
fn nothing_is_carried_across_a_gap_or_before_a_book() {
    let mut history = history();
    history
        .apply_delta(1_050, &BookDelta::new(11, 11, Vec::new(), Vec::new()))
        .unwrap();
    history.mark_gap(1_100, "transport_closed").unwrap();
    assert_eq!(book_carry(&history, 1_150), None, "a gap ends the book");
    let empty = LiquidityHistory::new(HeatmapConfig::default());
    assert_eq!(book_carry(&empty, 1_150), None, "no book yet");
}
