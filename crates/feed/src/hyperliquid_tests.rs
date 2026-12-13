use rust_decimal::Decimal;

use super::*;

fn trade(id: u64) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: i64::try_from(id).expect("test id fits in i64"),
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

#[test]
fn first_websocket_batch_is_recovery_then_batches_stay_live() {
    let mut recovery_pending = true;
    let first = classify_trade_batch(vec![trade(1), trade(2)], &mut recovery_pending);
    assert!(matches!(first, FeedEvent::Backfilled(trades) if trades.len() == 2));
    assert!(!recovery_pending);

    let second = classify_trade_batch(vec![trade(3)], &mut recovery_pending);
    assert!(matches!(second, FeedEvent::LiveBatch(trades) if trades.len() == 1));
}

#[test]
fn batch_after_recovery_timeout_is_live() {
    let mut recovery_pending = false;
    let event = classify_trade_batch(vec![trade(1)], &mut recovery_pending);
    assert!(matches!(event, FeedEvent::LiveBatch(trades) if trades.len() == 1));
}
