//! The persistent `l2Book` connection of one coin.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::sync::mpsc::Sender;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

use crate::backoff::Backoff;
use crate::book::{BookFrame, BookMapError, BookMapper, BookMessage, parse_book_message};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

/// What the book connection says, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookSignal {
    Frame(BookFrame),
    /// The connection ended: what was sent is not live any more.
    Down,
}

/// Why one connection ended.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DepthSessionError {
    /// The receiver was dropped.
    #[error("depth consumer closed")]
    ConsumerClosed,
    /// Connect, read, or write failure.
    #[error("depth websocket error: {0}")]
    Transport(String),
    /// Server ended the connection.
    #[error("depth websocket closed")]
    ServerClosed,
    /// Malformed WebSocket envelope or image.
    #[error("depth payload decode error: {0}")]
    Decode(String),
    /// Valid JSON carried unusable book data.
    #[error("depth image mapping error: {0}")]
    Map(BookMapError),
}

/// Connect, subscribe, and publish one connection's book until it ends.
///
/// # Errors
///
/// Returns a typed connection, decode, mapping, or consumer failure.
pub async fn run_depth_session(
    url: &str,
    symbol: &str,
    signals: &Sender<BookSignal>,
    mapper: &mut BookMapper,
) -> Result<(), DepthSessionError> {
    let symbol = symbol.to_uppercase();
    mapper.restart();
    info!(symbol, url, "connecting Hyperliquid l2Book websocket");
    let mut socket = tokio::select! {
        () = signals.closed() => return Err(DepthSessionError::ConsumerClosed),
        result = crate::connect::connect(url) => result,
    }
    .map_err(|error| DepthSessionError::Transport(error.to_string()))?;
    let subscription = serde_json::json!({
        "method": "subscribe",
        "subscription": { "type": "l2Book", "coin": symbol }
    });
    let transport = |error: tokio_tungstenite::tungstenite::Error| {
        DepthSessionError::Transport(error.to_string())
    };
    socket
        .send(Message::Text(subscription.to_string()))
        .await
        .map_err(transport)?;

    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;

    loop {
        tokio::select! {
            () = signals.closed() => return Err(DepthSessionError::ConsumerClosed),
            _ = heartbeat.tick() => {
                socket
                    .send(Message::Text(r#"{"method":"ping"}"#.into()))
                    .await
                    .map_err(transport)?;
            }
            frame = socket.next() => {
                let Some(frame) = frame else {
                    return Err(DepthSessionError::ServerClosed);
                };
                match frame.map_err(transport)? {
                    Message::Text(text) => {
                        match parse_book_message(text.as_str())
                            .map_err(|error| DepthSessionError::Decode(error.to_string()))?
                        {
                            BookMessage::Book(image) => {
                                let crossed_before = mapper.stats.crossed;
                                let mapped = mapper.map(&image).map_err(DepthSessionError::Map)?;
                                if mapper.stats.crossed > crossed_before {
                                    warn!(
                                        symbol,
                                        crossed = mapper.stats.crossed,
                                        "Hyperliquid published a crossed L2 image"
                                    );
                                }
                                if let Some(frame) = mapped {
                                    signals
                                        .send(BookSignal::Frame(frame))
                                        .await
                                        .map_err(|_| DepthSessionError::ConsumerClosed)?;
                                }
                            }
                            BookMessage::Subscribed | BookMessage::Pong => {}
                            BookMessage::Other { channel } => {
                                debug!(symbol, channel, "ignored unexpected channel");
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        socket.send(Message::Pong(payload)).await.map_err(transport)?;
                    }
                    Message::Close(_) => return Err(DepthSessionError::ServerClosed),
                    Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
                }
            }
        }
    }
}

/// Reconnect until the receiver is dropped, saying [`BookSignal::Down`] each
/// time a connection ends.
pub async fn run_depth_with_reconnect(
    url: &str,
    symbol: &str,
    signals: &Sender<BookSignal>,
    mut backoff: Backoff,
) {
    let mut mapper = BookMapper::new(symbol);
    loop {
        let result = run_depth_session(url, symbol, signals, &mut mapper).await;
        if mapper.is_synchronized() {
            backoff.reset();
        }
        match result {
            Ok(()) | Err(DepthSessionError::ConsumerClosed) => return,
            Err(error) => warn!(symbol, %error, action = "reconnect", "Hyperliquid L2 ended"),
        }
        if signals.send(BookSignal::Down).await.is_err() {
            return;
        }
        let delay = backoff.next_delay();
        tokio::select! {
            () = signals.closed() => return,
            () = tokio::time::sleep(delay) => {}
        }
    }
}
