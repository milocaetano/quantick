use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use quantick_plugin_protocol::Decimal;
use tokio::net::TcpListener;

use super::*;
use crate::depth::DepthLevel;

#[derive(Clone)]
struct FakeSnapshotSource {
    tcp_accepted: Arc<AtomicBool>,
    metadata_calls: Arc<AtomicUsize>,
    snapshot_calls: Arc<AtomicUsize>,
    available: bool,
    refetch: bool,
}

impl DepthSnapshotSource for FakeSnapshotSource {
    async fn fetch_price_step(&self, symbol: &str) -> Result<Option<Decimal>, DepthSnapshotError> {
        assert_eq!(symbol, "BTCUSDT");
        self.metadata_calls.fetch_add(1, Ordering::SeqCst);
        if self.available {
            Ok(Some(Decimal::new(1, 2)))
        } else {
            Err(DepthSnapshotError::Metadata("missing filter".into()))
        }
    }

    async fn fetch_depth(
        &self,
        symbol: &str,
        limit: u16,
    ) -> Result<DepthSnapshot, DepthSnapshotError> {
        assert_eq!(symbol, "BTCUSDT");
        assert_eq!(limit, 100);
        assert!(
            self.tcp_accepted.load(Ordering::SeqCst),
            "snapshot fetch began before the websocket transport was accepted"
        );
        // Leave enough time for the server's first diff to reach the
        // client's bootstrap buffer before this snapshot completes.
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        Ok(DepthSnapshot {
            last_update_id: if self.snapshot_calls.fetch_add(1, Ordering::SeqCst) > 0
                && self.refetch
            {
                102
            } else {
                100
            },
            bids: vec![DepthLevel {
                price: Decimal::from(99),
                quantity: Decimal::from(5),
            }],
            asks: vec![DepthLevel {
                price: Decimal::from(101),
                quantity: Decimal::from(7),
            }],
        })
    }
}

#[test]
fn url_lowercases_symbol_and_requests_100ms_depth() {
    assert_eq!(
        depth_stream_url("wss://stream.binance.com:9443/ws", "BTCUSDT"),
        "wss://stream.binance.com:9443/ws/btcusdt@depth@100ms"
    );
}

#[test]
fn config_normalizes_unsafe_zero_values() {
    let config = DepthSessionConfig {
        market: crate::BinanceMarket::Spot,
        snapshot_limit: 0,
        buffer_capacity: 0,
        max_snapshot_attempts: 0,
        initial_generation: 42,
        ..DepthSessionConfig::default()
    }
    .normalized();
    assert_eq!(config.snapshot_limit, 1);
    assert_eq!(config.buffer_capacity, 1);
    assert_eq!(config.max_snapshot_attempts, 1);
    assert_eq!(config.initial_generation, 42);
}

#[test]
fn decode_is_pure_and_preserves_ids() {
    let update =
        decode_depth_text(r#"{"E":10,"s":"BTCUSDT","U":101,"u":103,"b":[],"a":[]}"#).unwrap();
    assert_eq!(update.first_update_id, 101);
    assert_eq!(update.final_update_id, 103);
}

#[test]
fn snapshot_effective_time_precedes_an_earlier_buffered_bridge() {
    assert_eq!(snapshot_effective_at_ms(1_000, 900), 899);
}

#[test]
fn snapshot_effective_time_keeps_an_earlier_observation() {
    assert_eq!(snapshot_effective_at_ms(800, 900), 800);
}

#[tokio::test]
async fn offline_session_connects_then_buffers_and_bridges_before_publish() {
    for available in [true, false] {
        for refetch in [true, false] {
            offline_session(available, refetch).await;
        }
    }
}

async fn offline_session(available: bool, refetch: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let tcp_accepted = Arc::new(AtomicBool::new(false));
    let accepted_for_server = tcp_accepted.clone();
    let update_id = if refetch { 103 } else { 101 };
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        accepted_for_server.store(true, Ordering::SeqCst);
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        ws.send(Message::Text(format!(
            r#"{{"E":900,"s":"BTCUSDT","U":{update_id},"u":{update_id},"b":[["99","4"]],"a":[]}}"#
        )))
        .await
        .unwrap();
        // The client closes when the test drops its event receiver.
        while ws.next().await.is_some() {}
    });

    let metadata_calls = Arc::new(AtomicUsize::new(0));
    let snapshot_calls = Arc::new(AtomicUsize::new(0));
    let source = FakeSnapshotSource {
        tcp_accepted,
        metadata_calls: metadata_calls.clone(),
        snapshot_calls: snapshot_calls.clone(),
        available,
        refetch,
    };
    let (events_tx, mut events_rx) = tokio::sync::mpsc::channel(16);
    let config = DepthSessionConfig {
        market: crate::BinanceMarket::Spot,
        snapshot_limit: 100,
        buffer_capacity: 8,
        max_snapshot_attempts: 2,
        initial_generation: 40,
        ..DepthSessionConfig::default()
    };
    let url = format!("ws://{address}");
    let session = tokio::spawn(async move {
        let mut synchronized = false;
        let result = run_depth_session(
            &url,
            "BTCUSDT",
            &source,
            &events_tx,
            config,
            40,
            &mut synchronized,
        )
        .await;
        (result, synchronized)
    });

    assert!(matches!(
        events_rx.recv().await,
        Some(DepthEvent::Status {
            generation: 40,
            status: DepthStatus::Connecting,
            ..
        })
    ));
    assert!(matches!(
        events_rx.recv().await,
        Some(DepthEvent::Status {
            status: DepthStatus::Buffering { capacity: 8 },
            ..
        })
    ));
    assert!(matches!(
        events_rx.recv().await,
        Some(DepthEvent::Status {
            status: DepthStatus::SnapshotFetching { attempt: 1, .. },
            ..
        })
    ));

    if refetch {
        assert!(matches!(
            events_rx.recv().await,
            Some(DepthEvent::Status {
                status: DepthStatus::Resyncing {
                    reason: DepthResyncReason::SnapshotTooOld { .. }
                },
                ..
            })
        ));
        assert!(matches!(
            events_rx.recv().await,
            Some(DepthEvent::Status {
                status: DepthStatus::SnapshotFetching { attempt: 2, .. },
                ..
            })
        ));
    }
    match events_rx.recv().await {
        Some(DepthEvent::Snapshot {
            generation,
            observed_at_ms,
            effective_at_ms,
            snapshot,
            price_step,
            ..
        }) => {
            assert_eq!(generation, 40);
            assert!(observed_at_ms > 900);
            assert_eq!(effective_at_ms, 899);
            assert_eq!(snapshot.last_update_id(), if refetch { 102 } else { 100 });
            assert_eq!(price_step, available.then_some(Decimal::new(1, 2)));
            assert_eq!(
                snapshot_calls.load(Ordering::SeqCst),
                if refetch { 2 } else { 1 }
            );
            assert_eq!(metadata_calls.load(Ordering::SeqCst), 1);
        }
        other => panic!("expected synchronized snapshot, got {other:?}"),
    }
    match events_rx.recv().await {
        Some(DepthEvent::Update {
            generation,
            event_time_ms,
            delta,
            ..
        }) => {
            assert_eq!(generation, 40);
            assert_eq!(event_time_ms, 900);
            assert_eq!(delta.first_update_id(), update_id);
            assert_eq!(delta.final_update_id(), update_id);
        }
        other => panic!("expected bridge delta, got {other:?}"),
    }
    assert!(matches!(
        events_rx.recv().await,
        Some(DepthEvent::Status {
            generation: 40,
            status: DepthStatus::Synchronized { last_update_id, .. }, ..
        }) if last_update_id == update_id
    ));

    drop(events_rx);
    let (result, synchronized) = tokio::time::timeout(std::time::Duration::from_secs(1), session)
        .await
        .expect("session responds to consumer cancellation")
        .unwrap();
    assert_eq!(result, Err(DepthSessionError::ConsumerClosed));
    assert!(synchronized, "the reconnect loop resets backoff on this");
    server.abort();
}

const IDLE: Duration = Duration::from_secs(30);

/// A socket that completes the handshake and then never reads or writes again
/// ends the session, so the reconnect loop resynchronizes the book. The clock
/// is paused only once connected, so it cannot outrun the peer's handshake.
#[tokio::test]
async fn a_silent_book_ends_its_session() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let _open = tokio_tungstenite::accept_async(tcp).await.unwrap();
        std::future::pending::<()>().await;
    });
    let source = FakeSnapshotSource {
        tcp_accepted: Arc::new(AtomicBool::new(true)),
        metadata_calls: Arc::default(),
        snapshot_calls: Arc::default(),
        available: true,
        refetch: false,
    };
    let (events, mut rx) = tokio::sync::mpsc::channel(16);
    let config = DepthSessionConfig {
        snapshot_limit: 100,
        idle_timeout: IDLE,
        ..DepthSessionConfig::default()
    };
    let mut synchronized = false;
    let session = run_depth_session(
        &url,
        "BTCUSDT",
        &source,
        &events,
        config,
        1,
        &mut synchronized,
    );
    let pause_once_connected = async {
        while let Some(event) = rx.recv().await {
            let DepthEvent::Status { status, .. } = event else {
                continue;
            };
            if matches!(status, DepthStatus::Buffering { .. }) {
                break;
            }
        }
        tokio::time::pause();
    };
    let (result, ()) = tokio::join!(session, pause_once_connected);
    assert_eq!(result, Err(DepthSessionError::IdleTimeout(IDLE)));
    assert_eq!(result.unwrap_err().error_class(), "idle_timeout");
    server.abort();
}

/// A server that takes the TCP connection and never answers the websocket
/// upgrade ends the generation, so the reconnect loop starts another.
#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_the_upgrade_ends_the_generation() {
    // Never accepted: the system completes the TCP connection by itself.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let source = FakeSnapshotSource {
        tcp_accepted: Arc::default(),
        metadata_calls: Arc::default(),
        snapshot_calls: Arc::default(),
        available: true,
        refetch: false,
    };
    let (events, _rx) = tokio::sync::mpsc::channel(16);
    let config = DepthSessionConfig::default();
    let mut synchronized = false;
    let session = run_depth_session(
        &url,
        "BTCUSDT",
        &source,
        &events,
        config,
        1,
        &mut synchronized,
    );
    let result = tokio::time::timeout(Duration::from_secs(3_600), session)
        .await
        .expect("connecting has a limit");
    assert_eq!(
        result,
        Err(DepthSessionError::Transport(
            "no connection after 30 s".into()
        ))
    );
}

/// A book with no updates whose peer answers pings stays connected for ten
/// idle windows, and its next update still arrives.
#[tokio::test(start_paused = true)]
async fn pongs_keep_a_quiet_book_connected() {
    use tokio_tungstenite::tungstenite::protocol::Role;

    let (client, peer) = tokio::io::duplex(1_024);
    let server = tokio::spawn(async move {
        let mut peer = WebSocketStream::from_raw_socket(peer, Role::Server, None).await;
        // Reading is what makes tungstenite answer each ping with a pong.
        let _ = tokio::time::timeout(IDLE * 10, async {
            while let Some(Ok(_)) = peer.next().await {}
        })
        .await;
        let update = r#"{"E":10,"s":"BTCUSDT","U":101,"u":103,"b":[],"a":[]}"#;
        peer.send(Message::Text(update.into())).await.unwrap();
        peer
    });
    let client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
    let mut socket = DepthSocket::new(client, IDLE);
    let (events, _rx) = tokio::sync::mpsc::channel(1);
    let started = Instant::now();
    let update = socket.next_update(&events).await.unwrap();
    assert_eq!(update.final_update_id, 103);
    assert!(started.elapsed() >= IDLE * 10);
    drop(server.await.unwrap());
}
