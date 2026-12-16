//! Deterministic end-to-end integration test for the B3 mini-index (`WINFUT`)
//! Cedro provider plugin pipeline through [`PluginSessionHub`].
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

use std::time::Duration;

use quantick_engine::{DealSample, Side};
use quantick_feed_plugin::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginBookLevelWire, PluginCandleWire,
    PluginCapabilitiesWire, PluginDataMode, PluginNotice, PluginNoticeLevel, PluginSessionHub,
    PluginToHostMsg, PluginTradeSide, PluginTradeWire, SubscriberCommand, connect_accepted_stream,
    generate_secret_hex,
};
use quantick_orderbook::{DepthEvent, DepthStatus};
use quantick_sources::feed_event::FeedEvent;
use quantick_sources::ohlcv::OhlcvSlice;
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

async fn send_msg(w: &mut tokio::net::tcp::OwnedWriteHalf, msg: &PluginToHostMsg) {
    let mut line = serde_json::to_string(msg).expect("serialize plugin msg");
    line.push('\n');
    w.write_all(line.as_bytes())
        .await
        .expect("write plugin msg");
    w.flush().await.expect("flush plugin msg");
}

#[tokio::test]
async fn cedro_winfut_full_pipeline_over_plugin_session_hub() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("generate secret");
    let peer_secret = secret.clone();

    let peer = tokio::spawn(async move {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect to host");
        let (r, mut w) = stream.into_split();
        let mut reader = BufReader::new(r);

        // 1. Canonical Protocol v1 Hello for cedro-crystal.
        send_msg(
            &mut w,
            &PluginToHostMsg::Hello {
                protocol: PLUGIN_PROTOCOL_VERSION_V1,
                plugin_id: "cedro-crystal".to_string(),
                version: "0.1.0".to_string(),
                secret: peer_secret,
                data_mode: PluginDataMode::Realtime,
                capabilities: PluginCapabilitiesWire {
                    book_capture: true,
                    history_paging: true,
                    traded_volume: true,
                    deal_counter: true,
                    ohlcv_history: true,
                    ohlcv_aggressor_split: true,
                    native_candle_intervals: true,
                    order_routing: false,
                },
            },
        )
        .await;

        // 2. Wait for SubscribeTape("WINFUT").
        let mut line = String::new();
        reader.read_line(&mut line).await.expect("read subscribe");
        let cmd: HostToPluginMsg = serde_json::from_str(line.trim()).expect("parse subscribe");
        assert!(matches!(
            cmd,
            HostToPluginMsg::SubscribeTape { ref symbol, .. } if symbol == "WINFUT"
        ));

        send_msg(
            &mut w,
            &PluginToHostMsg::Notice {
                level: PluginNoticeLevel::Connected,
                symbol: None,
                headline: None,
                next_step: None,
                unlisted: None,
            },
        )
        .await;

        // 3. Quote reference for WINFUT (tick_size = 5, realtime).
        send_msg(
            &mut w,
            &PluginToHostMsg::QuoteReference {
                symbol: "WINFUT".to_string(),
                timestamp_ms: 1_700_000_000_000,
                prev_close: Some(Decimal::new(129_800, 0)),
                open: Some(Decimal::new(129_900, 0)),
                high: Some(Decimal::new(130_200, 0)),
                low: Some(Decimal::new(129_750, 0)),
                last: Some(Decimal::new(130_000, 0)),
                tick_size: Some(Decimal::new(5, 0)),
                data_mode: PluginDataMode::Realtime,
            },
        )
        .await;

        // 4. Tape backfill + live trade at 130000 x 5 Buy.
        send_msg(
            &mut w,
            &PluginToHostMsg::TapeBackfill {
                symbol: "WINFUT".to_string(),
                trades: vec![PluginTradeWire {
                    timestamp_ms: 1_700_000_000_100,
                    price: Decimal::new(129_995, 0),
                    quantity: Decimal::new(10, 0),
                    side: PluginTradeSide::Sell,
                    trade_id: Some("bf-1".to_string()),
                    deal_count: Some(1),
                }],
                complete: true,
            },
        )
        .await;

        send_msg(
            &mut w,
            &PluginToHostMsg::Trade {
                symbol: "WINFUT".to_string(),
                trade: PluginTradeWire {
                    timestamp_ms: 1_700_000_001_000,
                    price: Decimal::new(130_000, 0),
                    quantity: Decimal::new(5, 0),
                    side: PluginTradeSide::Buy,
                    trade_id: Some("live-1".to_string()),
                    deal_count: Some(2),
                },
            },
        )
        .await;

        // 5. Wait for SubscribeBook("WINFUT") and reply with BookSnapshot + BookDelta.
        line.clear();
        reader
            .read_line(&mut line)
            .await
            .expect("read subscribe book");
        let book_cmd: HostToPluginMsg =
            serde_json::from_str(line.trim()).expect("parse subscribe book");
        assert!(matches!(
            book_cmd,
            HostToPluginMsg::SubscribeBook { ref symbol, .. } if symbol == "WINFUT"
        ));

        send_msg(
            &mut w,
            &PluginToHostMsg::BookSnapshot {
                symbol: "WINFUT".to_string(),
                timestamp_ms: 1_700_000_001_100,
                sequence: Some(100),
                bids: vec![PluginBookLevelWire {
                    price: Decimal::new(129_995, 0),
                    quantity: Decimal::new(40, 0),
                }],
                asks: vec![PluginBookLevelWire {
                    price: Decimal::new(130_000, 0),
                    quantity: Decimal::new(35, 0),
                }],
            },
        )
        .await;

        send_msg(
            &mut w,
            &PluginToHostMsg::BookDelta {
                symbol: "WINFUT".to_string(),
                timestamp_ms: 1_700_000_001_200,
                sequence: Some(101),
                bids: vec![PluginBookLevelWire {
                    price: Decimal::new(129_995, 0),
                    quantity: Decimal::new(55, 0),
                }],
                asks: Vec::new(),
            },
        )
        .await;

        // 6. Wait for FetchOhlcv and reply with OhlcvHistory.
        line.clear();
        reader.read_line(&mut line).await.expect("read fetch ohlcv");
        let ohlcv_cmd: HostToPluginMsg =
            serde_json::from_str(line.trim()).expect("parse fetch ohlcv");
        let request_id = match ohlcv_cmd {
            HostToPluginMsg::FetchOhlcv {
                request_id,
                ref symbol,
                interval_ms,
                ..
            } => {
                assert_eq!(symbol, "WINFUT");
                assert_eq!(interval_ms, 60_000);
                request_id
            }
            other => panic!("expected FetchOhlcv, got {other:?}"),
        };

        send_msg(
            &mut w,
            &PluginToHostMsg::OhlcvHistory {
                request_id,
                symbol: "WINFUT".to_string(),
                interval_ms: 60_000,
                candles: vec![PluginCandleWire {
                    open_time_ms: 1_700_000_000_000,
                    close_time_ms: 1_700_000_059_999,
                    open: Decimal::new(129_950, 0),
                    high: Decimal::new(130_050, 0),
                    low: Decimal::new(129_900, 0),
                    close: Decimal::new(130_000, 0),
                    volume: Decimal::new(500, 0),
                    buy_volume: Some(Decimal::new(300, 0)),
                    sell_volume: Some(Decimal::new(200, 0)),
                    trade_count: Some(80),
                }],
                is_last: true,
            },
        )
        .await;

        // 7. Drain shutdown sequence once the subscriber drops.
        let mut saw_shutdown = false;
        while !saw_shutdown {
            line.clear();
            let n = reader
                .read_line(&mut line)
                .await
                .expect("read teardown cmd");
            if n == 0 {
                break;
            }
            let msg: HostToPluginMsg =
                serde_json::from_str(line.trim()).expect("parse teardown cmd");
            if msg == HostToPluginMsg::Shutdown {
                saw_shutdown = true;
            }
        }
        assert!(saw_shutdown, "hub must send Shutdown when last tab drops");
    });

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
