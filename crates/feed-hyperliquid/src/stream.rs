//! Reconnecting Hyperliquid public-trades WebSocket.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_sources::reconnect::Backoff;
use tokio::sync::{mpsc::Sender, watch};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

use crate::wire::{MappedBatch, TradeMapper, TradeMessage, parse_trade_message};

/// Hyperliquid mainnet WebSocket endpoint.
pub const HYPERLIQUID_WS_URL: &str = "wss://api.hyperliquid.xyz/ws";

/// Application heartbeat cadence, safely below the venue's 60-second idle
/// disconnect threshold.
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

/// Why one trade connection ended.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TradeSessionError {
    /// UI receiver was dropped.
    #[error("trade consumer closed")]
    ConsumerClosed,
    /// Connect, read, or write failure.
    #[error("trade websocket error: {0}")]
    Transport(String),
    /// Malformed protocol envelope or trade payload.
    #[error("trade payload decode error: {0}")]
    Decode(String),
    /// Server sent a close frame or ended the stream.
    #[error("trade websocket closed{}", .reason.as_deref().map_or_else(String::new, |reason| format!(": {reason}")))]
    ServerClosed { reason: Option<String> },
    /// No frame of any kind arrived for this long.
    #[error("no trade websocket frame for {} ms", .0.as_millis())]
    IdleTimeout(Duration),
}

impl TradeSessionError {
    /// Stable class for logs.
    #[must_use]
    pub fn error_class(&self) -> &'static str {
        match self {
            Self::ConsumerClosed => "consumer_closed",
            Self::Transport(_) => "transport",
            Self::Decode(_) => "wire_decode",
            Self::ServerClosed { .. } => "server_closed",
            Self::IdleTimeout(_) => "idle_timeout",
        }
    }
}

/// Run one subscribed trade connection until it closes.
///
/// The mapper lives outside a connection so the initial recovery batch and
/// reconnect replay are deduplicated against the already-published timeline,
/// and a reconnect that does not reach it is marked in
/// [`MappedBatch::loss_since_ms`], ahead of the trades it qualifies.
///
/// No inbound frame for `idle_timeout` ends the connection. The heartbeat
/// runs at most every half window, so the venue's pong keeps a quiet but
/// healthy socket alive.
///
/// # Errors
///
/// Returns a typed transport/protocol/consumer/idle termination reason.
pub async fn run_trade_session(
    url: &str,
    symbol: &str,
    trades: &Sender<MappedBatch>,
    connected: &watch::Sender<bool>,
    mapper: &mut TradeMapper,
    idle_timeout: Duration,
) -> Result<(), TradeSessionError> {
    let symbol = symbol.to_uppercase();
    mapper.resume();
    info!(target: "quantick::feed", symbol, url, "connecting Hyperliquid trades websocket");
    let connection = tokio::select! {
        () = trades.closed() => return Err(TradeSessionError::ConsumerClosed),
        result = tokio_tungstenite::connect_async(url) => result,
    }
    .map_err(|error| TradeSessionError::Transport(error.to_string()))?;
    let (mut socket, _response) = connection;
    let subscription = serde_json::json!({
        "method": "subscribe",
        "subscription": { "type": "trades", "coin": symbol }
    });
    socket
        .send(Message::Text(subscription.to_string()))
        .await
        .map_err(|error| TradeSessionError::Transport(error.to_string()))?;
    info!(target: "quantick::feed", symbol, "Hyperliquid trades websocket subscribed");

    let heartbeat_every = HEARTBEAT_INTERVAL
        .min(idle_timeout / 2)
        .max(Duration::from_millis(1));
    let mut heartbeat = tokio::time::interval(heartbeat_every);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let silence = tokio::time::sleep(idle_timeout);
    tokio::pin!(silence);
    loop {
        // Biased toward a waiting frame: after a slow hand-off to the
        // consumer, a buffered frame proves the socket alive.
        tokio::select! {
            biased;
            () = trades.closed() => return Err(TradeSessionError::ConsumerClosed),
            frame = socket.next() => {
                let Some(frame) = frame else {
                    return Err(TradeSessionError::ServerClosed { reason: None });
                };
                let message = frame
                    .map_err(|error| TradeSessionError::Transport(error.to_string()))?;
                match message {
                    Message::Text(text) => {
                        match parse_trade_message(text.as_str())
                            .map_err(|error| TradeSessionError::Decode(error.to_string()))?
                        {
                            TradeMessage::Trades(raw) => {
                                let batch = mapper.map_batch(raw);
                                if !batch.errors.is_empty() || batch.stale > 0 {
                                    warn!(
                                        target: "quantick::feed",
                                        symbol,
                                        malformed = batch.errors.len(),
                                        stale = batch.stale,
                                        duplicates = batch.duplicates,
                                        first_error = batch.errors.first().map(ToString::to_string),
                                        action = "skip_invalid_rows",
                                        "Hyperliquid trade batch was only partially usable"
                                    );
                                } else if batch.duplicates > 0 {
                                    debug!(
                                        target: "quantick::feed",
                                        symbol,
                                        duplicates = batch.duplicates,
                                        "suppressed Hyperliquid recovery overlap"
                                    );
                                }
                                if let Some(since_ms) = batch.loss_since_ms {
                                    warn!(
                                        target: "quantick::feed",
                                        symbol,
                                        since_ms,
                                        "Hyperliquid reconnected past its recovery window; trades may be missing"
                                    );
                                }
                                if !batch.trades.is_empty() {
                                    trades
                                        .send(batch)
                                        .await
                                        .map_err(|_| TradeSessionError::ConsumerClosed)?;
                                }
                            }
                            TradeMessage::Subscribed => {
                                let _ = connected.send(true);
                                debug!(target: "quantick::feed", symbol, "trade subscription acknowledged");
                            }
                            TradeMessage::Pong => {}
                            TradeMessage::Other { channel } => {
                                debug!(target: "quantick::feed", symbol, channel, "ignored unexpected channel");
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        socket
                            .send(Message::Pong(payload))
                            .await
                            .map_err(|error| TradeSessionError::Transport(error.to_string()))?;
                    }
                    Message::Close(frame) => {
                        let reason = frame.map(|frame| format!("{} {}", u16::from(frame.code), frame.reason));
                        return Err(TradeSessionError::ServerClosed { reason });
                    }
                    Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
                }
                // Restarted once the frame is handled, so time spent waiting
                // on the consumer never counts as socket silence.
                silence.as_mut().reset(tokio::time::Instant::now() + idle_timeout);
            }
            _ = heartbeat.tick() => {
                socket
                    .send(Message::Text(r#"{"method":"ping"}"#.into()))
                    .await
                    .map_err(|error| TradeSessionError::Transport(error.to_string()))?;
            }
            () = &mut silence => return Err(TradeSessionError::IdleTimeout(idle_timeout)),
        }
    }
}

/// Keep the trade stream alive across API-server disconnects and sockets
/// silent for `idle_timeout`.
pub async fn run_trades_with_reconnect(
    url: &str,
    symbol: &str,
    trades: &Sender<MappedBatch>,
    connected: &watch::Sender<bool>,
    mut mapper: TradeMapper,
    mut backoff: Backoff,
    idle_timeout: Duration,
) {
    let symbol = symbol.to_uppercase();
    loop {
        let published_before = mapper.published_count();
        let result =
            run_trade_session(url, &symbol, trades, connected, &mut mapper, idle_timeout).await;
        if mapper.published_count() > published_before {
            // A connection that carried data was healthy, however long it
            // lasted. The next isolated disconnect starts at the base delay.
            backoff.reset();
        }
        match result {
            Ok(()) => quantick_engine::invariant::broken(
                "the open-ended trade session never returns success",
            ),
            Err(TradeSessionError::ConsumerClosed) => {
                info!(target: "quantick::feed", symbol, "trade consumer gone; stopping Hyperliquid feed");
                return;
            }
            Err(error) => {
                // Publish the transport loss before the reconnect wait. A
                // quiet tape is not evidence either way; only the socket and
                // subscription lifecycle drive this signal.
                let _ = connected.send(false);
                warn!(
                    target: "quantick::feed",
                    symbol,
                    error_class = error.error_class(),
                    %error,
                    action = "reconnect",
                    "Hyperliquid trade session ended"
                );
            }
        }
        if trades.is_closed() {
            return;
        }
        let delay = backoff.next_delay();
        info!(
            target: "quantick::feed",
            symbol,
            attempt = backoff.attempt(),
            delay_ms = delay.as_millis() as u64,
            "backing off before Hyperliquid trade reconnect"
        );
        tokio::select! {
            () = trades.closed() => return,
            () = tokio::time::sleep(delay) => {}
        }
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod stream_tests;
