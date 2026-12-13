use super::*;

/// An in-memory source that mimics Binance's `aggTrades` paging semantics.
struct FakeSource {
    /// Trades ascending by agg_id.
    trades: Vec<AggTrade>,
}

impl FakeSource {
    /// `count` trades with agg_ids `1..=count`.
    fn with_count(count: u64) -> Self {
        let trades = (1..=count)
            .map(|id| AggTrade {
                agg_id: id,
                price: "100.0".to_string(),
                quantity: "1.0".to_string(),
                trade_time_ms: 1_000 + id as i64,
                is_buyer_maker: id % 2 == 0,
            })
            .collect();
        Self { trades }
    }
}

impl AggTradeSource for FakeSource {
    async fn fetch(
        &self,
        _symbol: &str,
        from_id: Option<u64>,
        limit: u32,
    ) -> Result<Vec<AggTrade>, FeedError> {
        let limit = limit as usize;
        let page = match from_id {
            None => {
                let start = self.trades.len().saturating_sub(limit);
                self.trades[start..].to_vec()
            }
            Some(f) => self
                .trades
                .iter()
                .filter(|t| t.agg_id >= f)
                .take(limit)
                .cloned()
                .collect(),
        };
        Ok(page)
    }
}

#[tokio::test]
async fn backfill_within_one_page_returns_the_most_recent() {
    let source = FakeSource::with_count(500);
    let trades = backfill(&source, "BTCUSDT", 50).await.unwrap();
    assert_eq!(trades.len(), 50);
    assert_eq!(trades.first().unwrap().agg_id, 451);
    assert_eq!(trades.last().unwrap().agg_id, 500);
}

#[tokio::test]
async fn backfill_pages_backward_across_multiple_requests() {
    let source = FakeSource::with_count(2500);
    let trades = backfill(&source, "BTCUSDT", 1500).await.unwrap();
    assert_eq!(trades.len(), 1500);
    // Most recent 1500 of 2500 = ids 1001..=2500, strictly ascending.
    assert_eq!(trades.first().unwrap().agg_id, 1001);
    assert_eq!(trades.last().unwrap().agg_id, 2500);
    for pair in trades.windows(2) {
        assert!(pair[1].agg_id > pair[0].agg_id);
    }
}

#[tokio::test]
async fn backfill_returns_all_when_history_is_short() {
    let source = FakeSource::with_count(30);
    let trades = backfill(&source, "BTCUSDT", 1000).await.unwrap();
    assert_eq!(trades.len(), 30);
}

#[tokio::test]
async fn backfill_of_empty_symbol_is_empty() {
    let source = FakeSource::with_count(0);
    let trades = backfill(&source, "BTCUSDT", 100).await.unwrap();
    assert!(trades.is_empty());
}

#[tokio::test]
async fn map_error_fails_fast() {
    let source = FakeSource {
        trades: vec![AggTrade {
            agg_id: 1,
            price: "oops".to_string(),
            quantity: "1.0".to_string(),
            trade_time_ms: 0,
            is_buyer_maker: false,
        }],
    };
    let err = backfill(&source, "BTCUSDT", 10).await.unwrap_err();
    assert!(matches!(err, FeedError::Map(_)), "{err}");
}

#[tokio::test]
async fn backfill_before_returns_the_trades_just_before_the_id() {
    let source = FakeSource::with_count(2500);
    // The 500 trades immediately older than id 2000 are ids 1500..=1999.
    let trades = backfill_before(&source, "BTCUSDT", 2000, 500)
        .await
        .unwrap();
    assert_eq!(trades.len(), 500);
    assert_eq!(trades.first().unwrap().agg_id, 1500);
    assert_eq!(trades.last().unwrap().agg_id, 1999);
    for pair in trades.windows(2) {
        assert!(pair[1].agg_id > pair[0].agg_id);
    }
}

#[tokio::test]
async fn backfill_before_pages_backward_across_multiple_requests() {
    let source = FakeSource::with_count(2500);
    // 1500 older than 2000 spans two pages: ids 500..=1999.
    let trades = backfill_before(&source, "BTCUSDT", 2000, 1500)
        .await
        .unwrap();
    assert_eq!(trades.len(), 1500);
    assert_eq!(trades.first().unwrap().agg_id, 500);
    assert_eq!(trades.last().unwrap().agg_id, 1999);
}

#[tokio::test]
async fn backfill_before_returns_all_when_older_history_is_short() {
    let source = FakeSource::with_count(30);
    // Only ids 1..=9 are older than 10, fewer than the 100 requested.
    let trades = backfill_before(&source, "BTCUSDT", 10, 100).await.unwrap();
    assert_eq!(trades.len(), 9);
    assert_eq!(trades.first().unwrap().agg_id, 1);
    assert_eq!(trades.last().unwrap().agg_id, 9);
}

#[tokio::test]
async fn backfill_before_the_first_trade_is_empty() {
    let source = FakeSource::with_count(500);
    assert!(
        backfill_before(&source, "BTCUSDT", 1, 100)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        backfill_before(&source, "BTCUSDT", 0, 100)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn backfill_before_zero_count_is_empty() {
    let source = FakeSource::with_count(500);
    assert!(
        backfill_before(&source, "BTCUSDT", 200, 0)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn backfill_before_fails_fast_on_bad_data() {
    let source = FakeSource {
        trades: vec![
            AggTrade {
                agg_id: 1,
                price: "oops".to_string(),
                quantity: "1.0".to_string(),
                trade_time_ms: 0,
                is_buyer_maker: false,
            },
            AggTrade {
                agg_id: 2,
                price: "100.0".to_string(),
                quantity: "1.0".to_string(),
                trade_time_ms: 1,
                is_buyer_maker: false,
            },
        ],
    };
    let err = backfill_before(&source, "BTCUSDT", 2, 10)
        .await
        .unwrap_err();
    assert!(matches!(err, FeedError::Map(_)), "{err}");
}

#[tokio::test]
#[ignore = "hits the live Binance REST API; run manually with --ignored"]
async fn live_backfill_returns_ordered_trades() {
    let source = BinanceHttp::new();
    let trades = backfill(&source, "BTCUSDT", 50).await.unwrap();
    assert!(!trades.is_empty());
    for pair in trades.windows(2) {
        assert!(pair[1].agg_id > pair[0].agg_id);
    }
}
