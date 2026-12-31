use super::*;
use crate::stream::agg_trade_url;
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

#[tokio::test]
async fn connection_status_tracks_disconnect_and_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let close_first = Arc::new(Notify::new());
    let allow_second_handshake = Arc::new(Notify::new());
    let close_second = Arc::new(Notify::new());
    let server = {
        let close_first = Arc::clone(&close_first);
        let allow_second_handshake = Arc::clone(&allow_second_handshake);
        let close_second = Arc::clone(&close_second);
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            close_first.notified().await;
            socket.close(None).await.unwrap();

            let (stream, _) = listener.accept().await.unwrap();
            allow_second_handshake.notified().await;
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            close_second.notified().await;
            socket.close(None).await.unwrap();
        })
    };

    let (trades_tx, trades_rx) = tokio::sync::mpsc::channel(8);
    let (connected_tx, mut connected_rx) = watch::channel(false);
    let url = agg_trade_url(&format!("ws://{address}"), "BTCUSDT");
    let feed = tokio::spawn(async move {
        run_with_reconnect(
            &url,
            &trades_tx,
            &connected_tx,
            Backoff::new(Duration::from_millis(2), Duration::from_millis(2), 7),
            Duration::from_secs(30),
        )
        .await;
    });

    wait_for_status(&mut connected_rx, true).await;
    close_first.notify_one();
    wait_for_status(&mut connected_rx, false).await;
    allow_second_handshake.notify_one();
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
