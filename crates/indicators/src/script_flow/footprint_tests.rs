#![allow(clippy::unwrap_used, clippy::expect_used)]

use quantick_engine::test_support::dec;
use quantick_engine::{Bar, DEFAULT_LEVEL_CAP, FootprintBuilder, Side, Trade};
use rust_decimal::Decimal;
use serde_json::json;

use super::*;
use crate::footprint_bar::FootprintBar;
use crate::script_flow::{BarFlow, bar_json};

fn trade(id: u64, price: &str, qty: &str, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: 1_700_000_000_000 + id as i64,
        price: dec(price),
        quantity: dec(qty),
        side,
    }
}

/// The fixture: five prints over three rows of a 0.5 ladder.
fn fixture() -> Vec<Trade> {
    vec![
        trade(1, "100.0", "1", Side::Buy),
        trade(2, "100.2", "2", Side::Sell),
        trade(3, "100.5", "3", Side::Buy),
        trade(4, "100.9", "0.5", Side::Sell),
        trade(5, "101.0", "4", Side::Sell),
    ]
}

fn ladder(trades: &[Trade], group: &str, cap: usize) -> BarFootprint {
    let mut builder = FootprintBuilder::new(dec(group), cap);
    for t in trades {
        builder.push(t);
    }
    builder.close_or_empty()
}

fn bar_of(trades: &[Trade]) -> Bar {
    let mut bar = Bar::opened_by(&trades[0]);
    for t in &trades[1..] {
        bar.extend(t);
    }
    bar
}

#[test]
fn the_fixture_rows_match_the_ladder_row_for_row() {
    let rows = FootprintRows::of(&ladder(&fixture(), "0.5", DEFAULT_LEVEL_CAP));
    assert_eq!(rows.price, vec![100.0, 100.5, 101.0]);
    assert_eq!(rows.buy, vec![1.0, 3.0, 0.0]);
    assert_eq!(rows.sell, vec![2.0, 0.5, 4.0]);
    assert_eq!(rows.trades, vec![2.0, 2.0, 1.0]);
    assert_eq!(rows.row, 0.5);
    assert!(!rows.aggregated);
}

#[test]
fn the_script_reads_the_rows_as_parallel_arrays() {
    let trades = fixture();
    let footprint = ladder(&trades, "0.5", DEFAULT_LEVEL_CAP);
    let bar = FootprintBar::new(bar_of(&trades), Some(&footprint));
    let globals = bar_json(&[&KIND], &bar.flow);
    assert_eq!(
        globals,
        json!({
            "footprint": {
                "price": [100.0, 100.5, 101.0],
                "buy": [1.0, 3.0, 0.0],
                "sell": [2.0, 0.5, 4.0],
                "trades": [2.0, 2.0, 1.0],
                "row": 0.5,
                "aggregated": false,
            },
            "footprintMissing": null,
        })
    );
}

#[test]
fn a_ladder_the_engine_widened_reads_aggregated() {
    // A cap of 2 rows forces the engine to double 0.5 to 1.
    let rows = FootprintRows::of(&ladder(&fixture(), "0.5", 2));
    assert!(rows.aggregated);
    assert_eq!(rows.row, 1.0);
    assert_eq!(rows.price, vec![100.0, 101.0]);
    assert_eq!(rows.buy, vec![4.0, 0.0]);
    assert_eq!(rows.sell, vec![2.5, 4.0]);
    assert_eq!(rows.trades, vec![4.0, 1.0]);
}

#[test]
fn past_the_row_limit_rows_merge_in_pairs_until_they_fit() {
    // 1,500 rows one tick apart: two merges bring them to 375.
    let trades: Vec<Trade> = (0..1_500)
        .map(|i| {
            let price = Decimal::from(10_000 + i);
            Trade {
                agg_id: i as u64,
                timestamp_ms: i,
                price,
                quantity: Decimal::ONE,
                side: if i % 2 == 0 { Side::Buy } else { Side::Sell },
            }
        })
        .collect();
    let footprint = ladder(&trades, "1", DEFAULT_LEVEL_CAP);
    assert!(!footprint.is_aggregated(), "the engine kept every tick");
    let rows = FootprintRows::of(&footprint);
    assert!(rows.price.len() <= MAX_FOOTPRINT_ROWS);
    assert_eq!(rows.price.len(), 375);
    assert!(rows.aggregated);
    assert_eq!(rows.row, 4.0);
    assert_eq!(rows.price[0], 10_000.0);
    assert_eq!(rows.price[1] - rows.price[0], 4.0);
    // Merging moves volume between rows, never loses it.
    assert_eq!(rows.buy.iter().sum::<f64>(), 750.0);
    assert_eq!(rows.sell.iter().sum::<f64>(), 750.0);
    assert_eq!(rows.trades.iter().sum::<f64>(), 1_500.0);
}

#[test]
fn a_ladder_at_the_row_limit_is_kept_as_it_is() {
    let trades: Vec<Trade> = (0..512)
        .map(|i| Trade {
            agg_id: i as u64,
            timestamp_ms: i,
            price: Decimal::from(i),
            quantity: Decimal::ONE,
            side: Side::Buy,
        })
        .collect();
    let rows = FootprintRows::of(&ladder(&trades, "1", DEFAULT_LEVEL_CAP));
    assert_eq!(rows.price.len(), MAX_FOOTPRINT_ROWS);
    assert!(!rows.aggregated);
    assert_eq!(rows.row, 1.0);
}

#[test]
fn a_bar_without_a_ladder_reads_null_and_says_why() {
    let trades = fixture();
    let bar = FootprintBar::new(bar_of(&trades), None);
    assert_eq!(
        bar_json(&[&KIND], &bar.flow),
        json!({ "footprint": null, "footprintMissing": "no_ladder" })
    );
    assert_eq!(FootprintBar::from(bar_of(&trades)), bar);
}

#[test]
fn a_bar_handed_over_without_its_ladder_says_so() {
    let bar = FootprintBar::with_poc(bar_of(&fixture()), Some(dec("100.5")));
    assert_eq!(
        bar_json(&[&KIND], &bar.flow),
        json!({ "footprint": null, "footprintMissing": "not_given" })
    );
    assert_eq!(bar.flow, BarFlow::default());
    let bare = crate::IndicatorBar::from(&bar_of(&fixture()));
    assert_eq!(
        bare.flow,
        BarFlow::default(),
        "a bare engine bar carries no ladder"
    );
}

#[test]
fn rows_are_built_only_when_read() {
    let footprint = ladder(&fixture(), "0.5", DEFAULT_LEVEL_CAP);
    let bar = FootprintBar::new(bar_of(&fixture()), Some(&footprint));
    let Footprint::Ladder(ladder) = &bar.flow.footprint else {
        panic!("the bar carries its ladder");
    };
    assert!(ladder.rows.get().is_none(), "nothing has read the rows yet");
    bar_json(&[&KIND], &bar.flow);
    assert!(ladder.rows.get().is_some());
}

#[test]
fn an_approximated_ladder_reads_null_with_its_reason() {
    let bar = FootprintBar::approximated(bar_of(&fixture()));
    assert_eq!(bar.poc, None, "an inferred spread has no point of control");
    assert_eq!(
        bar_json(&[&KIND], &bar.flow),
        json!({ "footprint": null, "footprintMissing": "approximated" })
    );
}

#[test]
fn an_empty_ladder_is_the_bars_own_and_has_no_rows() {
    let trades = fixture();
    let empty = ladder(&[], "0.5", DEFAULT_LEVEL_CAP);
    let bar = FootprintBar::new(bar_of(&trades), Some(&empty));
    let globals = bar_json(&[&KIND], &bar.flow);
    assert_eq!(globals["footprint"]["price"], json!([]));
    assert_eq!(globals["footprintMissing"], json!(null));
}

#[test]
fn the_same_ladder_gives_the_same_json_bit_for_bit() {
    let footprint = ladder(&fixture(), "0.5", DEFAULT_LEVEL_CAP);
    let first = FootprintBar::new(bar_of(&fixture()), Some(&footprint));
    let second = FootprintBar::new(bar_of(&fixture()), Some(&footprint));
    assert_eq!(
        bar_json(&[&KIND], &first.flow).to_string(),
        bar_json(&[&KIND], &second.flow).to_string()
    );
}
