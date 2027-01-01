//! Pure Hyperliquid trade decoding and mapping.
//!
//! The API reports the aggressor side directly: `B` is a taker buy and `A` is
//! a taker sell. Prices and sizes remain strings until this layer parses them
//! into exact decimals. No wall clock or network is consulted here.

use std::collections::{BTreeMap, VecDeque};
use std::str::FromStr as _;

use quantick_plugin_protocol::{Decimal, PluginTradeSide, PluginTradeWire};
use serde::Deserialize;

/// Number of venue identities retained to suppress REST/WebSocket and
/// reconnect-snapshot overlap. At busy BTC rates this covers far more than the
/// short recovery window sent by the venue while keeping memory bounded.
pub const DEFAULT_SEEN_TRADE_CAPACITY: usize = 65_536;

/// One public Hyperliquid trade as delivered by REST or WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RawTrade {
    /// Perpetual coin name, for example `BTC`.
    pub coin: String,
    /// Aggressor side: `B` (buy) or `A` (sell).
    pub side: String,
    /// Execution price.
    #[serde(rename = "px")]
    pub price: String,
    /// Executed base-asset quantity.
    #[serde(rename = "sz")]
    pub size: String,
    /// Block time in epoch milliseconds.
    #[serde(rename = "time")]
    pub timestamp_ms: i64,
    /// 50-bit hash of buyer and seller order ids.
    pub tid: u64,
}

impl RawTrade {
    fn key(&self) -> TradeKey {
        TradeKey {
            timestamp_ms: self.timestamp_ms,
            tid: self.tid,
        }
    }
}

/// A stretch of market time where trades may be missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub from_ms: i64,
    pub to_ms: i64,
}

/// Result of mapping one batch.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MappedBatch {
    /// Valid, new trades in chronological order.
    pub trades: Vec<PluginTradeWire>,
    /// Already-seen venue identities suppressed.
    pub duplicates: usize,
    /// Previously unseen trades older than the published timeline suppressed.
    pub stale: usize,
    /// Malformed records rejected individually.
    pub errors: Vec<TradeMapError>,
    /// Where trades may be missing, each from the trade published before to
    /// the one of `trades` after: a new connection did not reach back to a
    /// trade already held, or a row could not be read. How many is unknown,
    /// since the venue numbers no sequence.
    pub losses: Vec<Gap>,
    /// A connection's first batch: the venue's recent trades, made before it.
    pub recovery: bool,
}

/// A trade record that cannot honestly become a print.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TradeMapError {
    /// The payload belongs to a different subscription.
    #[error("trade {tid}: expected coin {expected}, got {got}")]
    Symbol {
        /// Configured coin.
        expected: String,
        /// Coin carried by the payload.
        got: String,
        /// Venue trade id.
        tid: u64,
    },
    /// Side was neither `B` nor `A`.
    #[error("trade {tid}: invalid side {value:?}")]
    Side {
        /// Venue trade id.
        tid: u64,
        /// Invalid token.
        value: String,
    },
    /// Price was not a positive decimal.
    #[error("trade {tid}: invalid price {value:?}")]
    Price {
        /// Venue trade id.
        tid: u64,
        /// Invalid token.
        value: String,
    },
    /// Size was not a positive decimal.
    #[error("trade {tid}: invalid size {value:?}")]
    Size {
        /// Venue trade id.
        tid: u64,
        /// Invalid token.
        value: String,
    },
    /// Epoch time was negative.
    #[error("trade {tid}: invalid timestamp {value}")]
    Timestamp {
        /// Venue trade id.
        tid: u64,
        /// Invalid time.
        value: i64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TradeKey {
    timestamp_ms: i64,
    tid: u64,
}

/// Stateful venue-id deduplication. quantick numbers the prints itself.
#[derive(Debug, Clone)]
pub struct TradeMapper {
    symbol: String,
    published: u64,
    last_timestamp_ms: Option<i64>,
    /// This connection has not yet shown whether it continues the last one.
    resuming: bool,
    /// The next batch is the first one of its connection.
    recovery_due: bool,
    /// Trades may be missing since this time; told with the next one published.
    loss_since_ms: Option<i64>,
    seen_capacity: usize,
    /// Rows already handled, and whether each was published.
    seen: BTreeMap<TradeKey, bool>,
    seen_order: VecDeque<TradeKey>,
}

impl TradeMapper {
    /// Mapper for one perpetual coin with the bounded default dedupe window.
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        Self::with_seen_capacity(symbol, DEFAULT_SEEN_TRADE_CAPACITY)
    }

    /// Mapper with an explicit dedupe capacity, primarily for focused tests.
    #[must_use]
    pub fn with_seen_capacity(symbol: impl Into<String>, seen_capacity: usize) -> Self {
        Self {
            symbol: crate::coin(&symbol.into()),
            published: 0,
            last_timestamp_ms: None,
            resuming: false,
            recovery_due: false,
            loss_since_ms: None,
            seen_capacity: seen_capacity.max(1),
            seen: BTreeMap::new(),
            seen_order: VecDeque::new(),
        }
    }

    /// A new connection starts. The venue opens it with its most recent trades,
    /// so a trade already held among them proves nothing was lost between.
    pub fn resume(&mut self) {
        self.resuming = self.last_timestamp_ms.is_some();
        self.recovery_due = true;
    }

    /// Map a REST page or WebSocket batch in deterministic chronological order.
    ///
    /// Bad rows are returned in [`MappedBatch::errors`] while valid neighboring
    /// rows remain usable. The caller must log the ledger; silently treating a
    /// partially malformed feed as complete would violate data honesty.
    pub fn map_batch(&mut self, mut raw: Vec<RawTrade>) -> MappedBatch {
        raw.sort_by_key(|trade| trade.key());
        // Published rows only: a dropped one proves no continuity.
        if self.resuming && raw.iter().any(|trade| self.published(trade.key())) {
            self.resuming = false;
        }
        let mut mapped = MappedBatch {
            trades: Vec::with_capacity(raw.len()),
            recovery: std::mem::take(&mut self.recovery_due),
            ..MappedBatch::default()
        };

        for raw_trade in raw {
            let (price, quantity, side) = match self.validate(&raw_trade) {
                Ok(fields) => fields,
                Err(error) => {
                    self.note_unreadable(&raw_trade, &error);
                    mapped.errors.push(error);
                    continue;
                }
            };
            let key = raw_trade.key();
            if self.published(key) {
                mapped.duplicates += 1;
                continue;
            }
            if self
                .last_timestamp_ms
                .is_some_and(|last| raw_trade.timestamp_ms < last)
            {
                mapped.stale += 1;
                continue;
            }
            if std::mem::take(&mut self.resuming) {
                self.loss_since_ms = self.loss_since_ms.or(self.last_timestamp_ms);
            }
            if let Some(from_ms) = self.loss_since_ms.take() {
                let to_ms = raw_trade.timestamp_ms;
                mapped.losses.push(Gap { from_ms, to_ms });
            }
            self.remember(key, true);

            self.published = self.published.saturating_add(1);
            self.last_timestamp_ms = Some(raw_trade.timestamp_ms);
            mapped.trades.push(PluginTradeWire {
                timestamp_ms: raw_trade.timestamp_ms,
                price,
                quantity,
                side,
                trade_id: Some(raw_trade.tid.to_string()),
                deal_count: None,
            });
        }
        mapped
    }

    /// An unreadable row is a trade the tape lacks, unless it is another
    /// coin's, was handled before, or is older than the tape and so would be
    /// left out anyway. Before the first trade there is no tape to mark.
    fn note_unreadable(&mut self, raw: &RawTrade, error: &TradeMapError) {
        let Some(last_ms) = self.last_timestamp_ms else {
            return;
        };
        let stale = (0..last_ms).contains(&raw.timestamp_ms);
        let foreign = matches!(error, TradeMapError::Symbol { .. });
        if foreign || stale || self.seen.contains_key(&raw.key()) {
            return;
        }
        self.remember(raw.key(), false);
        self.loss_since_ms.get_or_insert(last_ms);
    }

    fn published(&self, key: TradeKey) -> bool {
        self.seen.get(&key) == Some(&true)
    }

    /// Last timestamp published to quantick.
    #[must_use]
    pub fn last_timestamp_ms(&self) -> Option<i64> {
        self.last_timestamp_ms
    }

    /// Number of prints published since this mapper was created.
    #[must_use]
    pub fn published_count(&self) -> u64 {
        self.published
    }

    fn validate(
        &self,
        raw: &RawTrade,
    ) -> Result<(Decimal, Decimal, PluginTradeSide), TradeMapError> {
        if !raw.coin.eq_ignore_ascii_case(&self.symbol) {
            return Err(TradeMapError::Symbol {
                expected: self.symbol.clone(),
                got: raw.coin.clone(),
                tid: raw.tid,
            });
        }
        if raw.timestamp_ms < 0 {
            return Err(TradeMapError::Timestamp {
                tid: raw.tid,
                value: raw.timestamp_ms,
            });
        }
        let side = match raw.side.as_str() {
            "B" => PluginTradeSide::Buy,
            "A" => PluginTradeSide::Sell,
            value => {
                return Err(TradeMapError::Side {
                    tid: raw.tid,
                    value: value.to_owned(),
                });
            }
        };
        let price = Decimal::from_str(&raw.price).map_err(|_| TradeMapError::Price {
            tid: raw.tid,
            value: raw.price.clone(),
        })?;
        if price <= Decimal::ZERO {
            return Err(TradeMapError::Price {
                tid: raw.tid,
                value: raw.price.clone(),
            });
        }
        let quantity = Decimal::from_str(&raw.size).map_err(|_| TradeMapError::Size {
            tid: raw.tid,
            value: raw.size.clone(),
        })?;
        if quantity <= Decimal::ZERO {
            return Err(TradeMapError::Size {
                tid: raw.tid,
                value: raw.size.clone(),
            });
        }
        Ok((price, quantity, side))
    }

    fn remember(&mut self, key: TradeKey, published: bool) {
        self.seen.insert(key, published);
        self.seen_order.push_back(key);
        while self.seen_order.len() > self.seen_capacity {
            if let Some(expired) = self.seen_order.pop_front() {
                self.seen.remove(&expired);
            }
        }
    }
}

/// A decoded frame on the trade subscription socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeMessage {
    /// Subscription acknowledgement.
    Subscribed,
    /// Application-level heartbeat response.
    Pong,
    /// One chronological unit of venue trade data (the mapper sorts it).
    Trades(Vec<RawTrade>),
    /// A valid envelope for a channel this socket did not request.
    Other { channel: String },
}

#[derive(Deserialize)]
struct Envelope {
    channel: String,
    #[serde(default)]
    data: serde_json::Value,
}

/// Decode a WebSocket envelope for the trades connection.
///
/// # Errors
///
/// Returns a serde error when the envelope or `trades` payload is malformed.
pub fn parse_trade_message(json: &str) -> Result<TradeMessage, serde_json::Error> {
    let envelope: Envelope = serde_json::from_str(json)?;
    match envelope.channel.as_str() {
        "subscriptionResponse" => Ok(TradeMessage::Subscribed),
        "pong" => Ok(TradeMessage::Pong),
        "trades" => serde_json::from_value(envelope.data).map(TradeMessage::Trades),
        _ => Ok(TradeMessage::Other {
            channel: envelope.channel,
        }),
    }
}

/// Decode the `recentTrades` info response.
///
/// # Errors
///
/// Returns the underlying serde error for a malformed response.
pub fn parse_rest_trades(json: &str) -> Result<Vec<RawTrade>, serde_json::Error> {
    serde_json::from_str(json)
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod wire_tests;
