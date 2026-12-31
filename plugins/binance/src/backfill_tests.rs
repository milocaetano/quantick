use super::*;
use tokio::time::Instant;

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

/// The prints alone, where coverage is not what is under test.
async fn backfill<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    target: usize,
) -> Result<Vec<Trade>, FeedError> {
    Ok(backfill_with_boundary(source, symbol, target).await?.trades)
}

async fn backfill_before<S: AggTradeSource>(
    source: &S,
    symbol: &str,
    before_id: u64,
    count: usize,
) -> Result<Vec<Trade>, FeedError> {
    let batch = backfill_before_with_boundary(source, symbol, before_id, count).await?;
    Ok(batch.trades)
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
    let source = BinanceHttp::for_market(crate::BinanceMarket::Spot);
    let trades = backfill(&source, "BTCUSDT", 50).await.unwrap();
    assert!(!trades.is_empty());
    for pair in trades.windows(2) {
        assert!(pair[1].agg_id > pair[0].agg_id);
    }
}

/// [`FakeSource`] whose request at `refused` answers `error`, counting requests.
struct Refusing {
    source: FakeSource,
    refused: Option<u64>,
    answer: Result<Vec<AggTrade>, FeedError>,
    times: std::cell::Cell<u32>,
    asked: std::cell::Cell<u32>,
}

impl AggTradeSource for Refusing {
    async fn fetch(
        &self,
        symbol: &str,
        from_id: Option<u64>,
        limit: u32,
    ) -> Result<Vec<AggTrade>, FeedError> {
        self.asked.set(self.asked.get() + 1);
        if from_id == self.refused && self.times.get() > 0 {
            self.times.set(self.times.get() - 1);
            return self.answer.clone();
        }
        self.source.fetch(symbol, from_id, limit).await
    }
}

fn refusing(refused: Option<u64>, times: u32, retry_after: u64) -> Refusing {
    Refusing {
        source: FakeSource::with_count(20_000),
        refused,
        answer: Err(FeedError::RateLimited {
            retry_after: Some(Duration::from_secs(retry_after)),
        }),
        times: std::cell::Cell::new(times),
        asked: std::cell::Cell::new(0),
    }
}

fn ids(trades: &[Trade]) -> Vec<u64> {
    trades.iter().map(|trade| trade.agg_id).collect()
}

#[tokio::test]
async fn nine_pages_cost_nine_requests_and_leave_no_hole() {
    let source = refusing(None, 0, 1);
    let trades = backfill(&source, "BTCUSDT", 9_000).await.unwrap();
    assert_eq!(ids(&trades), (11_001..=20_000).collect::<Vec<_>>());
    assert_eq!(source.asked.get(), 9);
}

/// A refused or empty older page is not asked for again: the opening keeps the
/// newer trades, which have no hole, and drops what came back from behind it.
#[tokio::test]
async fn a_refused_older_page_keeps_the_newer_ones_whole() {
    let refused = refusing(Some(16_001), 1, 1);
    let empty = Refusing {
        answer: Ok(Vec::new()),
        ..refusing(Some(16_001), 1, 1)
    };
    for source in [refused, empty] {
        let batch = backfill_with_boundary(&source, "BTCUSDT", 9_000)
            .await
            .unwrap();
        assert_eq!(ids(&batch.trades), (17_001..=20_000).collect::<Vec<_>>());
        assert!(
            !batch.retention_limited,
            "older trades can still be asked for"
        );
        assert_eq!(source.asked.get(), 9);
    }
}

#[tokio::test(start_paused = true)]
async fn the_newest_page_waits_as_the_venue_asks_and_gives_up_on_a_ban() {
    for (case, times, retry_after, asked, waited) in [
        ("asked twice to wait", 2, 3, 3, 6),
        ("refused every time", 9, 1, 4, 3),
        ("a ban longer than the cap", 1, 60, 1, 0),
    ] {
        let source = refusing(None, times, retry_after);
        let start = Instant::now();
        let answer = backfill(&source, "BTCUSDT", 1_000).await;
        assert_eq!(answer.is_ok(), times == 2, "{case}");
        assert_eq!(source.asked.get(), asked, "{case}");
        assert_eq!(start.elapsed().as_secs(), waited, "{case}");
    }
}

#[tokio::test]
async fn missing_trades_are_read_by_id_across_pages() {
    let source = refusing(None, 0, 1);
    let trades = fetch_missing(&source, "BTCUSDT", 5_000..7_500).await;
    assert_eq!(ids(&trades), (5_000..7_500).collect::<Vec<_>>());
    let source = refusing(Some(6_000), 1, 1);
    let trades = fetch_missing(&source, "BTCUSDT", 5_000..7_500).await;
    assert_eq!(
        ids(&trades),
        (5_000..6_000).collect::<Vec<_>>(),
        "a refusal keeps what came before it"
    );
}

/// After a refusal nothing is sent to that host until the longest wait named
/// is over: not by the refused client, and not by the candle or book clients.
#[tokio::test]
async fn a_refusal_silences_every_client_of_the_host() {
    use crate::depth::{BinanceDepthHttp, DepthSnapshotSource as _};
    use crate::klines::{BinanceKlineHttp, KlineSource as _};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    for status in ["429 Too Many Requests", "418 I'm a teapot"] {
        let venue = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", venue.local_addr().unwrap());
        let http = BinanceHttp::with_market_base(crate::BinanceMarket::Spot, base.clone());
        let server = tokio::spawn(async move {
            let mut asked = Vec::new();
            for _ in 0..2 {
                let (mut socket, _) = venue.accept().await.unwrap();
                let _ = socket.read(&mut [0; 4096]).await.unwrap();
                asked.push(socket);
            }
            for (mut socket, wait) in asked.into_iter().zip([30, 1]) {
                let answer = format!(
                    "HTTP/1.1 {status}\r\nRetry-After: {wait}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
            // The listener is gone: a third request could only fail to connect.
        });
        let ask = || http.fetch("BTCUSDT", None, 1);
        let refused = tokio::join!(ask(), ask());
        server.await.unwrap();
        let limited = |answer: &Result<Vec<AggTrade>, FeedError>| {
            matches!(answer, Err(FeedError::RateLimited { .. }))
        };
        assert!(limited(&refused.0) && limited(&refused.1), "{refused:?}");
        let Err(FeedError::RateLimited {
            retry_after: Some(left),
        }) = ask().await
        else {
            panic!("{status}: the refused client is held back");
        };
        assert!(left > Duration::from_secs(10), "{status}: {left:?} left");
        let klines = BinanceKlineHttp::with_market_base(crate::BinanceMarket::Spot, base.clone());
        let candles = klines.fetch("BTCUSDT", "1m", 0, 1, 1).await;
        assert!(
            matches!(candles, Err(FeedError::RateLimited { .. })),
            "{candles:?}"
        );
        let depth = BinanceDepthHttp::with_market_base(crate::BinanceMarket::Spot, base);
        let book = depth.fetch_depth("BTCUSDT", 5).await.unwrap_err();
        assert!(book.to_string().contains("rate limited"), "{book}");
    }
}

/// A venue that takes the connection and never answers fails the request, so
/// the chart opens on the live tape.
#[tokio::test(start_paused = true)]
async fn a_request_that_is_never_answered_fails() {
    // Never accepted: the system completes the TCP connection by itself.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source = BinanceHttp::with_market_base(
        crate::BinanceMarket::Spot,
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let opening = backfill_with_boundary(&source, "BTCUSDT", 1_000);
    let result = tokio::time::timeout(Duration::from_secs(3_600), opening)
        .await
        .expect("a request has a limit");
    assert!(matches!(result, Err(FeedError::Http(_))), "{result:?}");
}
