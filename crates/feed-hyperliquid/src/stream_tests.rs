use super::*;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};

async fn wait_for_status(status: &mut watch::Receiver<bool>, expected: bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            status.changed().await.expect("connection status closed");
            if *status.borrow_and_update() == expected {
                return;
            }
        }
    })
    .await
    .expect("timed out waiting for connection status");
}

async fn accept_subscription(
    listener: &TcpListener,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    let (stream, _) = listener.accept().await.unwrap();
    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
    let subscription = socket.next().await.unwrap().unwrap();
    assert!(matches!(subscription, Message::Text(text) if text.contains("\"type\":\"trades\"")));
    socket
}

const IDLE: Duration = Duration::from_millis(400);

/// One session against a local socket that `serve` drives after the
/// subscription, at [`IDLE`].
async fn session_against<F, Fut>(serve: F) -> Result<(), TradeSessionError>
where
    F: FnOnce(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { serve(accept_subscription(&listener).await).await });
    let (trades, _rx) = tokio::sync::mpsc::channel(8);
    let (connected, _status) = watch::channel(false);
    let mut mapper = TradeMapper::new("BTC");
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run_trade_session(&url, "BTC", &trades, &connected, &mut mapper, IDLE),
    )
    .await
    .expect("the session neither timed out nor ended");
    server.abort();
    result
}

/// A socket that takes the subscription and then never sends a frame
/// ends with the idle error, not a hang.
#[tokio::test]
async fn a_silent_socket_ends_with_the_idle_error() {
    let result = session_against(|socket| async move {
        std::future::pending::<()>().await;
        drop(socket);
    })
    .await;
    assert_eq!(result, Err(TradeSessionError::IdleTimeout(IDLE)));
    assert_eq!(
        TradeSessionError::IdleTimeout(IDLE).error_class(),
        "idle_timeout"
    );
}

/// A server that takes the TCP connection and never answers the websocket
/// upgrade ends the trade, book and candle attempts alike.
#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_the_upgrade_ends_every_attempt() {
    // Never accepted: the system completes each TCP connection by itself.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let refused = || "no connection after 30 s".to_owned();
    let limit = Duration::from_secs(3_600);

    let (trades, _rx) = tokio::sync::mpsc::channel(8);
    let (connected, _status) = watch::channel(false);
    let mut mapper = TradeMapper::new("BTC");
    let session = run_trade_session(&url, "BTC", &trades, &connected, &mut mapper, IDLE);
    let result = tokio::time::timeout(limit, session).await;
    assert_eq!(result, Ok(Err(TradeSessionError::Transport(refused()))));

    let (events, _book) = tokio::sync::mpsc::channel(8);
    let mut book = crate::depth::BookMapper::new("BTC", 1);
    let session = crate::depth::run_depth_session(&url, "BTC", &events, &mut book, 1);
    let result = tokio::time::timeout(limit, session).await;
    let ended = crate::depth::DepthSessionError::Transport(refused());
    assert_eq!(result, Ok(Err(ended)));

    let candles = crate::fetch_candle_history(&url, "BTC", "1m", 60_000, 0, 60_000);
    let result = tokio::time::timeout(limit, candles).await;
    let ended = crate::CandleError::Transport(refused());
    assert_eq!(result.map(Result::unwrap_err), Ok(ended));
}

/// The heartbeat runs inside the idle window, so a venue that only
/// answers pings keeps the session past several windows.
#[tokio::test]
async fn pongs_keep_a_quiet_session_alive() {
    let result = session_against(|mut socket| async move {
        let _ = tokio::time::timeout(IDLE * 3, async {
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                if text.contains("ping") {
                    let pong = Message::Text(r#"{"channel":"pong"}"#.into());
                    socket.send(pong).await.unwrap();
                }
            }
        })
        .await;
        socket.close(None).await.unwrap();
        // Hold the socket until the client answers the close: dropping
        // it first resets the connection on Windows before the client
        // reads the close frame.
        while socket.next().await.is_some() {}
    })
    .await;
    assert!(
        matches!(result, Err(TradeSessionError::ServerClosed { .. })),
        "{result:?}"
    );
}

#[tokio::test]
async fn connection_status_tracks_disconnect_and_resubscribe() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let close_first = Arc::new(Notify::new());
    let allow_second_ack = Arc::new(Notify::new());
    let close_second = Arc::new(Notify::new());
    let server = {
        let close_first = Arc::clone(&close_first);
        let allow_second_ack = Arc::clone(&allow_second_ack);
        let close_second = Arc::clone(&close_second);
        tokio::spawn(async move {
            let mut socket = accept_subscription(&listener).await;
            socket
                .send(Message::Text(
                    r#"{"channel":"subscriptionResponse","data":{}}"#.into(),
                ))
                .await
                .unwrap();
            close_first.notified().await;
            socket.close(None).await.unwrap();

            let mut socket = accept_subscription(&listener).await;
            allow_second_ack.notified().await;
            socket
                .send(Message::Text(
                    r#"{"channel":"subscriptionResponse","data":{}}"#.into(),
                ))
                .await
                .unwrap();
            close_second.notified().await;
            let _ = socket.close(None).await;
        })
    };

    let (trades_tx, trades_rx) = tokio::sync::mpsc::channel(8);
    let (connected_tx, mut connected_rx) = watch::channel(false);
    let feed = tokio::spawn(async move {
        run_trades_with_reconnect(
            &format!("ws://{address}"),
            "BTC",
            &trades_tx,
            &connected_tx,
            TradeMapper::new("BTC"),
            Backoff::new(Duration::from_millis(2), Duration::from_millis(2), 7),
            Duration::from_secs(30),
        )
        .await;
    });

    wait_for_status(&mut connected_rx, true).await;
    close_first.notify_one();
    wait_for_status(&mut connected_rx, false).await;
    allow_second_ack.notify_one();
    wait_for_status(&mut connected_rx, true).await;

    drop(trades_rx);
    close_second.notify_one();
    tokio::time::timeout(Duration::from_secs(2), feed)
        .await
        .expect("feed did not stop")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), server)
        .await
        .expect("server did not stop")
        .unwrap();
}

/// Each connection is judged against the tape the earlier ones left.
#[tokio::test]
async fn a_reconnect_marks_loss_only_when_it_misses_the_tape() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for ids in [&[1][..], &[1, 2], &[5]] {
            let mut socket = accept_subscription(&listener).await;
            let trade = |id: &u64| {
                serde_json::json!({
                    "coin": "BTC", "side": "B", "px": "1", "sz": "1", "time": 1_000 + id, "tid": id
                })
            };
            let rows: Vec<_> = ids.iter().map(trade).collect();
            let frame = serde_json::json!({ "channel": "trades", "data": rows });
            socket.send(Message::Text(frame.to_string())).await.unwrap();
            socket.close(None).await.unwrap();
            while socket.next().await.is_some() {}
        }
    });
    let (trades, mut rx) = tokio::sync::mpsc::channel(8);
    let (connected, _status) = watch::channel(false);
    let feed = tokio::spawn(async move {
        let backoff = Backoff::new(Duration::from_millis(1), Duration::from_millis(1), 7);
        let mapper = TradeMapper::new("BTC");
        run_trades_with_reconnect(&url, "BTC", &trades, &connected, mapper, backoff, IDLE).await;
    });
    let mut batches = Vec::new();
    for _ in 0..3 {
        let batch = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await;
        let batch = batch.expect("a batch in time").expect("the feed runs");
        let since = batch.losses.first().map(|gap| gap.from_ms);
        batches.push((batch.trades[0].timestamp_ms, since));
    }
    assert_eq!(
        batches,
        [(1_001, None), (1_002, None), (1_005, Some(1_002))]
    );
    feed.abort();
    server.abort();
}
