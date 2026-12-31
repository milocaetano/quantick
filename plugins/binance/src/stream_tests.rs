use super::*;
use quantick_plugin_protocol::Decimal;
use quantick_plugin_protocol::PluginTradeSide as Side;
use std::str::FromStr as _;

#[test]
fn url_lowercases_the_symbol() {
    assert_eq!(
        agg_trade_url(crate::BinanceMarket::Spot.trade_ws_base(), "BTCUSDT"),
        "wss://stream.binance.com:9443/ws/btcusdt@aggTrade"
    );
}

#[test]
fn decodes_a_live_ws_frame() {
    let frame = r#"{"e":"aggTrade","E":1700000000450,"s":"BTCUSDT","a":42,
            "p":"36000.30","q":"0.750","f":1,"l":3,"T":1700000000450,"m":true,"M":true}"#;
    let trade = decode_text(frame).unwrap();
    assert_eq!(trade.agg_id, 42);
    assert_eq!(trade.price, Decimal::from_str("36000.30").unwrap());
    assert_eq!(trade.quantity, Decimal::from_str("0.750").unwrap());
    // m=true => aggressor is the seller.
    assert_eq!(trade.side, Side::Sell);
}

#[test]
fn undecodable_frame_is_an_error_not_a_panic() {
    assert!(decode_text("{not valid json").is_err());
}

const IDLE: Duration = Duration::from_millis(400);

/// One connection to a local socket that `serve` drives, at [`IDLE`].
async fn stream_against<F, Fut>(serve: F) -> Result<u64, FeedError>
where
    F: FnOnce(tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = agg_trade_url(
        &format!("ws://{}", listener.local_addr().unwrap()),
        "BTCUSDT",
    );
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        serve(tokio_tungstenite::accept_async(stream).await.unwrap()).await;
    });
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let (connected, _status) = tokio::sync::watch::channel(false);
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run_agg_trade_stream(&url, &tx, &connected, IDLE),
    )
    .await
    .expect("the stream neither timed out nor ended");
    server.abort();
    result
}

/// A socket that completes the handshake and then never reads or writes
/// again — not even a pong — ends with the idle error, not a hang.
#[tokio::test]
async fn a_silent_socket_ends_with_the_idle_error() {
    let result = stream_against(|socket| async move {
        std::future::pending::<()>().await;
        drop(socket);
    })
    .await;
    assert!(
        matches!(result, Err(FeedError::IdleTimeout(after)) if after == IDLE),
        "{result:?}"
    );
}

/// A server that takes the TCP connection and never answers the websocket
/// upgrade fails the attempt, so the reconnect loop tries again.
#[tokio::test(start_paused = true)]
async fn a_server_that_never_answers_the_upgrade_ends_the_attempt() {
    // Never accepted: the system completes the TCP connection by itself.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let (tx, _rx) = tokio::sync::mpsc::channel(8);
    let (connected, _status) = tokio::sync::watch::channel(false);
    let result = tokio::time::timeout(
        Duration::from_secs(3_600),
        run_agg_trade_stream(&url, &tx, &connected, IDLE),
    )
    .await
    .expect("connecting has a limit");
    assert_eq!(
        result,
        Err(FeedError::Http("no connection after 30 s".into()))
    );
}

/// A socket that carries no trades but answers the client's pings stays
/// connected past several idle windows, until the server closes it.
#[tokio::test]
async fn pongs_keep_a_quiet_socket_alive() {
    let result = stream_against(|mut socket| async move {
        // Reading is what makes tungstenite answer each ping with a pong.
        let _ = tokio::time::timeout(IDLE * 3, async {
            while let Some(Ok(_)) = socket.next().await {}
        })
        .await;
        socket.close(None).await.unwrap();
        // Hold the socket until the client answers the close: dropping
        // it first resets the connection on Windows before the client
        // reads the close frame.
        while socket.next().await.is_some() {}
    })
    .await;
    assert!(matches!(result, Ok(0)), "{result:?}");
}

#[tokio::test]
#[ignore = "hits the live Binance websocket; run manually with --ignored"]
async fn live_stream_forwards_a_few_trades() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let (connected_tx, _connected_rx) = tokio::sync::watch::channel(false);
    let url = agg_trade_url(crate::BinanceMarket::Spot.trade_ws_base(), "BTCUSDT");
    let handle = tokio::spawn(async move {
        run_agg_trade_stream(&url, &tx, &connected_tx, Duration::from_secs(30)).await
    });

    let mut seen = 0;
    while seen < 5 {
        match tokio::time::timeout(Duration::from_secs(20), rx.recv()).await {
            Ok(Some(trade)) => {
                assert!(trade.price > Decimal::ZERO);
                seen += 1;
            }
            Ok(None) => break,
            Err(_) => panic!("timed out waiting for live trades"),
        }
    }
    handle.abort();
    assert!(seen >= 1, "expected at least one live trade");
}
