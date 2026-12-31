use quantick_plugin_protocol::{PluginTradeSide, PluginTradeWire};
use rust_decimal::Decimal;

use super::FillCoalescer;
use quantick_plugin_protocol::PluginTradeSide::{Buy, Sell, Unknown};

fn fill(ts: i64, price: i64, qty: i64, side: PluginTradeSide) -> PluginTradeWire {
    PluginTradeWire {
        timestamp_ms: ts,
        price: Decimal::from(price),
        quantity: Decimal::from(qty),
        side,
        trade_id: Some(format!("{ts}-{qty}")),
        deal_count: Some(1),
    }
}

/// `(quantity, deal_count, trade_id)` of every print `fills` yield on one symbol, tail flushed.
fn prints(fills: Vec<PluginTradeWire>) -> Vec<(Decimal, Option<u64>, Option<String>)> {
    let mut coalescer = FillCoalescer::default();
    let mut out: Vec<_> = fills
        .into_iter()
        .filter_map(|f| coalescer.push("WIN", f))
        .collect();
    out.extend(coalescer.drain().into_iter().map(|(_, print)| print));
    out.into_iter()
        .map(|p| (p.quantity, p.deal_count, p.trade_id))
        .collect()
}

#[test]
fn fills_of_one_aggression_become_one_print_until_a_differing_fill() {
    let out = prints(vec![
        fill(1_000, 130_000, 2, Buy),
        fill(1_000, 130_000, 1, Buy),
        fill(1_000, 130_000, 5, Buy),
        fill(1_000, 130_000, 3, Buy),
        fill(1_000, 130_005, 4, Buy),
    ]);
    let ids = |id: &str| Some(id.to_string());
    assert_eq!(
        out,
        [
            (11.into(), Some(4), ids("1000-2")),
            (4.into(), Some(1), ids("1000-4"))
        ]
    );
}

#[test]
fn a_fill_differing_in_time_price_or_side_or_of_unknown_side_starts_a_new_print() {
    let rows = [
        (
            "time",
            fill(1_000, 130_000, 1, Buy),
            fill(1_001, 130_000, 2, Buy),
        ),
        (
            "price",
            fill(1_000, 130_000, 1, Buy),
            fill(1_000, 129_995, 2, Buy),
        ),
        (
            "side",
            fill(1_000, 130_000, 1, Buy),
            fill(1_000, 130_000, 2, Sell),
        ),
        (
            "unknown",
            fill(1_000, 130_000, 1, Unknown),
            fill(1_000, 130_000, 2, Unknown),
        ),
    ];
    for (row, first, second) in rows {
        let deals: Vec<_> = prints(vec![first, second])
            .into_iter()
            .map(|p| p.1)
            .collect();
        assert_eq!(deals, [Some(1), Some(1)], "{row}");
    }
}

#[test]
fn symbols_coalesce_apart_and_drain_releases_each_once() {
    let mut coalescer = FillCoalescer::default();
    for (symbol, qty) in [("WIN", 1), ("WDO", 2), ("WIN", 3)] {
        assert_eq!(coalescer.push(symbol, fill(1_000, 5_000, qty, Buy)), None);
    }
    let drained: Vec<_> = coalescer
        .drain()
        .into_iter()
        .map(|(s, p)| (s, p.deal_count))
        .collect();
    assert_eq!(
        drained,
        [("WDO".to_string(), Some(1)), ("WIN".to_string(), Some(2))]
    );
    assert!(coalescer.drain().is_empty());
}

#[test]
fn a_print_is_named_by_its_smallest_numeric_id_in_either_arrival_order() {
    let numbered = |id: &str| PluginTradeWire {
        trade_id: Some(id.to_string()),
        ..fill(1_000, 130_000, 1, Buy)
    };
    for (row, order) in [
        ("oldest first", ["10", "20", "30"]),
        ("newest first", ["30", "20", "10"]),
    ] {
        let ids: Vec<_> = prints(order.iter().map(|id| numbered(id)).collect())
            .into_iter()
            .map(|p| p.2)
            .collect();
        assert_eq!(ids, [Some("10".to_string())], "{row}");
    }
}
