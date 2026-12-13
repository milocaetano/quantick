//! Venue-native candle history over Hyperliquid's WebSocket `post` method.
//!
//! Hyperliquid serves `candleSnapshot` through its info API, which is reachable
//! two ways: an HTTP endpoint, or the `post` method on a WebSocket. This crate
//! takes the WebSocket, deliberately — it has no HTTP client and gains none
//! here, so the whole venue keeps talking over one transport.
//!
//! The request runs on **its own short-lived connection**: connect, post, read
//! the reply, close. That makes correlation trivial (one socket carries exactly
//! one outstanding request, so an `id` mismatch is the only check needed) and,
//! more importantly, keeps the live trade session untouched. Candle history is
//! fetched when a pane opens; the trade stream is the thing that must not
//! stutter, and threading a request-reply state machine through its hot loop
//! would put a once-per-pane convenience in the path of every print.
//!
//! # What a Hyperliquid candle says
//!
//! It reports its own trade count (`n`) but no aggressor split, so `buy_volume`
//! and `sell_volume` each carry half the volume: [`Bar::volume`] stays exact and
//! [`Bar::delta`] is identically zero, meaning *not measured*. Only Binance
//! publishes the split, and only there does delta over candles mean anything.

use std::collections::BTreeMap;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use quantick_engine::Bar;
use rust_decimal::Decimal;
use serde_json::Value;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

/// The interval quantick asks for; longer ones are folded locally.
pub const CANDLE_INTERVAL_1M: &str = "1m";

/// The daily interval quantick asks for when a chart is cut at a day or
/// longer. Hyperliquid opens a `1d` candle at 00:00 UTC.
pub const CANDLE_INTERVAL_1D: &str = "1d";

/// Milliseconds in the [`CANDLE_INTERVAL_1M`] bucket.
pub const ONE_MINUTE_MS: i64 = 60_000;

/// Every `candleSnapshot` interval Hyperliquid serves, by its length. No
/// `6h`: a chart cut there folds `2h`.
const CANDLE_INTERVALS: [(i64, &str); 14] = [
    (ONE_MINUTE_MS, "1m"),
    (3 * ONE_MINUTE_MS, "3m"),
    (5 * ONE_MINUTE_MS, "5m"),
    (15 * ONE_MINUTE_MS, "15m"),
    (30 * ONE_MINUTE_MS, "30m"),
    (60 * ONE_MINUTE_MS, "1h"),
    (2 * 60 * ONE_MINUTE_MS, "2h"),
    (4 * 60 * ONE_MINUTE_MS, "4h"),
    (8 * 60 * ONE_MINUTE_MS, "8h"),
    (12 * 60 * ONE_MINUTE_MS, "12h"),
    (quantick_engine::time_bucket::DAY_MS, "1d"),
    (3 * quantick_engine::time_bucket::DAY_MS, "3d"),
    (quantick_engine::time_bucket::WEEK_MS, "1w"),
    (quantick_engine::time_bucket::CALENDAR_MONTH_MS, "1M"),
];

/// The `candleSnapshot` interval serving candles `interval_ms` long, or
/// `None` for a length Hyperliquid does not serve.
#[must_use]
pub fn candle_interval_for(interval_ms: i64) -> Option<&'static str> {
    CANDLE_INTERVALS
        .iter()
        .find(|(length, _)| *length == interval_ms)
        .map(|(_, name)| *name)
}

/// Candles requested per page.
///
/// Hyperliquid caps a `candleSnapshot` at 5 000 rows and answers a wider window
/// by truncating it, so asking for more would silently lose the tail. Ninety
/// days of one-minute candles is ~26 pages at this size.
pub const MAX_CANDLES_PER_REQUEST: i64 = 5_000;

/// How long one request-reply exchange may take before it is abandoned.
///
/// Generous: a 5 000-candle page is a large message and the venue is
/// occasionally slow. Bounded all the same, because a pane waiting on a socket
/// that will never answer is the failure this exists to prevent.
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);

/// How long the polite close frame may take before the socket is simply
/// dropped. The bars are already collected by then; nothing is riding on it.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Pages that may be fetched for one history request.
///
/// A week needs ~3, and no single request asks for more — a *load older*
/// repeats the span rather than extending it. The bound is what stops a venue
/// that keeps answering
/// with the same bucket from paging forever; it is deliberately far above any
/// legitimate need, so hitting it means something is wrong, not that the span
/// was ambitious.
const MAX_PAGES: u32 = 128;

/// Something went wrong fetching candles. Transport-shaped, like the trade
/// session's error next door.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandleError {
    /// Connect, read, or write failure.
    Transport(String),
    /// The venue answered, but not with a candle snapshot.
    Protocol(String),
    /// No reply arrived within [`REPLY_TIMEOUT`].
    Timeout,
}

impl std::fmt::Display for CandleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(error) => write!(f, "candle websocket error: {error}"),
            Self::Protocol(error) => write!(f, "candle protocol error: {error}"),
            Self::Timeout => f.write_str("candle request timed out"),
        }
    }
}

impl std::error::Error for CandleError {}

/// One candle as Hyperliquid sends it.
///
/// Prices and volume stay decimal **strings** until [`Candle::to_bar`], so a
/// malformed number is a mapping decision rather than an opaque deserialisation
/// failure — the same shape the Binance kline mapper uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candle {
    /// Bucket start, epoch ms (`t`).
    pub open_time: i64,
    /// Bucket end as the venue reports it, epoch ms (`T`).
    pub close_time: i64,
    /// Open price (`o`).
    pub open: String,
    /// High price (`h`).
    pub high: String,
    /// Low price (`l`).
    pub low: String,
    /// Close price (`c`).
    pub close: String,
    /// Volume over the bucket (`v`).
    pub volume: String,
    /// Trades in the bucket (`n`) — the venue's own count.
    pub trades: u64,
}

impl Candle {
    /// Map to an engine [`Bar`] covering `interval_ms`, or `None` when the row
    /// is empty or incoherent.
    ///
    /// `close_time` is computed from the bucket rather than copied, so every
    /// provider's candles carry one rule; the fixture test pins that
    /// Hyperliquid's own `T` agrees.
    #[must_use]
    pub fn to_bar(&self, interval_ms: i64) -> Option<Bar> {
        let open = positive(&self.open)?;
        let high = positive(&self.high)?;
        let low = positive(&self.low)?;
        let close = positive(&self.close)?;
        let volume = Decimal::from_str_exact(&self.volume).ok()?;

        // Empty buckets are dropped, per the engine's empty-interval rule.
        if volume <= Decimal::ZERO {
            return None;
        }
        if high < low || open > high || open < low || close > high || close < low {
            return None;
        }

        // No aggressor split exists here: half each side keeps the volume the
        // venue reported exact and leaves delta at zero, which reads as "not
        // measured" rather than "measured and balanced".
        let half = volume / Decimal::TWO;
        Some(Bar {
            open_time: self.open_time,
            close_time: self.open_time.saturating_add(interval_ms.saturating_sub(1)),
            open,
            high,
            low,
            close,
            buy_volume: half,
            sell_volume: half,
            trade_count: self.trades,
        })
    }
}

fn positive(text: &str) -> Option<Decimal> {
    let value = Decimal::from_str_exact(text).ok()?;
    (value > Decimal::ZERO).then_some(value)
}

/// Read one candle object.
fn value_to_candle(row: &Value) -> Option<Candle> {
    let text = |key: &str| row.get(key)?.as_str().map(str::to_owned);
    Some(Candle {
        open_time: row.get("t")?.as_i64()?,
        close_time: row.get("T")?.as_i64()?,
        open: text("o")?,
        high: text("h")?,
        low: text("l")?,
        close: text("c")?,
        volume: text("v")?,
        // Absent rather than fatal: the count is the one field a bar can carry
        // as "not reported" without misleading anyone.
        trades: row.get("n").and_then(Value::as_u64).unwrap_or(0),
    })
}

/// What one frame off the candle socket turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandleReply {
    /// A `candleSnapshot` answer, with the id it answers.
    Snapshot {
        /// The request id this answers.
        id: u64,
        /// The candles, in whatever order the venue returned them.
        candles: Vec<Candle>,
    },
    /// The venue reported an error for a request.
    Failed {
        /// What it said.
        message: String,
    },
    /// Anything else on the socket — a pong, an unrelated channel. Ignored.
    Other,
}

/// Decode one WebSocket text frame from the candle socket.
///
/// Rows that are not candle objects are skipped rather than failing the frame,
/// matching how the rest of this crate treats a partially usable batch.
///
/// # Errors
///
/// Returns [`CandleError::Protocol`] when the frame is not JSON at all.
pub fn parse_candle_reply(text: &str) -> Result<CandleReply, CandleError> {
    let frame: Value =
        serde_json::from_str(text).map_err(|error| CandleError::Protocol(error.to_string()))?;
    match frame.get("channel").and_then(Value::as_str) {
        Some("post") => {}
        Some("error") => {
            return Ok(CandleReply::Failed {
                message: frame
                    .get("data")
                    .and_then(Value::as_str)
                    .unwrap_or("unspecified")
                    .to_owned(),
            });
        }
        _ => return Ok(CandleReply::Other),
    }
    let Some(data) = frame.get("data") else {
        return Ok(CandleReply::Other);
    };
    let Some(id) = data.get("id").and_then(Value::as_u64) else {
        return Ok(CandleReply::Other);
    };
    let response = data.get("response");
    // An info request that failed comes back as an error response rather than
    // on the error channel.
    if response.and_then(|r| r.get("type")).and_then(Value::as_str) == Some("error") {
        return Ok(CandleReply::Failed {
            message: response
                .and_then(|r| r.get("payload"))
                .map_or_else(|| "unspecified".to_owned(), ToString::to_string),
        });
    }
    let rows = response
        .and_then(|r| r.get("payload"))
        .and_then(|p| p.get("data"))
        .and_then(Value::as_array);
    let Some(rows) = rows else {
        return Ok(CandleReply::Other);
    };
    Ok(CandleReply::Snapshot {
        id,
        candles: rows.iter().filter_map(value_to_candle).collect(),
    })
}

/// Build the `post` frame asking for one page of candles.
#[must_use]
pub fn candle_request(id: u64, coin: &str, interval: &str, start_ms: i64, end_ms: i64) -> String {
    serde_json::json!({
        "method": "post",
        "id": id,
        "request": {
            "type": "info",
            "payload": {
                "type": "candleSnapshot",
                "req": {
                    "coin": coin,
                    "interval": interval,
                    "startTime": start_ms,
                    "endTime": end_ms,
                }
            }
        }
    })
    .to_string()
}

/// What a history fetch came back with, and whether it covers the whole span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandleHistory {
    /// Candles, ascending by `open_time`, deduplicated.
    pub bars: Vec<Bar>,
    /// Whether the requested span was covered end to end. False means the
    /// venue stopped answering partway and these are what arrived first.
    pub complete: bool,
}

/// Fetch one-minute candles covering `[from_ms, to_ms]` over a dedicated
/// short-lived WebSocket.
///
/// Pages forward, merging through a [`BTreeMap`] keyed by open time so repeated
/// buckets across page boundaries settle deterministically and no sort is
/// needed. Returns what it collected — labelled incomplete — when the venue
/// stops answering, rather than failing the whole span.
///
/// # Errors
///
/// Returns [`CandleError`] only when the connection could not be established at
/// all; a failure partway through comes back as an incomplete [`CandleHistory`].
pub async fn fetch_history(
    url: &str,
    coin: &str,
    interval: &str,
    interval_ms: i64,
    from_ms: i64,
    to_ms: i64,
) -> Result<CandleHistory, CandleError> {
    let coin = coin.to_uppercase();
    debug!(target: "quantick::feed", coin, url, from_ms, to_ms, "opening a candle socket");
    let (mut socket, _response) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| CandleError::Transport(error.to_string()))?;

    let mut bars: BTreeMap<i64, Bar> = BTreeMap::new();
    let mut cursor = from_ms;
    let mut pages = 0_u32;
    let mut dropped = 0_u64;
    let mut complete = true;

    while cursor <= to_ms && pages < MAX_PAGES {
        let id = u64::from(pages).saturating_add(1);
        // One page is at most MAX_CANDLES_PER_REQUEST buckets wide: a wider
        // window comes back truncated, and the tail would be lost in silence.
        let page_end = cursor
            .saturating_add(interval_ms.saturating_mul(MAX_CANDLES_PER_REQUEST))
            .min(to_ms);
        let candles = match request_page(&mut socket, id, &coin, interval, cursor, page_end).await {
            Ok(candles) => candles,
            Err(error) => {
                warn!(
                    target: "quantick::feed",
                    schema_version = 1_u8,
                    event_code = "HYPERLIQUID_OHLCV_INCOMPLETE",
                    coin,
                    interval,
                    pages,
                    collected = bars.len(),
                    reached_ms = cursor,
                    requested_to_ms = to_ms,
                    %error,
                    action = "return_partial",
                    "candle history stopped short; returning what was collected"
                );
                complete = false;
                break;
            }
        };
        pages = pages.saturating_add(1);
        if candles.is_empty() {
            break; // nothing further in this span
        }

        let mut newest = cursor;
        for candle in &candles {
            newest = newest.max(candle.open_time);
            match candle.to_bar(interval_ms) {
                Some(bar) => {
                    bars.insert(bar.open_time, bar);
                }
                None => dropped = dropped.saturating_add(1),
            }
        }
        // Step past the newest bucket seen; a venue returning nothing newer
        // would otherwise re-request the same window forever.
        let next = newest.saturating_add(interval_ms);
        if next <= cursor {
            break;
        }
        cursor = next;
    }
    if pages >= MAX_PAGES && cursor <= to_ms {
        complete = false;
    }

    // Best-effort and bounded: the answer is already in hand, and a venue that
    // will not take a close frame must cost the caller neither its history nor
    // an unbounded wait. The connection is dropped either way.
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, socket.close(None)).await;

    info!(
        target: "quantick::feed",
        schema_version = 1_u8,
        event_code = "HYPERLIQUID_OHLCV_READY",
        coin,
        interval,
        pages,
        bars = bars.len(),
        dropped,
        complete,
        "candle history fetched"
    );
    Ok(CandleHistory {
        bars: bars.into_values().collect(),
        complete,
    })
}

/// Post one request and read frames until its reply arrives.
async fn request_page<S>(
    socket: &mut S,
    id: u64,
    coin: &str,
    interval: &str,
    start_ms: i64,
    end_ms: i64,
) -> Result<Vec<Candle>, CandleError>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error>
        + futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    socket
        .send(Message::Text(candle_request(
            id, coin, interval, start_ms, end_ms,
        )))
        .await
        .map_err(|error| CandleError::Transport(error.to_string()))?;

    let deadline = tokio::time::Instant::now() + REPLY_TIMEOUT;
    loop {
        let frame = tokio::time::timeout_at(deadline, socket.next())
            .await
            .map_err(|_| CandleError::Timeout)?;
        let Some(frame) = frame else {
            return Err(CandleError::Transport("socket closed".to_owned()));
        };
        match frame.map_err(|error| CandleError::Transport(error.to_string()))? {
            Message::Text(text) => match parse_candle_reply(text.as_str())? {
                // The socket carries one request at a time, so a reply for a
                // different id is a venue bug rather than a race — ignored
                // rather than mistaken for this page's answer.
                CandleReply::Snapshot {
                    id: replied,
                    candles,
                } if replied == id => {
                    return Ok(candles);
                }
                CandleReply::Snapshot { id: replied, .. } => {
                    debug!(target: "quantick::feed", coin, expected = id, replied, "ignoring a reply for another request");
                }
                CandleReply::Failed { message } => return Err(CandleError::Protocol(message)),
                CandleReply::Other => {}
            },
            Message::Ping(payload) => {
                socket
                    .send(Message::Pong(payload))
                    .await
                    .map_err(|error| CandleError::Transport(error.to_string()))?;
            }
            Message::Close(_) => {
                return Err(CandleError::Transport("server closed".to_owned()));
            }
            Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
        }
    }
}

#[cfg(test)]
#[path = "candles_tests.rs"]
mod candles_tests;
