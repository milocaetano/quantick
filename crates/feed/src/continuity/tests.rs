use super::*;
use quantick_engine::Side;
use quantick_sources::feed_event::{FeedEvent, FeedIntegrity};
use rust_decimal::Decimal;
use tokio::sync::mpsc;

/// Drain the same ordered diagnostic/trade pair that the host publishes.
async fn forward(continuity: &mut BinanceContinuity, trade: Trade, tx: &mpsc::Sender<FeedEvent>) {
    if let Some(event) = continuity.observe(&trade) {
        tx.send(FeedEvent::Continuity(event)).await.unwrap();
    }
    tx.send(FeedEvent::Live(trade)).await.unwrap();
}

#[tokio::test]
async fn binance_automatic_reconnect_reports_loss_on_the_host_channel() {
    use futures_util::SinkExt as _;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::Message;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for id in [10, 14, 15] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(socket).await.unwrap();
            let frame = format!(
                r#"{{"e":"aggTrade","s":"BTCUSDT","a":{id},"p":"1","q":"1","f":1,"l":1,"T":100,"m":false}}"#
            );
            socket.send(Message::Text(frame)).await.unwrap();
            socket.close(None).await.unwrap();
        }
    });
    let rest = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let rest_url = format!("http://{}", rest.local_addr().unwrap());
    let rest_server = tokio::spawn(async move {
        let (mut socket, _) = rest.accept().await.unwrap();
        let mut request = [0; 4096];
        let mut read = 0;
        while read < request.len() && !request[..read].ends_with(b"\r\n\r\n") {
            let received = socket.read(&mut request[read..]).await.unwrap();
            assert!(received > 0, "HTTP request ended before its header");
            read += received;
        }
        assert!(request[..read].ends_with(b"\r\n\r\n"));
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]").await.unwrap();
    });
    let (tx, mut rx) = mpsc::channel(8);
    let (book_tx, _book_rx) = mpsc::channel(8);
    let (notice_tx, _notice_rx) = mpsc::channel(32);
    let (cmd_tx, cmd_rx) = mpsc::channel(8);
    let (caps_tx, _caps) =
        tokio::sync::watch::channel(quantick_sources::config::ProviderKind::Binance.capabilities());
    let host = tokio::spawn(crate::binance::feed_task(
        "BTCUSDT".into(),
        tx,
        book_tx,
        notice_tx,
        caps_tx,
        cmd_rx,
        crate::binance::BinanceSource {
            http: quantick_feed_binance::BinanceHttp::with_base_url(rest_url),
            url,
            backoff: quantick_sources::reconnect::Backoff::new(
                Duration::from_millis(1),
                Duration::from_millis(1),
                7,
            ),
            idle_timeout: Duration::from_secs(30),
        },
    ));
    // Bound the whole production host run, including its initial REST boundary.
    let received = tokio::time::timeout(Duration::from_secs(5), async {
        let mut events = Vec::new();
        for _ in 0..5 {
            events.push(rx.recv().await.unwrap());
        }
        events
    })
    .await
    .unwrap();
    assert!(matches!(&received[0], FeedEvent::Backfilled(t) if t.is_empty()));
    assert!(matches!(&received[1], FeedEvent::Live(t) if t.agg_id == 10));
    assert!(matches!(
        &received[2],
        FeedEvent::Continuity(FeedContinuity {
            missing_messages: Some(3),
            ..
        })
    ));
    assert!(matches!(&received[3], FeedEvent::Live(t) if t.agg_id == 14));
    assert!(matches!(&received[4], FeedEvent::Live(t) if t.agg_id == 15));
    assert!(
        rx.try_recv().is_err(),
        "contiguous reconnect must not invent loss"
    );
    drop(cmd_tx);
    tokio::time::timeout(Duration::from_secs(5), host)
        .await
        .unwrap()
        .unwrap();
    server.await.unwrap();
    rest_server.await.unwrap();
}

fn trade(agg_id: u64, timestamp_ms: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::ONE,
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

#[tokio::test]
async fn binance_reports_equal_timestamp_loss_before_the_unmodified_trade() {
    let (tx, mut rx) = mpsc::channel(8);
    let mut continuity = BinanceContinuity::default();
    forward(&mut continuity, trade(10, 100), &tx).await;
    forward(&mut continuity, trade(14, 100), &tx).await;
    assert!(matches!(rx.recv().await, Some(FeedEvent::Live(t)) if t.agg_id == 10));
    assert!(matches!(
        rx.recv().await,
        Some(FeedEvent::Continuity(FeedContinuity {
            gap: Some(FeedGap {
                from_ms: 100,
                to_ms: 100
            }),
            missing_messages: Some(3),
            non_monotonic: false,
        }))
    ));
    assert!(matches!(rx.recv().await, Some(FeedEvent::Live(t)) if t == trade(14, 100)));
    assert!(rx.try_recv().is_err());
}

#[tokio::test]
async fn binance_initial_attach_duplicates_and_reorders_do_not_invent_loss() {
    let (tx, mut rx) = mpsc::channel(16);
    let mut continuity = BinanceContinuity::default();
    for id in [500, 500, 499, 501] {
        forward(&mut continuity, trade(id, 100), &tx).await;
    }
    let mut ids = Vec::new();
    let mut integrity = FeedIntegrity::default();
    while let Ok(event) = rx.try_recv() {
        match event {
            FeedEvent::Live(t) => ids.push(t.agg_id),
            FeedEvent::Continuity(event) => {
                assert_eq!(event.gap, None);
                integrity.observe(event);
            }
            _ => panic!("unexpected event"),
        }
    }
    assert_eq!(ids, [500, 500, 499, 501]);
    assert_eq!(integrity.missing_messages, 0);
    assert_eq!(integrity.non_monotonic, 2);
}

#[test]
fn mt5_gap_reports_its_missing_ticks_and_only_ordered_bounds() {
    let gap = SeqAnomaly::Gap {
        expected: 2,
        got: 6,
        missing: 4,
    };
    assert_eq!(
        from_mt5(gap, 100, 90),
        FeedContinuity {
            gap: None,
            missing_messages: Some(4),
            non_monotonic: false,
        }
    );
    assert_eq!(
        from_mt5(gap, 100, 100).gap,
        Some(FeedGap {
            from_ms: 100,
            to_ms: 100
        })
    );
    assert_eq!(
        from_mt5(SeqAnomaly::NotMonotonic { last: 6, got: 3 }, 100, 120),
        FeedContinuity {
            gap: None,
            missing_messages: Some(0),
            non_monotonic: true,
        }
    );
}

#[test]
fn mt5_reconnect_labels_unknown_loss_once_before_the_resumed_trade() {
    let mut pending = Some(100);
    let event = mt5_reconnect_gap(&trade(1, 120), &mut pending);
    assert!(matches!(
        event,
        Some(FeedContinuity {
            gap: Some(FeedGap {
                from_ms: 100,
                to_ms: 120
            }),
            missing_messages: None,
            non_monotonic: false,
        })
    ));
    assert_eq!(mt5_reconnect_gap(&trade(2, 121), &mut pending), None);
    assert_eq!(pending, None);
}

#[tokio::test]
async fn late_binance_reorder_cannot_move_the_next_gap_backwards() {
    let (tx, mut rx) = mpsc::channel(8);
    let mut continuity = BinanceContinuity::default();
    for (id, ms) in [(100, 1000), (90, 500), (102, 1020)] {
        forward(&mut continuity, trade(id, ms), &tx).await;
    }
    let mut gaps = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if let FeedEvent::Continuity(FeedContinuity {
            gap: Some(gap),
            missing_messages,
            ..
        }) = event
        {
            assert_eq!(missing_messages, Some(1));
            gaps.push(gap);
        }
    }
    assert_eq!(
        gaps,
        [FeedGap {
            from_ms: 1000,
            to_ms: 1020
        }]
    );
}

#[tokio::test]
#[ignore = "manual hot-path benchmark; prints baseline and candidate timings"]
async fn benchmark_contiguous_binance_delivery() {
    use std::hint::black_box;
    use std::time::Instant;
    const PRINTS: u64 = 1_000_000;
    const FRAME: &str = r#"{"e":"aggTrade","s":"BTCUSDT","a":1,"p":"36000.30","q":"0.750","f":1,"l":3,"T":1700000000450,"m":true}"#;
    let mut timings = [Vec::new(), Vec::new()];
    for round in 0..20 {
        for candidate in [round % 2 == 0, round % 2 != 0] {
            let (tx, mut rx) = mpsc::channel(8);
            let mut host_tracker = BinanceContinuity::default();
            let mut admission = quantick_sources::trade_admission::RecentTradeIds::default();
            let start = Instant::now();
            for id in 0..PRINTS {
                let mut print =
                    quantick_feed_binance::stream::decode_text(black_box(FRAME)).unwrap();
                print.agg_id = id;
                if let Some(event) = host_tracker.observe(&print) {
                    tx.send(FeedEvent::Continuity(event)).await.unwrap();
                }
                if candidate {
                    black_box(admission.observe(print.agg_id));
                }
                tx.send(FeedEvent::Live(print)).await.unwrap();
                black_box(rx.recv().await);
            }
            timings[usize::from(candidate)].push(start.elapsed().as_nanos() as f64 / PRINTS as f64);
        }
    }
    println!(
        "paired_baseline_ns={:?}\npaired_candidate_ns={:?}",
        timings[0], timings[1]
    );
    for values in &mut timings {
        values.sort_by(f64::total_cmp);
    }
    println!(
        "contiguous Binance decode/continuity/channel versus added ID admission, {PRINTS} prints x20: baseline_median_ns={:.2} candidate_median_ns={:.2}",
        (timings[0][9] + timings[0][10]) / 2.0,
        (timings[1][9] + timings[1][10]) / 2.0
    );
    println!(
        "baseline_ns={:?}\ncandidate_ns={:?}",
        timings[0], timings[1]
    );
}

/// The gap after a kept chart starts at its newest print; a session with prints
/// of its own keeps them.
#[test]
fn a_resumed_chart_bounds_the_gap_only_when_the_session_has_no_print() {
    for (own, from_ms, missing) in [(None, 100, 4), (Some(trade(12, 200)), 200, 2)] {
        let mut tracker = BinanceContinuity::default();
        if let Some(own) = &own {
            tracker.observe(own);
        }
        tracker.resume_at(10, 100);
        let event = tracker
            .observe(&trade(15, 900))
            .expect("prints are missing");
        let to_ms = 900;
        assert_eq!(event.gap, Some(FeedGap { from_ms, to_ms }), "{own:?}");
        assert_eq!(event.missing_messages, Some(missing), "{own:?}");
    }
}

/// A log excerpt alone has to say what happened to the sequence.
#[test]
fn every_binance_anomaly_is_logged_with_its_fields() {
    use std::sync::{Arc, Mutex};
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = lines.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || Sink(sink.clone()))
        .with_ansi(false)
        .finish();
    let print = |agg_id, timestamp_ms| Trade {
        agg_id,
        timestamp_ms,
        price: rust_decimal::Decimal::ONE,
        quantity: rust_decimal::Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    tracing::subscriber::with_default(subscriber, || {
        let mut tracker = BinanceContinuity::default();
        for (id, at) in [(1, 100), (5, 120), (5, 120), (3, 90)] {
            tracker.observe(&print(id, at));
        }
    });
    let log = String::from_utf8(lines.lock().unwrap().clone()).unwrap();
    for wanted in [
        "quantick::feed",
        "aggTrade gap",
        "expected_agg_id=2",
        "got_agg_id=5",
        "missing=3",
        "aggTrade duplicate",
        "aggTrade out of order",
        "last_ms=120",
        "got_ms=90",
    ] {
        assert!(log.contains(wanted), "{wanted} missing: {log}");
    }
}
