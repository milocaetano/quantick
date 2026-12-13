use super::*;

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
    let source = BinanceHttp::with_market_base(BinanceMarket::UsdM, "http://127.0.0.1:1");
    let (tx, mut rx) = mpsc::channel(2);
    let (capabilities, _caps) = watch::channel(ProviderKind::BinanceFutures.capabilities());
    for _ in 0..2 {
        assert_eq!(
            load_older(
                &source,
                "BTCUSDT.p",
                Some(1_550),
                true,
                1000,
                &tx,
                &capabilities
            )
            .await,
            (Some(1_550), true)
        );
        assert!(
            matches!(rx.recv().await, Some(FeedEvent::HistoryPrepended(trades)) if trades.is_empty())
        );
    }
}

/// The control plane reads why paging stopped, not only that it did.
#[test]
fn the_retention_boundary_withdraws_paging_and_labels_why() {
    let (capabilities, caps) = watch::channel(ProviderKind::BinanceFutures.capabilities());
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
