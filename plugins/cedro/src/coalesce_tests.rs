use rust_decimal::Decimal;

use super::FillCoalescer;
use crate::plugin_wire::PluginTradeWire;
use crate::protocol::Aggressor;

fn fill(timestamp_ms: i64, price: i64, qty: i64, side: Aggressor, id: &str) -> PluginTradeWire {
    PluginTradeWire {
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(qty),
        side,
        trade_id: Some(id.to_string()),
        deal_count: Some(1),
    }
}

/// Every print `fills` yield for one symbol: displaced ones, then the flushed tail.
fn prints(fills: Vec<PluginTradeWire>) -> Vec<PluginTradeWire> {
    let mut coalescer = FillCoalescer::default();
    let mut out: Vec<_> = fills
        .into_iter()
        .filter_map(|f| coalescer.push("WINZ26", f))
        .collect();
    out.extend(coalescer.drain().into_iter().map(|(_, print)| print));
    out
}

fn shape(prints: &[PluginTradeWire]) -> Vec<(i64, Option<u64>, Option<&str>)> {
    prints
        .iter()
        .map(|p| {
            let qty = i64::try_from(p.quantity.mantissa()).unwrap_or(-1);
            (qty, p.deal_count, p.trade_id.as_deref())
        })
        .collect()
}

#[test]
fn fills_of_one_aggression_become_one_print_until_a_differing_fill() {
    let buy = Aggressor::Buy;
    let out = prints(vec![
        fill(1_000, 130_000, 2, buy, "10"),
        fill(1_000, 130_000, 1, buy, "20"),
        fill(1_000, 130_000, 5, buy, "30"),
        fill(1_000, 130_000, 3, buy, "40"),
        fill(1_000, 130_005, 4, buy, "50"),
    ]);
    assert_eq!(
        shape(&out),
        [(11, Some(4), Some("10")), (4, Some(1), Some("50"))]
    );
}

#[test]
fn a_fill_differing_in_time_price_or_side_or_of_unknown_side_starts_a_new_print() {
    let (buy, sell, unknown) = (Aggressor::Buy, Aggressor::Sell, Aggressor::Unknown);
    let rows = [
        (
            "time",
            fill(1_000, 130_000, 1, buy, "1"),
            fill(1_001, 130_000, 1, buy, "2"),
        ),
        (
            "price",
            fill(1_000, 130_000, 1, buy, "1"),
            fill(1_000, 129_995, 1, buy, "2"),
        ),
        (
            "side",
            fill(1_000, 130_000, 1, buy, "1"),
            fill(1_000, 130_000, 1, sell, "2"),
        ),
        (
            "unknown",
            fill(1_000, 130_000, 1, unknown, "1"),
            fill(1_000, 130_000, 1, unknown, "2"),
        ),
    ];
    for (row, first, second) in rows {
        let out = prints(vec![first, second]);
        assert_eq!(
            shape(&out),
            [(1, Some(1), Some("1")), (1, Some(1), Some("2"))],
            "{row}"
        );
    }
}

#[test]
fn symbols_coalesce_apart_and_drain_releases_each() {
    let mut coalescer = FillCoalescer::default();
    let buy = Aggressor::Buy;
    assert_eq!(
        coalescer.push("WINZ26", fill(1_000, 130_000, 1, buy, "1")),
        None
    );
    assert_eq!(
        coalescer.push("WDOZ26", fill(1_000, 5_000, 2, buy, "2")),
        None
    );
    assert_eq!(
        coalescer.push("WINZ26", fill(1_000, 130_000, 3, buy, "3")),
        None
    );
    let drained = coalescer.drain();
    let symbols: Vec<&str> = drained.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(symbols, ["WDOZ26", "WINZ26"]);
    assert_eq!(drained[1].1.deal_count, Some(2));
    assert!(coalescer.drain().is_empty());
}
