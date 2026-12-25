#![allow(clippy::unwrap_used, clippy::expect_used)]

use quantick_engine::test_support::dec;
use serde_json::json;

use super::*;
use crate::script_flow::bar_json;

fn trade(id: u64, ms: i64, price: &str, qty: &str, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: ms,
        price: dec(price),
        quantity: dec(qty),
        side,
    }
}

fn given(trades: &[Trade], gap: Option<bool>) -> BarFlow {
    BarFlow {
        prints: Prints::Given(Arc::new(BarPrints::of(trades, trades.len()))),
        gap,
        ..BarFlow::default()
    }
}

#[test]
fn the_script_reads_the_bars_prints_in_time_order() {
    // The third print arrived late, stamped before the second; the last two
    // share a millisecond and keep their arrival order.
    let trades = [
        trade(1, 1_000, "100.0", "1", Side::Buy),
        trade(2, 1_005, "100.5", "2", Side::Sell),
        trade(3, 1_002, "100.25", "0.5", Side::Buy),
        trade(4, 1_009, "101.0", "3", Side::Sell),
        trade(5, 1_009, "100.75", "4", Side::Buy),
    ];
    assert_eq!(
        bar_json(&[&KIND], &given(&trades, Some(false))),
        json!({
            "prints": {
                "time": [1_000.0, 1_002.0, 1_005.0, 1_009.0, 1_009.0],
                "price": [100.0, 100.25, 100.5, 101.0, 100.75],
                "size": [1.0, 0.5, 2.0, 3.0, 4.0],
                "side": ["buy", "buy", "sell", "sell", "buy"],
                "total": 5,
                "truncated": false,
            },
            "printsMissing": null,
            "gap": false,
        })
    );
}

fn many(count: usize) -> Vec<Trade> {
    // Arriving newest first, so the kept prints are sorted after the cut.
    (0..count)
        .rev()
        .map(|i| trade(i as u64, i as i64, "10", "1", Side::Buy))
        .collect()
}

#[test]
fn past_the_limit_the_first_to_arrive_are_kept_in_time_order_and_total_counts_all() {
    let trades = many(MAX_PRINTS + 2);
    let prints = BarPrints::of(&trades, trades.len());
    assert_eq!(prints.time.len(), MAX_PRINTS);
    assert_eq!(prints.total, MAX_PRINTS + 2);
    assert!(prints.truncated());
    // The two oldest stamps arrived last.
    assert_eq!(prints.time[0], 2.0);
    assert_eq!(prints.time[MAX_PRINTS - 1], (MAX_PRINTS + 1) as f64);
    let globals = bar_json(&[&KIND], &given(&many(MAX_PRINTS + 2), None));
    assert_eq!(globals["prints"]["total"], json!(MAX_PRINTS + 2));
    assert_eq!(globals["prints"]["truncated"], json!(true));
}

#[test]
fn a_bar_at_the_limit_is_whole() {
    let trades = many(MAX_PRINTS);
    let prints = BarPrints::of(&trades, trades.len());
    assert_eq!(prints.time.len(), MAX_PRINTS);
    assert_eq!(prints.total, MAX_PRINTS);
    assert!(!prints.truncated());
}

#[test]
fn a_gap_bar_reads_true_and_an_unknown_timeline_reads_null_never_false() {
    let trades = [trade(1, 1_000, "100", "1", Side::Buy)];
    assert_eq!(
        bar_json(&[&KIND], &given(&trades, Some(true)))["gap"],
        json!(true)
    );
    let unknown = bar_json(&[&KIND], &BarFlow::default());
    assert_eq!(
        unknown,
        json!({ "prints": null, "printsMissing": "not_given", "gap": null })
    );
}

#[test]
fn a_venue_candle_reads_null_prints_and_says_why() {
    let candle = BarFlow {
        prints: Prints::Missing(PrintsMissing::Candle),
        ..BarFlow::default()
    };
    assert_eq!(
        bar_json(&[&KIND], &candle),
        json!({ "prints": null, "printsMissing": "candle", "gap": null })
    );
}

#[test]
fn a_gap_touches_a_bar_at_either_edge_and_never_beside_it() {
    let gaps = [(2_000, 8_000)];
    assert!(touches_gap(1_000, 2_500, &gaps), "the silence began inside");
    assert!(touches_gap(7_000, 9_000, &gaps), "the silence ended inside");
    assert!(touches_gap(3_000, 4_000, &gaps), "a bar inside the silence");
    assert!(
        touches_gap(2_000, 9_000, &gaps),
        "after the last print heard"
    );
    assert!(
        !touches_gap(1_000, 2_000, &gaps),
        "closed on the last print heard"
    );
    assert!(
        !touches_gap(8_000, 9_000, &gaps),
        "opened after the first print back"
    );
    assert!(!touches_gap(0, 9_000, &[]));
    let lost_at = [(5_000, 5_000)];
    assert!(
        touches_gap(4_000, 6_000, &lost_at),
        "messages lost at one instant"
    );
    assert!(
        !touches_gap(4_000, 5_000, &lost_at),
        "the next bar holds the instant"
    );
    assert!(touches_gap(5_000, 6_000, &lost_at));
}
