use super::*;

fn raw(tid: u64, timestamp_ms: i64, side: &str) -> RawTrade {
    RawTrade {
        coin: "BTC".to_owned(),
        side: side.to_owned(),
        price: "63000.5".to_owned(),
        size: "0.25".to_owned(),
        timestamp_ms,
        tid,
    }
}

#[test]
fn batch_is_sorted_and_sides_are_the_reported_aggressor() {
    let mut mapper = TradeMapper::new("btc");
    let batch = mapper.map_batch(vec![raw(3, 1_002, "A"), raw(1, 1_000, "B")]);
    assert!(batch.errors.is_empty());
    assert_eq!(batch.trades.len(), 2);
    assert_eq!(batch.trades[0].agg_id, 1);
    assert_eq!(batch.trades[0].timestamp_ms, 1_000);
    assert_eq!(batch.trades[0].side, Side::Buy);
    assert_eq!(batch.trades[1].side, Side::Sell);
}

#[test]
fn overlap_is_deduplicated_by_time_and_tid() {
    let mut mapper = TradeMapper::new("BTC");
    assert_eq!(mapper.map_batch(vec![raw(7, 1_000, "B")]).trades.len(), 1);
    let overlap = mapper.map_batch(vec![raw(7, 1_000, "B"), raw(8, 1_001, "A")]);
    assert_eq!(overlap.duplicates, 1);
    assert_eq!(overlap.trades.len(), 1);
    assert_eq!(overlap.trades[0].agg_id, 2);
}

#[test]
fn unseen_backwards_trade_is_labelled_stale() {
    let mut mapper = TradeMapper::new("BTC");
    mapper.map_batch(vec![raw(1, 2_000, "B")]);
    let late = mapper.map_batch(vec![raw(2, 1_999, "A")]);
    assert!(late.trades.is_empty());
    assert_eq!(late.stale, 1);
    assert_eq!(mapper.last_timestamp_ms(), Some(2_000));
}

#[test]
fn dedupe_storage_is_bounded_without_reordering_the_timeline() {
    let mut mapper = TradeMapper::with_seen_capacity("BTC", 2);
    mapper.map_batch(vec![
        raw(1, 1_000, "B"),
        raw(2, 1_001, "B"),
        raw(3, 1_002, "B"),
    ]);
    let expired_but_old = mapper.map_batch(vec![raw(1, 1_000, "B")]);
    assert_eq!(expired_but_old.stale, 1);
    assert!(expired_but_old.trades.is_empty());
}

#[test]
fn malformed_rows_do_not_hide_valid_neighbors() {
    let mut mapper = TradeMapper::new("BTC");
    let mut bad = raw(2, 1_001, "?");
    bad.price = "not-a-price".to_owned();
    let batch = mapper.map_batch(vec![raw(1, 1_000, "B"), bad, raw(3, 1_002, "A")]);
    assert_eq!(batch.trades.len(), 2);
    assert_eq!(batch.errors.len(), 1);
    assert!(matches!(batch.errors[0], TradeMapError::Side { .. }));
}
