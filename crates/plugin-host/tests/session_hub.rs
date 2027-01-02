//! Integration tests for `quantick-plugin-host` using an in-process fake
//! plugin speaking NDJSON over loopback TCP (no real subprocesses).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Duration;

use quantick_engine::Side;
use quantick_orderbook::{DepthEvent, DepthStatus, OrderBook};
use quantick_plugin_host::{
    BOOK_EVENT_CHANNEL_CAPACITY, HostToPluginMsg, MAX_LINE_BYTES, PLUGIN_PROTOCOL_VERSION_V1,
    PluginBookLevelWire, PluginCandleWire, PluginCapabilitiesWire, PluginNotice, PluginNoticeLevel,
    PluginSessionHub, PluginToHostMsg, PluginTradeSide, PluginTradeWire, SubscriberCommand,
    connect_accepted_stream, encode_host_line, generate_secret_hex, parse_plugin_line,
};
use quantick_sources::feed_event::FeedEvent;
use quantick_sources::ohlcv::OhlcvSlice;
use rust_decimal::Decimal;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

#[path = "support/hello.rs"]
mod hello;

struct FakePluginPeer {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl FakePluginPeer {
    async fn connect(port: u16) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect fake plugin");
        let _ = stream.set_nodelay(true);
        let (r, w) = stream.into_split();
        Self {
            reader: BufReader::new(r),
            writer: w,
        }
    }

    async fn send(&mut self, msg: &PluginToHostMsg) {
        let mut line = serde_json::to_string(msg).expect("encode plugin msg");
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .await
            .expect("write plugin msg");
        self.writer.flush().await.expect("flush plugin msg");
    }

    async fn send_raw(&mut self, line: &[u8]) {
        self.writer.write_all(line).await.expect("write raw line");
        self.writer.write_all(b"\n").await.expect("end raw line");
    }

    async fn trade(&mut self, timestamp_ms: i64) {
        self.send(&PluginToHostMsg::Trade {
            symbol: "WINZ26".to_string(),
            trade: PluginTradeWire {
                timestamp_ms,
                price: Decimal::ONE,
                quantity: Decimal::ONE,
                side: PluginTradeSide::Buy,
                trade_id: None,
                deal_count: None,
            },
        })
        .await;
    }

    async fn recv(&mut self) -> HostToPluginMsg {
        let mut line = String::new();
        let n = timeout(Duration::from_secs(3), self.reader.read_line(&mut line))
            .await
            .expect("timed out waiting for host msg")
            .expect("read host msg");
        assert!(n > 0, "unexpected EOF from host");
        serde_json::from_str(line.trim()).expect("parse host msg")
    }

    async fn assert_no_msg_within(&mut self, wait: Duration) {
        let mut line = String::new();
        let res = timeout(wait, self.reader.read_line(&mut line)).await;
        assert!(
            res.is_err(),
            "expected no message from host, but got: {line:?}"
        );
    }
}

async fn start_authenticated_hub(
    plugin_id: &str,
    caps: PluginCapabilitiesWire,
) -> (PluginSessionHub, FakePluginPeer) {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let secret = generate_secret_hex().expect("generate secret");

    let plugin_id_owned = plugin_id.to_string();
    let secret_clone = secret.clone();
    let peer_task = tokio::spawn(async move {
        let mut peer = FakePluginPeer::connect(port).await;
        peer.send(&hello::hello(&plugin_id_owned, secret_clone, caps))
            .await;
        peer
    });

    let (stream, _) = listener.accept().await.expect("accept plugin");
    let (hello, transport) =
        connect_accepted_stream(stream, plugin_id, &secret, Duration::from_secs(3))
            .await
            .expect("handshake succeeds");
    let peer = peer_task.await.expect("peer task");
    let hub = PluginSessionHub::from_transport(hello, transport, None);
    (hub, peer)
}

#[test]
fn framing_helpers_work() {
    let ping_line = encode_host_line(&HostToPluginMsg::Ping { seq: 7 }).expect("encode ping");
    assert_eq!(ping_line, r#"{"type":"ping","seq":7}"#);

    let pong = parse_plugin_line("{\"type\":\"pong\",\"seq\":7}\n").expect("parse pong");
    assert_eq!(pong, PluginToHostMsg::Pong { seq: 7 });
}

#[tokio::test]
async fn handshake_rejects_wrong_secret_and_wrong_protocol() {
    let cases = [
        (
            "wrong secret",
            PLUGIN_PROTOCOL_VERSION_V1,
            "cedro-crystal",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "secret verification",
        ),
        (
            "wrong protocol",
            99,
            "cedro-crystal",
            "valid-secret",
            "unsupported protocol",
        ),
        (
            "wrong plugin id",
            PLUGIN_PROTOCOL_VERSION_V1,
            "impostor-plugin",
            "valid-secret",
            "plugin id mismatch",
        ),
    ];

    for (label, protocol, sent_id, sent_secret, expected_err) in cases {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("bind loopback");
        let port = listener.local_addr().expect("local addr").port();

        let sent_id = sent_id.to_string();
        let sent_secret = sent_secret.to_string();
        let peer_task = tokio::spawn(async move {
            let mut peer = FakePluginPeer::connect(port).await;
            let mut hello = hello::hello(&sent_id, sent_secret, PluginCapabilitiesWire::default());
            if let PluginToHostMsg::Hello { protocol: sent, .. } = &mut hello {
                *sent = protocol;
            }
            peer.send(&hello).await;
        });

        let (stream, _) = listener.accept().await.expect("accept");
        let err = connect_accepted_stream(
            stream,
            "cedro-crystal",
            "valid-secret",
            Duration::from_secs(3),
        )
        .await
        .expect_err(&format!("case '{label}' must fail handshake"));
        assert!(
            err.to_string().contains(expected_err),
            "case '{label}': expected error containing '{expected_err}', got '{err}'"
        );
        let _ = peer_task.await;
    }
}

#[tokio::test]
async fn two_subscribers_on_same_symbol_deduplicate_subscribe_and_both_receive_trades() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            traded_volume: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;

    let mut sub1 = hub.subscribe("WINFUT", Some(500)).expect("sub 1");
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::SubscribeTape {
            symbol: "WINFUT".to_string(),
            backfill_count: Some(500),
        }
    );

    let mut sub2 = hub.subscribe("WINFUT", Some(500)).expect("sub 2");
    peer.assert_no_msg_within(Duration::from_millis(80)).await;

    peer.send(&PluginToHostMsg::Trade {
        symbol: "WINFUT".to_string(),
        trade: PluginTradeWire {
            timestamp_ms: 1_700_000_001_000,
            price: Decimal::new(131_500, 0),
            quantity: Decimal::new(10, 0),
            side: PluginTradeSide::Buy,
            trade_id: Some("tr-1".to_string()),
            deal_count: None,
        },
    })
    .await;

    for (idx, rx) in [(1, &mut sub1.events), (2, &mut sub2.events)] {
        let ev = timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("recv trade")
            .expect("channel open");
        match ev {
            FeedEvent::Live(trade) => {
                assert_eq!(trade.price, Decimal::new(131_500, 0), "sub {idx}");
                assert_eq!(trade.quantity, Decimal::new(10, 0), "sub {idx}");
                assert_eq!(trade.side, Side::Buy, "sub {idx}");
            }
            _ => panic!("sub {idx}: expected FeedEvent::Live"),
        }
    }

    // Dropping the first subscriber must NOT unsubscribe the symbol yet.
    drop(sub1);
    peer.assert_no_msg_within(Duration::from_millis(80)).await;

    // Dropping the last subscriber sends UnsubscribeTape followed by Shutdown.
    drop(sub2);
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(peer.recv().await, HostToPluginMsg::Shutdown);
}

#[tokio::test]
async fn book_capture_snapshot_and_delta_translate_to_depth_events() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            book_capture: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;

    let mut sub = hub.subscribe("WINFUT", None).expect("subscribe");
    let _ = peer.recv().await; // SubscribeTape

    sub.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 3,
        })
        .await
        .expect("enable book");

    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::SubscribeBook {
            symbol: "WINFUT".to_string(),
            depth: None,
        }
    );

    // First status is Connecting.
    let connecting = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("connecting status")
        .expect("open");
    assert_eq!(
        connecting,
        DepthEvent::Status {
            symbol: "WINFUT".to_string(),
            generation: 3,
            status: DepthStatus::Connecting,
        }
    );

    peer.send(&PluginToHostMsg::BookSnapshot {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_002_000,
        sequence: Some(10),
        bids: vec![PluginBookLevelWire {
            price: Decimal::new(131_495, 0),
            quantity: Decimal::new(25, 0),
        }],
        asks: vec![PluginBookLevelWire {
            price: Decimal::new(131_500, 0),
            quantity: Decimal::new(30, 0),
        }],
        coverage: None,
    })
    .await;

    let snap = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("snapshot")
        .expect("open");
    match snap {
        DepthEvent::Snapshot {
            symbol,
            generation,
            snapshot,
            ..
        } => {
            assert_eq!(symbol, "WINFUT");
            assert_eq!(generation, 3);
            assert_eq!(snapshot.last_update_id(), 10);
            assert_eq!(snapshot.bids().len(), 1);
            assert_eq!(snapshot.asks().len(), 1);
        }
        other => panic!("expected DepthEvent::Snapshot, got {other:?}"),
    }

    let synced = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("synced")
        .expect("open");
    assert_eq!(
        synced,
        DepthEvent::Status {
            symbol: "WINFUT".to_string(),
            generation: 3,
            status: DepthStatus::Synchronized {
                last_update_id: 10,
                bid_levels: 1,
                ask_levels: 1,
            },
        }
    );

    peer.send(&PluginToHostMsg::BookDelta {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_002_100,
        sequence: Some(11),
        bids: vec![PluginBookLevelWire {
            price: Decimal::new(131_495, 0),
            quantity: Decimal::new(40, 0),
        }],
        asks: Vec::new(),
    })
    .await;

    let update = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("delta")
        .expect("open");
    match update {
        DepthEvent::Update {
            symbol,
            generation,
            delta,
            ..
        } => {
            assert_eq!(symbol, "WINFUT");
            assert_eq!(generation, 3);
            assert_eq!(delta.final_update_id(), 11);
            assert_eq!(delta.previous_update_id(), Some(10));
            assert_eq!(delta.bids()[0].quantity(), Decimal::new(40, 0));
        }
        other => panic!("expected DepthEvent::Update, got {other:?}"),
    }

    // A second image (the plugin resubscribed) opens a new generation: the
    // order-flow history drops a repeated snapshot and every delta after it.
    peer.send(&PluginToHostMsg::BookSnapshot {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_003_000,
        sequence: Some(12),
        bids: vec![PluginBookLevelWire {
            price: Decimal::new(131_490, 0),
            quantity: Decimal::new(5, 0),
        }],
        asks: vec![PluginBookLevelWire {
            price: Decimal::new(131_495, 0),
            quantity: Decimal::new(6, 0),
        }],
        coverage: None,
    })
    .await;
    let resent = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("second snapshot")
        .expect("open");
    assert!(
        matches!(resent, DepthEvent::Snapshot { generation: 4, .. }),
        "expected a snapshot at generation 4, got {resent:?}"
    );
    let resynced = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("second synced")
        .expect("open");
    assert!(
        matches!(resynced, DepthEvent::Status { generation: 4, .. }),
        "expected a status at generation 4, got {resynced:?}"
    );

    drop(sub);
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeBook {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(peer.recv().await, HostToPluginMsg::Shutdown);
}

#[tokio::test]
async fn a_tab_that_stops_reading_is_told_its_gap_and_the_other_tab_misses_nothing() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut slow = hub.subscribe("WINZ26", None).expect("subscribe");
    let mut quick = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    let room = slow.events.max_capacity() as i64;
    let last = room + 12;
    for timestamp_ms in 1..=last {
        let trade = PluginTradeWire {
            timestamp_ms,
            price: Decimal::new(30, 0),
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
            trade_id: None,
            deal_count: None,
        };
        let symbol = "WINZ26".to_string();
        peer.send(&PluginToHostMsg::Trade { symbol, trade }).await;
        let heard = timeout(Duration::from_secs(2), quick.events.recv()).await;
        let Ok(Some(FeedEvent::Live(print))) = heard else {
            panic!("the tab that reads hears print {timestamp_ms}");
        };
        assert_eq!(print.timestamp_ms, timestamp_ms);
    }
    // No print follows: the hub's own timer tells the gap.
    for timestamp_ms in 1..=room {
        let heard = slow.events.recv().await;
        assert!(
            matches!(heard, Some(FeedEvent::Live(print)) if print.timestamp_ms == timestamp_ms)
        );
    }
    let told = timeout(Duration::from_secs(2), slow.events.recv()).await;
    let Ok(Some(FeedEvent::Continuity(told))) = told else {
        panic!("the gap is told");
    };
    let gap = told.gap.expect("bounds");
    assert_eq!((gap.from_ms, gap.to_ms), (room, last));
}

#[tokio::test]
async fn book_burst_resyncs_without_stalling_other_symbols() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            book_capture: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    sub.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        })
        .await
        .expect("enable book");
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::SubscribeBook { .. }
    ));
    let _ = sub.book_events.recv().await;
    peer.send(&PluginToHostMsg::BookSnapshot {
        symbol: "WINZ26".to_string(),
        timestamp_ms: 1,
        sequence: Some(1),
        bids: Vec::new(),
        asks: Vec::new(),
        coverage: None,
    })
    .await;
    let _ = sub.book_events.recv().await;
    let _ = sub.book_events.recv().await;

    // One more burst than the queue holds forces a resync image.
    let last = BOOK_EVENT_CHANNEL_CAPACITY as u64 + 346;
    for sequence in 2..=last {
        peer.send(&PluginToHostMsg::BookDelta {
            symbol: "WINZ26".to_string(),
            timestamp_ms: sequence as i64,
            sequence: Some(sequence),
            bids: Vec::new(),
            asks: Vec::new(),
        })
        .await;
    }
    timeout(Duration::from_secs(2), async {
        while sub.book_events.len() < BOOK_EVENT_CHANNEL_CAPACITY {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("book queue filled");

    let mut other = hub
        .subscribe("PETR4", None)
        .expect("other symbol subscribes");
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::SubscribeTape { symbol, .. } if symbol == "PETR4"
    ));
    peer.send(&PluginToHostMsg::Trade {
        symbol: "PETR4".to_string(),
        trade: PluginTradeWire {
            timestamp_ms: 603,
            price: Decimal::new(30, 0),
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
            trade_id: None,
            deal_count: None,
        },
    })
    .await;
    assert!(matches!(
        timeout(Duration::from_secs(2), other.events.recv())
            .await
            .expect("other symbol keeps moving"),
        Some(FeedEvent::Live(_))
    ));

    for sequence in 2..=(BOOK_EVENT_CHANNEL_CAPACITY as u64 + 1) {
        let event = timeout(Duration::from_secs(2), sub.book_events.recv())
            .await
            .expect("book update")
            .expect("book channel open");
        let DepthEvent::Update { delta, .. } = event else {
            panic!("expected book update, got {event:?}");
        };
        assert_eq!(delta.final_update_id(), sequence);
        assert_eq!(delta.previous_update_id(), Some(sequence - 1));
    }
    let image = timeout(Duration::from_secs(2), sub.book_events.recv())
        .await
        .expect("resync image")
        .expect("book channel open");
    let DepthEvent::Snapshot { snapshot, .. } = image else {
        panic!("expected resync snapshot, got {image:?}");
    };
    assert_eq!(snapshot.last_update_id(), last);
    assert!(matches!(
        timeout(Duration::from_secs(2), sub.book_events.recv())
            .await
            .expect("resync status"),
        Some(DepthEvent::Status {
            status: DepthStatus::Synchronized {
                last_update_id,
                ..
            },
            ..
        }) if last_update_id == last
    ));
}

#[tokio::test]
async fn execution_messages_leave_a_market_data_session_as_it_was() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    let capabilities = *sub.capabilities.borrow_and_update();

    for (deal, line) in (1_i64..).zip([
        r#"{"type":"exec_account","login":1,"server":"s","company":"c","trade_mode":"demo","margin_mode":"netting","currency":"BRL"}"#,
        r#"{"type":"exec_link","up":false,"sentence":"Broker link down."}"#,
        r#"{"type":"exec_status","entries":"blocked"}"#,
        r#"{"type":"order_report","id":"a","own":true,"symbol":"WINZ26","side":"buy","kind":"market","status":"filled","quantity":"2","filled":"2","avg_price":"9"}"#,
        r#"{"type":"position_report","symbol":"WINZ26","net":"2","avg_price":"9","inferred":false}"#,
        r#"{"type":"request_result","request":1,"ok":false}"#,
        r#"{"type":"flatten_result","request":3,"sent":true,"orders":[]}"#,
        r#"{"type":"exec_snapshot","request":2,"symbol":"WINZ26","orders":[],"position":{"symbol":"WINZ26","net":"2","inferred":false},"complete":true}"#,
    ]) {
        let message = parse_plugin_line(line).unwrap_or_else(|e| panic!("{line}: {e}"));
        peer.send(&message).await;
        peer.send(&PluginToHostMsg::Trade {
            symbol: "WINZ26".to_string(),
            trade: PluginTradeWire {
                timestamp_ms: deal,
                price: Decimal::from(deal),
                quantity: Decimal::ONE,
                side: PluginTradeSide::Buy,
                trade_id: None,
                deal_count: None,
            },
        })
        .await;
        // The hub reads in order, so the next event is the trade only if the
        // execution message before it produced none.
        let event = timeout(Duration::from_secs(2), sub.events.recv())
            .await
            .unwrap_or_else(|_| panic!("no trade after {line}"));
        let Some(FeedEvent::Live(trade)) = event else {
            panic!("expected only the trade after {line}");
        };
        assert_eq!(trade.price, Decimal::from(deal), "{line}");
    }
    assert!(sub.events.try_recv().is_err());
    assert!(sub.book_events.try_recv().is_err());
    assert!(sub.notices.try_recv().is_err());
    assert_eq!(*sub.capabilities.borrow(), capabilities);

    // The session is still up: it takes the unsubscribe and an orderly end.
    drop(sub);
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape { .. }
    ));
    assert_eq!(peer.recv().await, HostToPluginMsg::Shutdown);
}

#[tokio::test]
async fn unknown_flat_trade_carries_previous_aggressor_side() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    for (id, side) in [
        ("sell", PluginTradeSide::Sell),
        ("flat", PluginTradeSide::Unknown),
    ] {
        peer.send(&PluginToHostMsg::Trade {
            symbol: "WINZ26".to_string(),
            trade: PluginTradeWire {
                timestamp_ms: 1,
                price: Decimal::new(131_800, 0),
                quantity: Decimal::ONE,
                side,
                trade_id: Some(id.to_string()),
                deal_count: None,
            },
        })
        .await;
    }
    for _ in 0..2 {
        let event = timeout(Duration::from_secs(2), sub.events.recv())
            .await
            .expect("trade")
            .expect("feed open");
        let FeedEvent::Live(trade) = event else {
            panic!("expected live trade")
        };
        assert_eq!(trade.side, Side::Sell);
    }
}

#[tokio::test]
async fn fetch_ohlcv_routes_only_to_requesting_subscriber_and_broadcasts_attention_notice() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            ohlcv_history: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;

    let mut sub1 = hub.subscribe("WINFUT", None).expect("sub 1");
    let _ = peer.recv().await; // SubscribeTape
    let mut sub2 = hub.subscribe("WINFUT", None).expect("sub 2");

    sub1.commands
        .send(SubscriberCommand::FetchOhlcv {
            interval_ms: 60_000,
            span_ms: 3_600_000,
            before_ms: None,
        })
        .await
        .expect("fetch ohlcv");

    let req_id = match peer.recv().await {
        HostToPluginMsg::FetchOhlcv {
            request_id,
            symbol,
            interval_ms,
            span_ms,
            before_ms,
        } => {
            assert_eq!(symbol, "WINFUT");
            assert_eq!(interval_ms, 60_000);
            assert_eq!(span_ms, 3_600_000);
            assert_eq!(before_ms, None);
            request_id
        }
        other => panic!("expected FetchOhlcv, got {other:?}"),
    };

    peer.send(&PluginToHostMsg::OhlcvHistory {
        request_id: req_id,
        symbol: "WINFUT".to_string(),
        interval_ms: 60_000,
        candles: vec![PluginCandleWire {
            open_time_ms: 1_700_000_000_000,
            close_time_ms: 1_700_000_059_999,
            open: Decimal::new(131_000, 0),
            high: Decimal::new(131_200, 0),
            low: Decimal::new(130_950, 0),
            close: Decimal::new(131_150, 0),
            volume: Decimal::new(100, 0),
            buy_volume: None,
            sell_volume: None,
            trade_count: Some(42),
        }],
        is_last: true,
        incomplete: false,
    })
    .await;

    let ev = timeout(Duration::from_secs(2), sub1.events.recv())
        .await
        .expect("ohlcv recv")
        .expect("open");
    match ev {
        FeedEvent::OhlcvHistory {
            interval_ms,
            bars,
            slice,
        } => {
            assert_eq!(interval_ms, 60_000);
            assert_eq!(slice, OhlcvSlice::Last { complete: true });
            assert_eq!(bars.len(), 1);
            assert_eq!(bars[0].volume(), Decimal::new(100, 0));
            assert_eq!(bars[0].delta(), Decimal::ZERO);
            assert_eq!(bars[0].trade_count, 42);
        }
        _ => panic!("expected FeedEvent::OhlcvHistory"),
    }

    // Subscriber 2 must NOT receive subscriber 1's OHLCV response.
    assert!(
        timeout(Duration::from_millis(80), sub2.events.recv())
            .await
            .is_err(),
        "sub2 should not receive sub1's OhlcvHistory"
    );

    // Broadcast an Attention notice (e.g. Cedro E:6 duplicate login).
    peer.send(&PluginToHostMsg::Notice {
        level: PluginNoticeLevel::Attention,
        symbol: None,
        headline: Some("Cedro E:6 duplicate login detected".to_string()),
        next_step: Some("Close the other Cedro session and reconnect.".to_string()),
        unlisted: None,
    })
    .await;

    for (idx, rx) in [(1, &mut sub1.notices), (2, &mut sub2.notices)] {
        let notice = timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("notice recv")
            .expect("open");
        assert_eq!(
            notice,
            PluginNotice::Attention {
                headline: "Cedro E:6 duplicate login detected".to_string(),
                next_step: "Close the other Cedro session and reconnect.".to_string(),
                unlisted: None,
            },
            "sub {idx} should receive broadcast Attention notice"
        );
    }

    drop(sub1);
    drop(sub2);
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(peer.recv().await, HostToPluginMsg::Shutdown);
}

#[tokio::test]
async fn oversized_frame_without_newline_is_rejected_without_unbounded_allocation() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();

    let peer_task = tokio::spawn(async move {
        let mut stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let chunk = vec![b'a'; 64 * 1024];
        let mut remaining = MAX_LINE_BYTES + 1024;
        while remaining > 0 {
            let n = remaining.min(chunk.len());
            if stream.write_all(&chunk[..n]).await.is_err() {
                break;
            }
            remaining -= n;
        }
        let _ = stream.flush().await;
    });

    let (stream, _) = listener.accept().await.expect("accept");
    let err = connect_accepted_stream(stream, "cedro-crystal", "secret", Duration::from_secs(3))
        .await
        .expect_err("oversized newline-less frame must be rejected");
    assert!(
        err.to_string().contains("byte limit"),
        "expected byte limit error, got: {err}"
    );
    let _ = peer_task.await;
}

#[tokio::test]
async fn second_book_subscriber_receives_replayed_snapshot_and_applies_subsequent_deltas() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            book_capture: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;

    let mut sub1 = hub.subscribe("WINFUT", None).expect("sub 1");
    let _ = peer.recv().await; // SubscribeTape
    let mut sub2 = hub.subscribe("WINFUT", None).expect("sub 2");

    sub1.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        })
        .await
        .expect("sub1 enable book");
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::SubscribeBook {
            symbol: "WINFUT".to_string(),
            depth: None,
        }
    );

    peer.send(&PluginToHostMsg::BookSnapshot {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_002_000,
        sequence: Some(10),
        bids: vec![PluginBookLevelWire {
            price: Decimal::new(131_495, 0),
            quantity: Decimal::new(25, 0),
        }],
        asks: vec![PluginBookLevelWire {
            price: Decimal::new(131_500, 0),
            quantity: Decimal::new(30, 0),
        }],
        coverage: None,
    })
    .await;

    peer.send(&PluginToHostMsg::BookDelta {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_002_100,
        sequence: Some(11),
        bids: vec![PluginBookLevelWire {
            price: Decimal::new(131_495, 0),
            quantity: Decimal::new(40, 0),
        }],
        asks: Vec::new(),
    })
    .await;

    // Drain sub1 up to the delta so the hub has processed seq 11.
    for _ in 0..4 {
        let _ = timeout(Duration::from_secs(2), sub1.book_events.recv())
            .await
            .expect("sub1 book event")
            .expect("open");
    }

    // Now sub2 enables book capture on the already-active symbol.
    sub2.commands
        .send(SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 7,
        })
        .await
        .expect("sub2 enable book");
    peer.assert_no_msg_within(Duration::from_millis(80)).await;

    let mut book2 = OrderBook::new();

    let connecting = timeout(Duration::from_secs(2), sub2.book_events.recv())
        .await
        .expect("connecting")
        .expect("open");
    assert_eq!(
        connecting,
        DepthEvent::Status {
            symbol: "WINFUT".to_string(),
            generation: 7,
            status: DepthStatus::Connecting,
        }
    );

    let replayed = timeout(Duration::from_secs(2), sub2.book_events.recv())
        .await
        .expect("replayed snapshot")
        .expect("open");
    match replayed {
        DepthEvent::Snapshot {
            generation,
            snapshot,
            ..
        } => {
            assert_eq!(generation, 7);
            assert_eq!(snapshot.last_update_id(), 11);
            assert_eq!(snapshot.bids()[0].quantity(), Decimal::new(40, 0));
            book2
                .install_snapshot(snapshot)
                .expect("replayed snapshot initializes OrderBook");
        }
        other => panic!("expected replayed DepthEvent::Snapshot, got {other:?}"),
    }

    let synced = timeout(Duration::from_secs(2), sub2.book_events.recv())
        .await
        .expect("synced")
        .expect("open");
    assert_eq!(
        synced,
        DepthEvent::Status {
            symbol: "WINFUT".to_string(),
            generation: 7,
            status: DepthStatus::Synchronized {
                last_update_id: 11,
                bid_levels: 1,
                ask_levels: 1,
            },
        }
    );

    // Next live delta (seq 12) must apply cleanly onto sub2's initialized OrderBook.
    peer.send(&PluginToHostMsg::BookDelta {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_700_000_002_200,
        sequence: Some(12),
        bids: Vec::new(),
        asks: vec![PluginBookLevelWire {
            price: Decimal::new(131_500, 0),
            quantity: Decimal::new(55, 0),
        }],
    })
    .await;

    let next_delta = timeout(Duration::from_secs(2), sub2.book_events.recv())
        .await
        .expect("delta 12")
        .expect("open");
    match next_delta {
        DepthEvent::Update { delta, .. } => {
            assert_eq!(delta.previous_update_id(), Some(11));
            book2
                .apply_delta(&delta)
                .expect("subsequent delta applies cleanly without BookError::NotInitialized");
        }
        other => panic!("expected DepthEvent::Update, got {other:?}"),
    }

    drop(sub1);
    drop(sub2);
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeBook {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape {
            symbol: "WINFUT".to_string(),
        }
    );
    assert_eq!(peer.recv().await, HostToPluginMsg::Shutdown);
}

/// One tab restarts its book on a session two tabs share: it gets the kept book
/// at once, the plugin hears nothing, and the other tab's book and both tapes
/// go on.
#[tokio::test]
async fn a_book_restart_reaches_only_the_tab_that_asked() {
    let (hub, mut peer) = start_authenticated_hub(
        "cedro-crystal",
        PluginCapabilitiesWire {
            book_capture: true,
            ..PluginCapabilitiesWire::default()
        },
    )
    .await;
    let mut tabs = [
        hub.subscribe("WINFUT", None).expect("the restarting tab"),
        hub.subscribe("WINFUT", None).expect("the other tab"),
    ];
    let _ = peer.recv().await; // SubscribeTape
    for (tab, initial_generation) in tabs.iter().zip([1, 5]) {
        let enable = SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation,
        };
        tab.commands.send(enable).await.expect("enable book");
    }
    let _ = peer.recv().await; // SubscribeBook
    let level = |price: i64| PluginBookLevelWire {
        price: Decimal::from(price),
        quantity: Decimal::ONE,
    };
    peer.send(&PluginToHostMsg::BookSnapshot {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_000,
        sequence: Some(10),
        bids: vec![level(100)],
        asks: vec![level(105)],
        coverage: None,
    })
    .await;
    // Connecting, snapshot, synchronized.
    for tab in &mut tabs {
        for _ in 0..3 {
            next_book_event(&mut tab.book_events).await;
        }
    }

    let restart = SubscriberCommand::RestartBookCapture {
        initial_generation: 9,
    };
    tabs[0].commands.send(restart).await.expect("restart book");
    let mut restarted = Vec::new();
    for _ in 0..3 {
        restarted.push(next_book_event(&mut tabs[0].book_events).await);
    }
    assert!(
        matches!(
            &restarted[..],
            [
                DepthEvent::Status { generation: 9, status: DepthStatus::Connecting, .. },
                DepthEvent::Snapshot { generation: 9, snapshot, .. },
                DepthEvent::Status { generation: 9, status: DepthStatus::Synchronized { .. }, .. },
            ] if snapshot.last_update_id() == 10
        ),
        "{restarted:?}"
    );
    peer.assert_no_msg_within(Duration::from_millis(80)).await;

    peer.send(&PluginToHostMsg::BookDelta {
        symbol: "WINFUT".to_string(),
        timestamp_ms: 1_100,
        sequence: Some(11),
        bids: vec![level(95)],
        asks: Vec::new(),
    })
    .await;
    peer.send(&PluginToHostMsg::Trade {
        symbol: "WINFUT".to_string(),
        trade: PluginTradeWire {
            timestamp_ms: 1_200,
            price: Decimal::from(105),
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
            trade_id: None,
            deal_count: None,
        },
    })
    .await;
    for (tab, expected) in tabs.iter_mut().zip([9, 5]) {
        let next = next_book_event(&mut tab.book_events).await;
        assert!(
            matches!(&next, DepthEvent::Update { generation, .. } if *generation == expected),
            "the next change is the next event: {next:?}"
        );
        let print = timeout(Duration::from_secs(2), async {
            loop {
                match tab.events.recv().await.expect("open") {
                    FeedEvent::Live(trade) => break trade,
                    FeedEvent::Continuity(gap) => panic!("a gap: {gap:?}"),
                    _ => {}
                }
            }
        });
        assert_eq!(print.await.expect("a print").timestamp_ms, 1_200);
    }
}

async fn next_book_event(events: &mut tokio::sync::mpsc::Receiver<DepthEvent>) -> DepthEvent {
    timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("a book event")
        .expect("open")
}

#[tokio::test]
async fn a_second_tab_on_a_streaming_symbol_gets_its_backfill_gaps_and_link() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut first = hub.subscribe("WINZ26", Some(1000)).expect("first tab");
    let _ = peer.recv().await;
    let print = |ts: i64| PluginTradeWire {
        timestamp_ms: ts,
        price: Decimal::new(131_500, 0),
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
        trade_id: None,
        deal_count: None,
    };
    for msg in [
        PluginToHostMsg::TapeBackfill {
            symbol: "WINZ26".to_string(),
            trades: vec![print(1_000), print(9_000)],
            complete: true,
        },
        PluginToHostMsg::TapeGap {
            symbol: "WINZ26".to_string(),
            from_ms: 1_000,
            to_ms: 9_000,
            missing_messages: None,
            non_monotonic: false,
        },
        PluginToHostMsg::Notice {
            level: PluginNoticeLevel::Connected,
            symbol: Some("WINZ26".to_string()),
            headline: None,
            next_step: None,
            unlisted: None,
        },
        PluginToHostMsg::Trade {
            symbol: "WINZ26".to_string(),
            trade: print(10_000),
        },
    ] {
        peer.send(&msg).await;
    }
    // The first tab heard the backfill, the gap and the live print before the second joins.
    for _ in 0..3 {
        timeout(Duration::from_secs(2), first.events.recv())
            .await
            .expect("first tab event")
            .expect("open");
    }

    let mut second = hub.subscribe("WINZ26", Some(1000)).expect("second tab");
    peer.assert_no_msg_within(Duration::from_millis(80)).await;
    let mut next = async || {
        timeout(Duration::from_secs(2), second.events.recv())
            .await
            .expect("second tab event")
            .expect("open")
    };
    match next().await {
        FeedEvent::Backfilled(trades) => assert_eq!(
            trades.iter().map(|t| t.timestamp_ms).collect::<Vec<_>>(),
            [1_000, 9_000, 10_000],
            "the backfill and the live print since"
        ),
        _ => panic!("expected the cached backfill"),
    }
    match next().await {
        FeedEvent::Continuity(c) => {
            assert_eq!(c.gap.map(|g| (g.from_ms, g.to_ms)), Some((1_000, 9_000)));
        }
        _ => panic!("expected the marked gap"),
    }
    let notice = timeout(Duration::from_secs(2), second.notices.recv())
        .await
        .expect("second tab notice")
        .expect("open");
    assert_eq!(notice, PluginNotice::Connected);
}

async fn next_event(events: &mut tokio::sync::mpsc::Receiver<FeedEvent>) -> FeedEvent {
    timeout(Duration::from_secs(2), events.recv())
        .await
        .expect("an event")
        .expect("open")
}

/// The last price a quote states reaches every tab on the symbol, a late one
/// too, until a live print answers it.
#[tokio::test]
async fn the_venues_last_price_reaches_each_tab_until_a_live_print() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut first = hub.subscribe("WING27", Some(1000)).expect("first tab");
    let _ = peer.recv().await;
    let quote = |last: i64| PluginToHostMsg::QuoteReference {
        symbol: "WING27".to_string(),
        timestamp_ms: 9_000,
        prev_close: None,
        open: None,
        high: None,
        low: None,
        last: Some(Decimal::new(last, 0)),
        tick_size: None,
        data_mode: Default::default(),
        day_open: None,
        valid_from_ms: None,
        valid_until_ms: None,
    };
    let print = |ts: i64| PluginTradeWire {
        timestamp_ms: ts,
        price: Decimal::new(168_120, 0),
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
        trade_id: None,
        deal_count: None,
    };
    let backfill = PluginToHostMsg::TapeBackfill {
        symbol: "WING27".to_string(),
        trades: vec![print(1_000)],
        complete: true,
    };
    let stated = |event: &FeedEvent| match event {
        FeedEvent::VenueLast { price, at_ms } => Some((*price, *at_ms)),
        _ => None,
    };
    let last = Some((Decimal::new(169_820, 0), 9_000));

    peer.send(&backfill).await;
    peer.send(&quote(169_820)).await;
    assert!(matches!(
        next_event(&mut first.events).await,
        FeedEvent::Backfilled(_)
    ));
    assert_eq!(stated(&next_event(&mut first.events).await), last);
    let mut second = hub.subscribe("WING27", Some(1000)).expect("second tab");
    assert!(matches!(
        next_event(&mut second.events).await,
        FeedEvent::Backfilled(_)
    ));
    assert_eq!(
        stated(&next_event(&mut second.events).await),
        last,
        "a late tab"
    );

    let live = |ts| PluginToHostMsg::Trade {
        symbol: "WING27".to_string(),
        trade: print(ts),
    };
    for msg in [live(10_000), quote(169_825), live(11_000)] {
        peer.send(&msg).await;
    }
    for ts in [10_000, 11_000] {
        match next_event(&mut first.events).await {
            FeedEvent::Live(trade) => assert_eq!(trade.timestamp_ms, ts),
            _ => panic!("only prints once the tape is live"),
        }
    }
}

#[tokio::test]
async fn a_day_sent_as_many_backfill_frames_reaches_the_tab_whole_and_in_order() {
    const PRINTS: usize = 200_000;
    const PER_FRAME: usize = 5_000;
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut tab = hub.subscribe("WING27", Some(1000)).expect("tab");
    let _ = peer.recv().await;
    // Two prints a millisecond; frames close on a millisecond boundary, as the plugin's do.
    let day: Vec<PluginTradeWire> = (0..PRINTS)
        .map(|i| PluginTradeWire {
            timestamp_ms: 1_766_000_000_000 + (i / 2) as i64,
            price: Decimal::new(131_500, 0),
            quantity: Decimal::ONE,
            side: PluginTradeSide::Buy,
            trade_id: None,
            deal_count: None,
        })
        .collect();
    for (index, frame) in day.chunks(PER_FRAME).enumerate() {
        peer.send(&PluginToHostMsg::TapeBackfill {
            symbol: "WING27".to_string(),
            trades: frame.to_vec(),
            complete: index + 1 == PRINTS / PER_FRAME,
        })
        .await;
    }

    let mut heard = Vec::with_capacity(PRINTS);
    while heard.len() < PRINTS {
        match timeout(Duration::from_secs(10), tab.events.recv())
            .await
            .expect("backfill frame")
            .expect("open")
        {
            FeedEvent::Backfilled(trades) => heard.extend(trades.iter().map(|t| t.timestamp_ms)),
            _ => panic!("expected only backfill"),
        }
    }
    let sent: Vec<i64> = day.iter().map(|t| t.timestamp_ms).collect();
    assert_eq!(heard, sent, "every print, once, in order");

    let mut late = hub.subscribe("WING27", Some(1000)).expect("late tab");
    match timeout(Duration::from_secs(10), late.events.recv())
        .await
        .expect("late replay")
        .expect("open")
    {
        FeedEvent::Backfilled(trades) => {
            assert_eq!(trades.len(), PRINTS, "the cache holds the day")
        }
        _ => panic!("expected the cached backfill"),
    }
}

/// An older page only ever adds prints older than what the chart holds, once and
/// in order, whatever the plugin answers.
#[tokio::test]
async fn an_older_page_never_adds_a_print_twice_or_out_of_place() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut tab = hub.subscribe("WING27", Some(1000)).expect("tab");
    let _ = peer.recv().await;
    for (case, asked, page, kept) in [
        ("older", 1, vec![10, 20, 20], vec![10, 20, 20]),
        ("overlap", 1, vec![80, 99, 100, 100, 110], vec![80, 99]),
        ("all held", 1, vec![100, 110], vec![]),
        ("wrong order", 1, vec![90, 70, 80], vec![]),
        ("asked twice", 2, vec![80, 90], vec![80, 90]),
    ] {
        for _ in 0..asked {
            let ask = SubscriberCommand::LoadOlder {
                before_ms: 100,
                count: 10,
            };
            tab.commands.send(ask).await.expect("asked");
        }
        let mut requests = Vec::new();
        while requests.len() < asked {
            if let HostToPluginMsg::LoadOlder { request_id, .. } = peer.recv().await {
                requests.push(request_id);
            }
        }
        let trades: Vec<PluginTradeWire> = page
            .iter()
            .map(|&timestamp_ms| PluginTradeWire {
                timestamp_ms,
                price: Decimal::new(131_500, 0),
                quantity: Decimal::ONE,
                side: PluginTradeSide::Buy,
                trade_id: None,
                deal_count: None,
            })
            .collect();
        for request_id in requests {
            peer.send(&PluginToHostMsg::HistoryPrepended {
                request_id,
                symbol: "WING27".to_string(),
                trades: trades.clone(),
                exhausted: false,
                by_trade_id: false,
            })
            .await;
        }
        let mut added = Vec::new();
        for _ in 0..asked {
            match next_event(&mut tab.events).await {
                FeedEvent::HistoryPrepended(trades) => {
                    added.extend(trades.iter().map(|trade| trade.timestamp_ms));
                }
                _ => panic!("{case}: expected only older pages"),
            }
        }
        assert_eq!(added, kept, "{case}");
    }
}

/// A new subscription starts from its own backfill, whatever the plugin sent
/// for the earlier one and whenever it lands: before the new tab subscribes, or
/// after it.
#[tokio::test]
async fn what_an_earlier_subscription_left_on_the_wire_never_joins_a_new_one() {
    const SYMBOL: &str = "WING27";
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let print = |ts: i64| PluginTradeWire {
        timestamp_ms: ts,
        price: Decimal::new(131_500, 0),
        quantity: Decimal::ONE,
        side: PluginTradeSide::Buy,
        trade_id: None,
        deal_count: None,
    };
    let frame = |trades: Vec<PluginTradeWire>| PluginToHostMsg::TapeBackfill {
        symbol: SYMBOL.to_string(),
        trades,
        complete: true,
    };
    let connected = |symbol: &str| PluginToHostMsg::Notice {
        level: PluginNoticeLevel::Connected,
        symbol: Some(symbol.to_string()),
        headline: None,
        next_step: None,
        unlisted: None,
    };
    // Another symbol's tab keeps the session open.
    let mut keeper = hub.subscribe("WINZ26", Some(1000)).expect("other tab");
    let _ = peer.recv().await;
    drop(hub.subscribe(SYMBOL, Some(1000)).expect("closed tab"));
    let _ = peer.recv().await;
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeTape { .. }
    ));
    // The tail of the first day was still on the wire when the tab closed.
    peer.send(&frame(vec![print(9_000)])).await;
    // The hub reads in order: once the other tab hears this, the stale frame was handled.
    peer.send(&connected("WINZ26")).await;
    let _ = timeout(Duration::from_secs(2), keeper.notices.recv()).await;

    let mut tab = hub.subscribe(SYMBOL, Some(1000)).expect("tab");
    let mut pong = None;
    loop {
        match peer.recv().await {
            HostToPluginMsg::Ping { seq } => pong = Some(PluginToHostMsg::Pong { seq }),
            HostToPluginMsg::SubscribeTape { .. } => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    // The rest of the first day, sent before the plugin read the commands above.
    for stale in [
        frame(vec![print(9_500)]),
        PluginToHostMsg::TapeGap {
            symbol: SYMBOL.to_string(),
            from_ms: 9_000,
            to_ms: 9_500,
            missing_messages: None,
            non_monotonic: false,
        },
        connected(SYMBOL),
        PluginToHostMsg::Trade {
            symbol: SYMBOL.to_string(),
            trade: print(9_600),
        },
    ] {
        peer.send(&stale).await;
    }
    if let Some(pong) = pong {
        peer.send(&pong).await;
    }
    peer.send(&frame(vec![print(1_000), print(9_000)])).await;
    peer.send(&PluginToHostMsg::Trade {
        symbol: SYMBOL.to_string(),
        trade: print(9_700),
    })
    .await;

    let times = |event: FeedEvent| match event {
        FeedEvent::Backfilled(trades) => trades.iter().map(|t| t.timestamp_ms).collect(),
        FeedEvent::Live(trade) => vec![trade.timestamp_ms],
        _ => panic!("only prints are expected"),
    };
    assert_eq!(times(next_event(&mut tab.events).await), [1_000, 9_000]);
    assert_eq!(times(next_event(&mut tab.events).await), [9_700]);
    assert!(
        tab.notices.try_recv().is_err(),
        "the new backfill has not said it is live"
    );

    let mut late = hub.subscribe(SYMBOL, Some(1000)).expect("late tab");
    assert_eq!(
        times(next_event(&mut late.events).await),
        [1_000, 9_000, 9_700],
        "the morning survives, once"
    );
}

async fn next_notice(notices: &mut tokio::sync::mpsc::Receiver<PluginNotice>) -> PluginNotice {
    timeout(Duration::from_secs(3), notices.recv())
        .await
        .expect("notice in time")
        .expect("notices open")
}

async fn expect_print(events: &mut tokio::sync::mpsc::Receiver<FeedEvent>, at_ms: i64) {
    let event = next_event(events).await;
    assert!(
        matches!(&event, FeedEvent::Live(trade) if trade.timestamp_ms == at_ms),
        "expected the print at {at_ms}"
    );
}

#[tokio::test]
async fn a_line_that_cannot_be_read_is_dropped_and_its_gap_marked_before_the_next_print() {
    let oversized = vec![b'a'; MAX_LINE_BYTES + 10];
    let cases: [(&str, &[u8]); 4] = [
        (
            "bad content",
            br#"{"type":"trade","symbol":"WINZ26","trade":{}}"#,
        ),
        ("not json", b"Traceback (most recent call last):"),
        ("not utf-8", b"\xff\xfe"),
        ("oversized", &oversized),
    ];
    for (name, line) in cases {
        let (hub, mut peer) =
            start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
        let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
        let _ = peer.recv().await;
        peer.trade(1).await;
        expect_print(&mut sub.events, 1).await;

        peer.send_raw(line).await;
        peer.send_raw(line).await;
        peer.trade(5).await;

        let event = next_event(&mut sub.events).await;
        let FeedEvent::Continuity(continuity) = event else {
            panic!("{name}: expected the gap");
        };
        let gap = continuity.gap.expect(name);
        assert_eq!((gap.from_ms, gap.to_ms), (1, 5), "{name}");
        expect_print(&mut sub.events, 5).await;
        assert!(
            matches!(
                next_notice(&mut sub.notices).await,
                PluginNotice::Attention { .. }
            ),
            "{name}"
        );
        assert!(sub.notices.try_recv().is_err(), "{name}: told once");
    }
}

#[tokio::test]
async fn a_type_this_version_does_not_know_marks_no_gap_and_is_told_once() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    peer.trade(1).await;
    expect_print(&mut sub.events, 1).await;
    for _ in 0..200 {
        peer.send_raw(br#"{"type":"greeks","symbol":"WINZ26","account":"9981"}"#)
            .await;
    }
    peer.trade(2).await;
    expect_print(&mut sub.events, 2).await;

    let PluginNotice::Attention {
        headline,
        next_step,
        ..
    } = next_notice(&mut sub.notices).await
    else {
        panic!("expected an attention notice");
    };
    assert!(
        next_step.contains("'greeks' line of 52 bytes"),
        "{next_step}"
    );
    assert!(!format!("{headline}{next_step}").contains("9981"));
    assert!(sub.notices.try_recv().is_err());
}

#[tokio::test]
async fn a_lost_book_line_and_a_lost_candle_answer_are_said_and_asked_again() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    for command in [
        SubscriberCommand::SetBookCapture {
            enabled: true,
            initial_generation: 1,
        },
        SubscriberCommand::FetchOhlcv {
            interval_ms: 60_000,
            span_ms: 60_000,
            before_ms: None,
        },
    ] {
        sub.commands.send(command).await.expect("command");
        let _ = peer.recv().await;
    }
    let _ = next_book_event(&mut sub.book_events).await;

    peer.send_raw(br#"{"type":"ohlcv_history","candles":0}"#)
        .await;
    assert!(matches!(
        next_event(&mut sub.events).await,
        FeedEvent::OhlcvHistory {
            slice: OhlcvSlice::Last { complete: false },
            ..
        }
    ));

    peer.send_raw(br#"{"type":"book_delta","symbol":"WINZ26"}"#)
        .await;
    assert!(matches!(
        next_book_event(&mut sub.book_events).await,
        DepthEvent::Status {
            status: DepthStatus::Resyncing { .. },
            ..
        }
    ));
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::UnsubscribeBook { .. }
    ));
    assert!(matches!(
        peer.recv().await,
        HostToPluginMsg::SubscribeBook { .. }
    ));
}

/// The session's last word to a tab: why it ended.
async fn ending(notices: &mut tokio::sync::mpsc::Receiver<PluginNotice>) -> String {
    loop {
        let notice = notices.recv().await.expect("notices open");
        if let PluginNotice::Reconnecting { headline } = notice {
            return headline;
        }
    }
}

#[tokio::test]
async fn a_plugin_that_sends_only_broken_lines_is_ended_with_the_reason() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    for _ in 0..100 {
        peer.send_raw(b"nonsense").await;
    }
    let why = timeout(Duration::from_secs(3), ending(&mut sub.notices))
        .await
        .expect("ended");
    assert!(why.contains("100 lines in a row"), "{why}");
}

#[tokio::test]
async fn a_plugin_that_answers_no_ping_is_ended_and_one_that_does_is_not() {
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut sub = hub.subscribe("WINZ26", None).expect("subscribe");
    let _ = peer.recv().await;
    tokio::time::pause();
    // A quiet market: two minutes of nothing but answers.
    for _ in 0..60 {
        tokio::time::advance(Duration::from_secs(2)).await;
        let HostToPluginMsg::Ping { seq } = peer.recv().await else {
            panic!("expected a ping");
        };
        peer.send(&PluginToHostMsg::Pong { seq }).await;
    }
    assert!(sub.notices.try_recv().is_err(), "the session lives");

    // Hung: the pings go unanswered, and the paused clock runs on by itself.
    let why = ending(&mut sub.notices).await;
    assert!(why.contains("said nothing"), "{why}");
}

#[path = "session_hub/parity.rs"]
mod parity;
#[path = "session_hub/recovered.rs"]
mod recovered;
#[path = "session_hub/search.rs"]
mod search;

/// A `prev_close` holds over the UTC day of its quote unless the quote states
/// its own span.
#[tokio::test]
async fn a_previous_close_holds_over_the_stated_window_else_the_utc_day() {
    const DAY: i64 = 86_400_000;
    let (hub, mut peer) =
        start_authenticated_hub("cedro-crystal", PluginCapabilitiesWire::default()).await;
    let mut tab = hub.subscribe("WING27", Some(1000)).expect("tab");
    let _ = peer.recv().await;
    let utc_day = (2 * DAY, 3 * DAY);
    for (what, from, until, window) in [
        ("no window", None, None, utc_day),
        ("both", Some(DAY), Some(4 * DAY), (DAY, 4 * DAY)),
        (
            "from alone",
            Some(2 * DAY + 5),
            None,
            (2 * DAY + 5, 3 * DAY),
        ),
        (
            "until alone",
            None,
            Some(3 * DAY + 5),
            (2 * DAY, 3 * DAY + 5),
        ),
        ("ends before it starts", Some(4 * DAY), Some(DAY), utc_day),
        ("empty", Some(DAY), Some(DAY), utc_day),
    ] {
        peer.send(&PluginToHostMsg::QuoteReference {
            symbol: "WING27".to_string(),
            timestamp_ms: 2 * DAY + 1,
            prev_close: Some(Decimal::new(131_000, 0)),
            open: None,
            high: None,
            low: None,
            last: None,
            tick_size: None,
            data_mode: Default::default(),
            day_open: None,
            valid_from_ms: from,
            valid_until_ms: until,
        })
        .await;
        let FeedEvent::DayReference(Some(day)) = next_event(&mut tab.events).await else {
            panic!("{what}: no reference");
        };
        assert_eq!((day.from_ms, day.until_ms), window, "{what}");
    }
}
