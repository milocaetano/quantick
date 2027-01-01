//! Deterministic end-to-end integration test for the B3 mini-index (`WINFUT`)
//! Cedro provider plugin pipeline through [`PluginSessionHub`].
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use quantick_engine::{DealSample, Side};
use quantick_orderbook::{DepthEvent, DepthStatus};
use quantick_plugin_host::{
    PluginNotice, PluginSessionHub, SubscriberCommand, connect_accepted_stream, generate_secret_hex,
};
use quantick_sources::feed_event::FeedEvent;
use quantick_sources::ohlcv::OhlcvSlice;
use rust_decimal::Decimal;
use tokio::net::TcpListener;
use tokio::time::timeout;

#[path = "support/cedro_peer.rs"]
mod cedro_peer;

#[tokio::test]
async fn cedro_winfut_full_pipeline_over_plugin_session_hub() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("generate secret");

    let peer = tokio::spawn(cedro_peer::serve_winfut(port, secret.clone()));

    let (stream, _) = listener.accept().await.expect("accept plugin");
    let (hello, transport) =
        connect_accepted_stream(stream, "cedro-crystal", &secret, Duration::from_secs(3))
            .await
            .expect("handshake");
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    let mut sub = hub.subscribe("WINFUT", Some(100)).expect("subscribe");

    let notice = timeout(Duration::from_secs(2), sub.notices.recv())
        .await
        .expect("notice timeout")
        .expect("notice open");
    assert_eq!(notice, PluginNotice::Connected);

    // QuoteReference emits PriceDecimals(0) and DayReference(Some(..)).
    let mut saw_backfill = false;
    let mut saw_live = false;
    let mut readings = Vec::new();
    while !(saw_backfill && saw_live) {
        let ev = timeout(Duration::from_secs(2), sub.events.recv())
            .await
            .expect("event timeout")
            .expect("events open");
        match ev {
            FeedEvent::Backfilled(trades) => {
                assert_eq!(trades.len(), 1);
                assert_eq!(trades[0].price, Decimal::new(129_995, 0));
                saw_backfill = true;
            }
            FeedEvent::Live(trade) => {
                assert_eq!(trade.price, Decimal::new(130_000, 0));
                assert_eq!(trade.quantity, Decimal::new(5, 0));
                assert_eq!(trade.side, Side::Buy);
                saw_live = true;
            }
            // The live print opens a new tape second: the deals before it arrive first.
            FeedEvent::DealCounter(sample) if !saw_live => readings.push(sample),
            FeedEvent::PriceDecimals(d) => assert_eq!(d, 0),
            FeedEvent::DayReference(Some(_)) => {}
            FeedEvent::VenueLast { price, .. } => {
                assert!(!saw_live, "the live print answered it");
                assert_eq!(price, Decimal::new(130_000, 0));
            }
            _ => panic!("unexpected FeedEvent before book/ohlcv"),
        }
    }
    assert_eq!(
        readings,
        [DealSample {
            time_ms: 1_700_000_000_100,
            session_deals: 1
        }]
    );

    // Enable book capture and verify Snapshot (with price_step = 5) + Update.
    sub.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        })
        .await
        .expect("enable book");

    let mut saw_snapshot = false;
    let mut saw_update = false;
    while !(saw_snapshot && saw_update) {
        let ev = timeout(Duration::from_secs(2), sub.book_events.recv())
            .await
            .expect("book timeout")
            .expect("book open");
        match ev {
            DepthEvent::Status {
                status: DepthStatus::Connecting | DepthStatus::Synchronized { .. },
                ..
            } => {}
            DepthEvent::Snapshot {
                symbol,
                price_step,
                snapshot,
                ..
            } => {
                assert_eq!(symbol, "WINFUT");
                assert_eq!(price_step, Some(Decimal::new(5, 0)));
                assert_eq!(snapshot.bids().len(), 1);
                assert_eq!(snapshot.asks().len(), 1);
                saw_snapshot = true;
            }
            DepthEvent::Update { symbol, delta, .. } => {
                assert_eq!(symbol, "WINFUT");
                assert_eq!(delta.bids()[0].quantity(), Decimal::new(55, 0));
                saw_update = true;
            }
            other => panic!("unexpected depth event: {other:?}"),
        }
    }

    // Request OHLCV history and verify OhlcvHistory response.
    sub.commands
        .send(SubscriberCommand::FetchOhlcv {
            interval_ms: 60_000,
            span_ms: 3_600_000,
            before_ms: None,
        })
        .await
        .expect("fetch ohlcv");

    let ohlcv = timeout(Duration::from_secs(2), sub.events.recv())
        .await
        .expect("ohlcv timeout")
        .expect("events open");
    match ohlcv {
        FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice,
        } => {
            assert_eq!(interval_ms, 60_000);
            assert_eq!(bars.len(), 1);
            assert_eq!(bars[0].close, Decimal::new(130_000, 0));
            assert_eq!(slice, OhlcvSlice::Last { complete: true });
        }
        _ => panic!("expected FeedEvent::OhlcvHistory"),
    }

    drop(sub);
    timeout(Duration::from_secs(3), peer)
        .await
        .expect("peer join timeout")
        .expect("peer task ok");
}
