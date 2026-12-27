//! One synchronized Binance diff-depth WebSocket session.
//!
//! Correct bootstrap order matters:
//!
//! 1. open the WebSocket;
//! 2. buffer diff events while fetching a REST snapshot;
//! 3. discard events already represented by the snapshot;
//! 4. require the first applied event to cover `last_update_id + 1`;
//! 5. publish the snapshot and absolute deltas only after that bridge.
//!
//! A sequence gap after synchronization ends this session. The reconnect layer
//! opens a fresh socket and starts a new generation, so consumers can render a
//! visible data-quality gap rather than carrying stale liquidity forward.

use quantick_engine::invariant::Invariant;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_orderbook::BookSnapshot;
use quantick_sources::reconnect::DEFAULT_IDLE_TIMEOUT_SECS;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc::Sender;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, protocol::CloseFrame},
};
use tracing::{info, warn};

use super::snapshot::{DepthSnapshotError, DepthSnapshotSource, MAX_DEPTH_LIMIT};
use super::sync::{DepthApplyError, DepthSynchronizer, SyncApplyOutcome};
use super::wire::{DepthSnapshot, DepthUpdate, DepthWireError, parse_update};

/// Maximum diff events retained while a REST snapshot is in flight.
pub const DEFAULT_DEPTH_BUFFER_CAPACITY: usize = 8_192;

/// Runtime parameters for depth sessions and reconnects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthSessionConfig {
    /// Market-specific snapshot bridge and stream continuity rules.
    pub market: crate::BinanceMarket,
    /// Requested REST levels per side, clamped to `1..=5000`.
    pub snapshot_limit: u16,
    /// Maximum diff events buffered during bootstrap.
    pub buffer_capacity: usize,
    /// Maximum snapshot refetches before reconnecting the WebSocket.
    pub max_snapshot_attempts: u32,
    /// First generation emitted by [`run_depth_with_reconnect`](super::reconnect::run_depth_with_reconnect).
    ///
    /// A controller should pass a monotonically increasing epoch when capture
    /// is disabled and later re-enabled, preventing stale events from an older
    /// task from sharing a generation with the new capture.
    pub initial_generation: u64,
    /// How long the socket may deliver no frame at all, not even a pong,
    /// before the session ends.
    pub idle_timeout: Duration,
}

impl Default for DepthSessionConfig {
    fn default() -> Self {
        Self {
            market: crate::BinanceMarket::Spot,
            snapshot_limit: MAX_DEPTH_LIMIT,
            buffer_capacity: DEFAULT_DEPTH_BUFFER_CAPACITY,
            max_snapshot_attempts: 5,
            initial_generation: 1,
            idle_timeout: Duration::from_secs(DEFAULT_IDLE_TIMEOUT_SECS),
        }
    }
}

impl DepthSessionConfig {
    fn normalized(self) -> Self {
        Self {
            market: self.market,
            snapshot_limit: self.snapshot_limit.clamp(1, self.market.max_depth()),
            buffer_capacity: self.buffer_capacity.max(1),
            max_snapshot_attempts: self.max_snapshot_attempts.max(1),
            initial_generation: self.initial_generation,
            idle_timeout: self.idle_timeout,
        }
    }
}

// The depth stream vocabulary is provider-neutral domain code and lives in
// `quantick-orderbook`, so a second venue (MetaTrader's DOM, via
// `SnapshotDiffer`) can speak it without depending on this crate. Re-exported
// here because this module's public surface is where consumers already look.
pub use quantick_orderbook::stream::{DepthEvent, DepthResyncReason, DepthStatus};

/// Failure ending one WebSocket generation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DepthSessionError {
    /// Consumer receiver was dropped.
    #[error("depth consumer closed")]
    ConsumerClosed,
    /// WebSocket connect/read/write failure.
    #[error("depth websocket error: {0}")]
    Transport(String),
    /// Server closed the WebSocket.
    #[error("depth websocket closed{}", .reason.as_deref().map_or_else(String::new, |reason| format!(": {reason}")))]
    ServerClosed {
        /// Optional close-code/reason summary.
        reason: Option<String>,
    },
    /// No frame of any kind arrived for this long.
    #[error("no depth websocket frame for {} ms", .0.as_millis())]
    IdleTimeout(Duration),
    /// REST snapshot failure.
    #[error("{0}")]
    Snapshot(DepthSnapshotError),
    /// Malformed diff payload.
    #[error("depth update decode error: {0}")]
    Wire(DepthWireError),
    /// Synchronization or generic order-book failure.
    #[error("{0}")]
    Apply(DepthApplyError),
    /// Bootstrap event buffer reached its hard limit.
    #[error("depth bootstrap buffer reached capacity {capacity}")]
    BufferOverflow {
        /// Configured hard limit.
        capacity: usize,
        /// First update id retained, when known.
        first_update_id: Option<u64>,
        /// Last final update id retained, when known.
        last_update_id: Option<u64>,
    },
    /// Too many stale snapshot attempts on the same WebSocket.
    #[error("depth snapshot did not bridge after {attempts} attempts")]
    SnapshotAttemptsExhausted {
        /// Attempts made.
        attempts: u32,
    },
}

impl DepthSessionError {
    /// Stable class suitable for structured logs and consumer status.
    #[must_use]
    pub fn error_class(&self) -> &'static str {
        match self {
            Self::ConsumerClosed => "consumer_closed",
            Self::Transport(_) => "transport",
            Self::ServerClosed { .. } => "server_closed",
            Self::IdleTimeout(_) => "idle_timeout",
            Self::Snapshot(_) => "snapshot",
            Self::Wire(_) => "wire_decode",
            Self::Apply(DepthApplyError::Gap { .. }) => "sequence_gap",
            Self::Apply(DepthApplyError::Book(
                quantick_orderbook::BookError::PreviousUpdateMismatch { .. },
            )) => "sequence_gap",
            Self::Apply(_) => "book_apply",
            Self::BufferOverflow { .. } => "buffer_overflow",
            Self::SnapshotAttemptsExhausted { .. } => "snapshot_attempts_exhausted",
        }
    }
}

impl From<DepthSnapshotError> for DepthSessionError {
    fn from(error: DepthSnapshotError) -> Self {
        Self::Snapshot(error)
    }
}

impl From<DepthWireError> for DepthSessionError {
    fn from(error: DepthWireError) -> Self {
        Self::Wire(error)
    }
}

impl From<DepthApplyError> for DepthSessionError {
    fn from(error: DepthApplyError) -> Self {
        Self::Apply(error)
    }
}

/// The depth WebSocket and the silence that ends it.
///
/// Only a socket without any frame is silent. Binance documents no minimum
/// rate for depth updates, so a quiet book is not an error: a client ping goes
/// out every half window and the pong keeps a healthy socket alive. The
/// venue's own pings are too rare for that (every 3 minutes on USD-M).
struct DepthSocket<S = MaybeTlsStream<TcpStream>> {
    ws: WebSocketStream<S>,
    probe: Interval,
    idle_timeout: Duration,
}

impl<S: AsyncRead + AsyncWrite + Unpin> DepthSocket<S> {
    fn new(ws: WebSocketStream<S>, idle_timeout: Duration) -> Self {
        let every = (idle_timeout / 2).max(Duration::from_millis(1));
        let mut probe = tokio::time::interval_at(Instant::now() + every, every);
        probe.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            ws,
            probe,
            idle_timeout,
        }
    }

    /// The next frame, or [`DepthSessionError::IdleTimeout`]. The window opens
    /// with this call, so time spent waiting on the consumer is not silence.
    async fn next_message(&mut self) -> Result<Message, DepthSessionError> {
        let idle_timeout = self.idle_timeout;
        tokio::time::timeout(idle_timeout, self.read_while_probing())
            .await
            .map_err(|_| DepthSessionError::IdleTimeout(idle_timeout))?
    }

    async fn read_while_probing(&mut self) -> Result<Message, DepthSessionError> {
        loop {
            tokio::select! {
                biased;
                frame = self.ws.next() => {
                    return match frame {
                        Some(frame) => {
                            frame.map_err(|error| DepthSessionError::Transport(error.to_string()))
                        }
                        None => Err(DepthSessionError::ServerClosed { reason: None }),
                    };
                }
                _ = self.probe.tick() => self.send(Message::Ping(Default::default())).await?,
            }
        }
    }

    async fn send(&mut self, message: Message) -> Result<(), DepthSessionError> {
        self.ws
            .send(message)
            .await
            .map_err(|error| DepthSessionError::Transport(error.to_string()))
    }

    async fn next_update(
        &mut self,
        events: &Sender<DepthEvent>,
    ) -> Result<DepthUpdate, DepthSessionError> {
        loop {
            let message = tokio::select! {
                () = events.closed() => return Err(DepthSessionError::ConsumerClosed),
                message = self.next_message() => message?,
            };
            if let Some(update) = self.decode(message).await? {
                return Ok(update);
            }
        }
    }

    /// The update in `message`, if it carries one; a ping is answered here.
    async fn decode(&mut self, message: Message) -> Result<Option<DepthUpdate>, DepthSessionError> {
        match message {
            Message::Text(text) => Ok(Some(decode_depth_text(text.as_str())?)),
            Message::Ping(payload) => {
                self.send(Message::Pong(payload)).await?;
                Ok(None)
            }
            Message::Close(frame) => Err(DepthSessionError::ServerClosed {
                reason: frame.as_ref().map(close_reason),
            }),
            Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => Ok(None),
        }
    }
}

/// Build a raw Spot diff-depth URL at Binance's fastest documented cadence.
#[must_use]
pub fn depth_stream_url(base: &str, symbol: &str) -> String {
    format!("{base}/{}@depth@100ms", symbol.to_lowercase())
}

/// Decode one diff-depth text frame without network access.
///
/// # Errors
///
/// Returns the typed wire error for malformed data.
pub fn decode_depth_text(text: &str) -> Result<DepthUpdate, DepthWireError> {
    parse_update(text)
}

/// Connect and run one synchronized depth generation.
///
/// The WebSocket is always connected before `source.fetch_depth` is first
/// called. The function returns on transport close/error, unsafe sequence gap,
/// snapshot failure or consumer cancellation; use
/// [`run_depth_with_reconnect`](super::reconnect::run_depth_with_reconnect) for
/// a persistent feed.
///
/// `synchronized` is set to `true` once the snapshot and stream bridge —
/// the reconnect loop uses it to reset its backoff after a healthy session,
/// so only sustained failure escalates the delay.
///
/// # Errors
///
/// Returns [`DepthSessionError`] and never publishes an unbridged snapshot.
pub async fn run_depth_session<S: DepthSnapshotSource>(
    url: &str,
    symbol: &str,
    source: &S,
    events: &Sender<DepthEvent>,
    config: DepthSessionConfig,
    generation: u64,
    synchronized: &mut bool,
) -> Result<(), DepthSessionError> {
    let config = config.normalized();
    let symbol = config.market.display_symbol(symbol);
    send_status(events, &symbol, generation, DepthStatus::Connecting).await?;
    // Optional metadata is resolved before opening the socket, so its latency
    // cannot fill the bounded bootstrap buffer or interrupt depth continuity.
    let price_step = tokio::select! {
        () = events.closed() => return Err(DepthSessionError::ConsumerClosed),
        result = source.fetch_price_step(&symbol) => match result {
            Ok(step) => step,
            Err(error) => {
                warn!(target: "quantick::depth", event_code = "depth_metadata_unavailable", symbol, generation, %error,
                    "instrument price step unavailable; depth remains usable without metadata");
                None
            }
        },
    };
    info!(
        target: "quantick::depth",
        schema_version = 1_u8,
        event_code = "depth_ws_connecting",
        symbol = symbol.as_str(),
        generation,
        url,
        action = "connect",
        "connecting Binance diff-depth websocket"
    );

    let connection = tokio::select! {
        () = events.closed() => return Err(DepthSessionError::ConsumerClosed),
        result = tokio_tungstenite::connect_async(url) => result,
    }
    .map_err(|error| DepthSessionError::Transport(error.to_string()))?;
    let (ws, _response) = connection;
    let mut ws = DepthSocket::new(ws, config.idle_timeout);
    info!(
        target: "quantick::depth",
        schema_version = 1_u8,
        event_code = "depth_ws_connected",
        symbol = symbol.as_str(),
        generation,
        action = "buffer",
        "Binance diff-depth websocket connected"
    );
    send_status(
        events,
        &symbol,
        generation,
        DepthStatus::Buffering {
            capacity: config.buffer_capacity,
        },
    )
    .await?;

    let mut buffered = VecDeque::new();
    let mut synchronizer = DepthSynchronizer::for_market(&symbol, generation, config.market);

    // Bootstrap may refetch a snapshot on the same already-open socket if the
    // first eligible buffered event is ahead of it.
    for attempt in 1..=config.max_snapshot_attempts {
        send_status(
            events,
            &symbol,
            generation,
            DepthStatus::SnapshotFetching {
                attempt,
                buffered_updates: buffered.len(),
            },
        )
        .await?;
        let (snapshot, observed_at_ms) = fetch_snapshot_while_buffering(
            &mut ws,
            source,
            &symbol,
            config.snapshot_limit,
            config.buffer_capacity,
            &mut buffered,
            events,
            generation,
        )
        .await?;
        info!(
            target: "quantick::depth",
            schema_version = 1_u8,
            event_code = "depth_snapshot_received",
            symbol = symbol.as_str(),
            generation,
            attempt,
            snapshot_update_id = snapshot.last_update_id,
            bid_levels = snapshot.bids.len(),
            ask_levels = snapshot.asks.len(),
            buffered_updates = buffered.len(),
            action = "install",
            "Binance depth snapshot received"
        );

        synchronizer.reset();
        synchronizer.install_snapshot(&snapshot, usize::from(config.snapshot_limit))?;
        let consumer_snapshot = snapshot
            .to_book_snapshot(usize::from(config.snapshot_limit))
            .map_err(DepthApplyError::Book)?;

        match bridge_snapshot(
            &mut ws,
            &mut synchronizer,
            &mut buffered,
            events,
            &symbol,
            generation,
            observed_at_ms,
            consumer_snapshot,
            price_step,
        )
        .await?
        {
            BridgeOutcome::Synchronized => {
                *synchronized = true;
                return run_synchronized(&mut ws, &mut synchronizer, events, &symbol, generation)
                    .await;
            }
            BridgeOutcome::SnapshotTooOld {
                snapshot_update_id,
                update,
            } => {
                let reason = DepthResyncReason::SnapshotTooOld {
                    snapshot_update_id,
                    first_update_id: update.first_update_id,
                    final_update_id: update.final_update_id,
                };
                warn!(
                    target: "quantick::depth",
                    schema_version = 1_u8,
                    event_code = "depth_snapshot_too_old",
                    symbol = symbol.as_str(),
                    generation,
                    attempt,
                    snapshot_update_id,
                    first_update_id = update.first_update_id,
                    final_update_id = update.final_update_id,
                    action = "refetch_snapshot",
                    "depth snapshot cannot bridge buffered stream"
                );
                send_status(
                    events,
                    &symbol,
                    generation,
                    DepthStatus::Resyncing { reason },
                )
                .await?;
                buffered.push_front(update);
            }
        }
    }

    let attempts = config.max_snapshot_attempts;
    send_status(
        events,
        &symbol,
        generation,
        DepthStatus::Resyncing {
            reason: DepthResyncReason::SnapshotAttemptsExhausted { attempts },
        },
    )
    .await?;
    Err(DepthSessionError::SnapshotAttemptsExhausted { attempts })
}

enum BridgeOutcome {
    Synchronized,
    SnapshotTooOld {
        snapshot_update_id: u64,
        update: DepthUpdate,
    },
}

#[allow(clippy::too_many_arguments)]
async fn bridge_snapshot(
    ws: &mut DepthSocket,
    synchronizer: &mut DepthSynchronizer,
    buffered: &mut VecDeque<DepthUpdate>,
    events: &Sender<DepthEvent>,
    symbol: &str,
    generation: u64,
    observed_at_ms: i64,
    consumer_snapshot: BookSnapshot,
    price_step: Option<rust_decimal::Decimal>,
) -> Result<BridgeOutcome, DepthSessionError> {
    let snapshot_update_id = consumer_snapshot.last_update_id();
    let mut consumer_snapshot = Some(consumer_snapshot);
    loop {
        let update = match buffered.pop_front() {
            Some(update) => update,
            None => ws.next_update(events).await?,
        };
        match synchronizer.apply(&update) {
            Ok(SyncApplyOutcome::Stale { .. }) => {}
            Ok(SyncApplyOutcome::Applied {
                bridged_snapshot: true,
                final_update_id,
                bid_levels,
                ask_levels,
                ..
            }) => {
                let snapshot = consumer_snapshot
                    .take()
                    .invariant("bridge publishes its snapshot exactly once");
                send_event(
                    events,
                    DepthEvent::Snapshot {
                        symbol: symbol.to_string(),
                        generation,
                        observed_at_ms,
                        effective_at_ms: snapshot_effective_at_ms(
                            observed_at_ms,
                            update.event_time_ms,
                        ),
                        price_step,
                        snapshot,
                    },
                )
                .await?;
                publish_update(events, symbol, generation, &update, true).await?;
                send_status(
                    events,
                    symbol,
                    generation,
                    DepthStatus::Synchronized {
                        last_update_id: final_update_id,
                        bid_levels,
                        ask_levels,
                    },
                )
                .await?;
                info!(
                    target: "quantick::depth",
                    schema_version = 1_u8,
                    event_code = "depth_sync_ready",
                    symbol,
                    generation,
                    snapshot_update_id,
                    last_update_id = final_update_id,
                    bid_levels,
                    ask_levels,
                    buffered_remaining = buffered.len(),
                    action = "stream",
                    "depth snapshot and websocket are synchronized"
                );

                // Apply and publish events that arrived while the snapshot was
                // fetched before switching to direct socket consumption.
                while let Some(pending) = buffered.pop_front() {
                    apply_live_update(synchronizer, events, symbol, generation, &pending).await?;
                }
                return Ok(BridgeOutcome::Synchronized);
            }
            Ok(SyncApplyOutcome::Applied {
                bridged_snapshot: false,
                ..
            }) => quantick_engine::invariant::broken(
                "awaiting-bridge phase must mark its first apply as a bridge",
            ),
            Err(DepthApplyError::Gap { .. }) => {
                return Ok(BridgeOutcome::SnapshotTooOld {
                    snapshot_update_id,
                    update,
                });
            }
            Err(error) => return Err(error.into()),
        }
    }
}

async fn run_synchronized(
    ws: &mut DepthSocket,
    synchronizer: &mut DepthSynchronizer,
    events: &Sender<DepthEvent>,
    symbol: &str,
    generation: u64,
) -> Result<(), DepthSessionError> {
    loop {
        let update = ws.next_update(events).await?;
        apply_live_update(synchronizer, events, symbol, generation, &update).await?;
    }
}

async fn apply_live_update(
    synchronizer: &mut DepthSynchronizer,
    events: &Sender<DepthEvent>,
    symbol: &str,
    generation: u64,
    update: &DepthUpdate,
) -> Result<(), DepthSessionError> {
    match synchronizer.apply(update) {
        Ok(SyncApplyOutcome::Stale { .. }) => Ok(()),
        Ok(SyncApplyOutcome::Applied { .. }) => {
            publish_update(events, symbol, generation, update, false).await
        }
        Err(
            error @ DepthApplyError::Gap {
                expected_update_id,
                got_first_update_id,
                got_final_update_id,
                ..
            },
        ) => {
            let reason = DepthResyncReason::SequenceGap {
                expected_update_id,
                first_update_id: got_first_update_id,
                final_update_id: got_final_update_id,
            };
            send_status(
                events,
                symbol,
                generation,
                DepthStatus::Resyncing { reason },
            )
            .await?;
            Err(error.into())
        }
        Err(error) => Err(error.into()),
    }
}

async fn publish_update(
    events: &Sender<DepthEvent>,
    symbol: &str,
    generation: u64,
    update: &DepthUpdate,
    snapshot_bridge: bool,
) -> Result<(), DepthSessionError> {
    let delta = if snapshot_bridge {
        update.to_snapshot_bridge_delta()
    } else {
        update.to_book_delta()
    }
    .map_err(DepthApplyError::Book)?;
    send_event(
        events,
        DepthEvent::Update {
            symbol: symbol.to_string(),
            generation,
            event_time_ms: update.event_time_ms,
            delta,
        },
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn fetch_snapshot_while_buffering<S: DepthSnapshotSource>(
    ws: &mut DepthSocket,
    source: &S,
    symbol: &str,
    limit: u16,
    buffer_capacity: usize,
    buffered: &mut VecDeque<DepthUpdate>,
    events: &Sender<DepthEvent>,
    generation: u64,
) -> Result<(DepthSnapshot, i64), DepthSessionError> {
    let fetch = source.fetch_depth(symbol, limit);
    tokio::pin!(fetch);
    loop {
        tokio::select! {
            () = events.closed() => return Err(DepthSessionError::ConsumerClosed),
            result = &mut fetch => {
                let snapshot = result?;
                return Ok((snapshot, wall_clock_ms()));
            }
            message = ws.next_message() => {
                if let Some(update) = ws.decode(message?).await? {
                    if buffered.len() >= buffer_capacity {
                        let first_update_id = buffered.front().map(|event| event.first_update_id);
                        let last_update_id = buffered.back().map(|event| event.final_update_id);
                        warn!(
                            target: "quantick::depth",
                            schema_version = 1_u8,
                            event_code = "depth_buffer_overflow",
                            symbol,
                            generation,
                            capacity = buffer_capacity,
                            ?first_update_id,
                            ?last_update_id,
                            action = "reconnect",
                            "depth bootstrap buffer is full"
                        );
                        return Err(DepthSessionError::BufferOverflow {
                            capacity: buffer_capacity,
                            first_update_id,
                            last_update_id,
                        });
                    }
                    buffered.push_back(update);
                }
            }
        }
    }
}

fn close_reason(frame: &CloseFrame<'_>) -> String {
    format!("code={} reason={}", frame.code, frame.reason)
}

async fn send_status(
    events: &Sender<DepthEvent>,
    symbol: &str,
    generation: u64,
    status: DepthStatus,
) -> Result<(), DepthSessionError> {
    send_event(
        events,
        DepthEvent::Status {
            symbol: symbol.to_string(),
            generation,
            status,
        },
    )
    .await
}

async fn send_event(
    events: &Sender<DepthEvent>,
    event: DepthEvent,
) -> Result<(), DepthSessionError> {
    events
        .send(event)
        .await
        .map_err(|_| DepthSessionError::ConsumerClosed)
}

fn wall_clock_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn snapshot_effective_at_ms(observed_at_ms: i64, bridge_event_time_ms: i64) -> i64 {
    observed_at_ms.min(bridge_event_time_ms.saturating_sub(1))
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod stream_tests;
