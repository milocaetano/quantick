use super::*;
use quantick_sources::config::starting_capabilities;

#[test]
fn a_price_filter_tick_names_the_decimals_without_its_padding() {
    let tick = |text: &str| decimals_of_tick(text.parse().unwrap());
    assert_eq!(tick("0.01000000"), 2);
    assert_eq!(tick("0.10000000"), 1);
    assert_eq!(tick("1.00000000"), 0);
    assert_eq!(tick("0.00001000"), 5);
}

#[tokio::test]
async fn a_known_retention_boundary_answers_retries_without_another_http_request() {
    let (mut feed, mut rx, _notices) = running_feed();
    feed.history_retention_limited = true;
    for _ in 0..2 {
        assert!(feed.load_older(1_000, 1).await.is_continue());
        assert_eq!(feed.earliest_id, Some(1));
        assert!(
            matches!(rx.recv().await, Some(FeedEvent::HistoryPrepended(trades)) if trades.is_empty())
        );
    }
}

/// The control plane reads why paging stopped, not only that it did.
#[test]
fn the_retention_boundary_withdraws_paging_and_labels_why() {
    let (capabilities, caps) = watch::channel(starting_capabilities("binance-futures"));
    assert_eq!(caps.borrow().history_boundary, None);
    withdraw_paging(&capabilities, "BTCUSDT.p");
    let caps = *caps.borrow();
    assert!(!caps.history_paging);
    assert_eq!(
        caps.history_boundary,
        Some(quantick_sources::config::HistoryBoundary::VenueRetention)
    );
}

#[test]
fn book_depth_defaults_and_clamps_the_environment_value() {
    assert_eq!(parse_book_depth(None), DEFAULT_BOOK_DEPTH);
    assert_eq!(parse_book_depth(Some("")), DEFAULT_BOOK_DEPTH);
    assert_eq!(parse_book_depth(Some("invalid")), DEFAULT_BOOK_DEPTH);
    assert_eq!(parse_book_depth(Some("0")), 1);
    assert_eq!(parse_book_depth(Some("2500")), 2_500);
    assert_eq!(parse_book_depth(Some("999999")), MAX_DEPTH_LIMIT);
}

/// A connected feed with a book and a candle fetch running, its events and its
/// notices. No venue answers its requests.
fn running_feed() -> (
    BinanceLoop,
    mpsc::Receiver<FeedEvent>,
    mpsc::Receiver<FeedNotice>,
) {
    let (tx, rx) = mpsc::channel(4);
    let (book_tx, _book_rx) = mpsc::channel(4);
    let (notice_tx, notices) = mpsc::channel(4);
    let (ohlcv_tx, _ohlcv_rx) = mpsc::channel(1);
    let (older_retry, _older_due) = mpsc::channel(1);
    let (capabilities, _caps) = watch::channel(starting_capabilities("binance-futures"));
    let feed = BinanceLoop {
        symbol: "BTCUSDT.p".to_owned(),
        tx,
        book_tx,
        notice_tx,
        book_capture: Some(BookCaptureTask {
            initial_generation: 1,
            handle: tokio::spawn(std::future::pending()),
        }),
        ohlcv_tx,
        ohlcv_task: Some(tokio::spawn(std::future::pending())),
        ever_connected: true,
        opening: false,
        capabilities,
        http: BinanceHttp::with_market_base(BinanceMarket::UsdM, "http://127.0.0.1:1"),
        klines: BinanceKlineHttp::for_market(BinanceMarket::UsdM),
        earliest_id: Some(1),
        history_retention_limited: false,
        older_retry,
        snapshot_limit: 100,
        continuity: Default::default(),
        admission: RecentTradeIds::default(),
    };
    (feed, rx, notices)
}

/// A book restart replaces the book's own task. The trade stream, its link and
/// a running candle fetch are not touched.
#[tokio::test]
async fn a_book_restart_leaves_the_trades_the_link_and_the_candles_alone() {
    let (mut feed, mut rx, mut notices) = running_feed();
    let restart = FeedCommand::RestartBookCapture {
        initial_generation: 2,
    };
    assert!(feed.on_command(Some(restart)).await.is_continue());
    let book = feed.book_capture.take().expect("a new book task");
    // Before its first poll: a test dials no venue.
    book.handle.abort();
    assert_eq!(book.initial_generation, 2);
    assert!(notices.try_recv().is_err(), "the link did not drop");
    assert!(rx.try_recv().is_err(), "no refill and no gap");
    let candles = feed.ohlcv_task.take().expect("the candle fetch");
    assert!(!candles.is_finished());
    candles.abort();
    let trade = Trade {
        agg_id: 2,
        timestamp_ms: 2,
        price: rust_decimal::Decimal::ONE,
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    assert!(feed.on_trade(trade).await.is_continue());
    assert!(matches!(rx.try_recv(), Ok(FeedEvent::Live(print)) if print.agg_id == 2));
}

/// A second candle request is refused without the reply channel, which only the
/// feed's own loop empties, and the running fetch keeps its slot.
#[tokio::test]
async fn a_refused_candle_request_neither_blocks_the_feed_nor_frees_the_slot() {
    let (mut feed, mut rx, _notices) = running_feed();
    let (ohlcv_tx, _full) = mpsc::channel(1);
    let waiting = quantick_sources::ohlcv::OhlcvSlice::More;
    ohlcv_tx.try_send((60_000, Vec::new(), waiting)).unwrap();
    feed.ohlcv_tx = ohlcv_tx;
    for _ in 0..2 {
        let request = FeedCommand::FetchOhlcv {
            interval_ms: 60_000,
            span_ms: 60_000,
            slice_ms: None,
            before_ms: None,
        };
        let answered = feed.on_command(Some(request));
        let flow = tokio::time::timeout(std::time::Duration::from_secs(5), answered).await;
        assert!(flow.expect("the feed went on").is_continue());
        let refused = quantick_sources::ohlcv::OhlcvSlice::Refused;
        assert!(
            matches!(rx.try_recv(), Ok(FeedEvent::OhlcvHistory { slice, .. }) if slice == refused)
        );
        assert!(feed.ohlcv_task.is_some());
    }
}

/// The built-in feeds beside `plugins/binance`. Goes when they do.
#[path = "binance_parity_tests.rs"]
mod parity;
