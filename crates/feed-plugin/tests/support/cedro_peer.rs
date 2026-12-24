//! A fake `cedro-crystal` plugin peer serving one scripted `WINFUT` session:
//! Hello, quote reference, tape backfill and a live print, book snapshot and
//! delta, one OHLCV bar, then Shutdown once the host's last subscriber drops.
//! Shared by `quantick-feed-plugin`'s and `quantick-feed`'s pipeline tests.

use quantick_feed_plugin::{
    HostToPluginMsg, PLUGIN_PROTOCOL_VERSION_V1, PluginBookLevelWire, PluginCandleWire,
    PluginCapabilitiesWire, PluginDataMode, PluginNoticeLevel, PluginToHostMsg, PluginTradeSide,
    PluginTradeWire,
};
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

async fn send_msg(w: &mut tokio::net::tcp::OwnedWriteHalf, msg: &PluginToHostMsg) {
    let mut line = serde_json::to_string(msg).expect("serialize plugin msg");
    line.push('\n');
    w.write_all(line.as_bytes())
        .await
        .expect("write plugin msg");
    w.flush().await.expect("flush plugin msg");
}

/// Dials the host on loopback `port`, authenticates with `secret` and plays the session.
pub async fn serve_winfut(port: u16, secret: String) {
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
            secret,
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
            execution: None,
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
    let ohlcv_cmd: HostToPluginMsg = serde_json::from_str(line.trim()).expect("parse fetch ohlcv");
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
        let msg: HostToPluginMsg = serde_json::from_str(line.trim()).expect("parse teardown cmd");
        if msg == HostToPluginMsg::Shutdown {
            saw_shutdown = true;
        }
    }
    assert!(
        saw_shutdown,
        "hub must send Shutdown once its last subscriber drops"
    );
}
