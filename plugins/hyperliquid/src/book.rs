//! The venue's `l2Book` images, checked and turned into the protocol's
//! snapshot and deltas: only levels that changed go out after the first image.
//! The venue sends at most 20 levels a side, so the book is a sliding window.

use std::collections::BTreeMap;
use std::str::FromStr as _;

use quantick_plugin_protocol::{Decimal, PluginBookLevelWire};
use serde::Deserialize;

/// Public API coverage documented by Hyperliquid.
pub const HYPERLIQUID_LEVELS_PER_SIDE: usize = 20;

/// One resting level in a complete Hyperliquid book image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RawLevel {
    /// Price.
    #[serde(rename = "px")]
    pub price: String,
    /// Aggregate size resting at that price.
    #[serde(rename = "sz")]
    pub size: String,
    /// Number of orders represented by the level.
    pub n: u64,
}

/// Complete top-of-book image: `[bids, asks]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BookImage {
    /// Perpetual coin name.
    pub coin: String,
    /// Venue event time in epoch milliseconds.
    pub time: i64,
    /// At most 20 levels on each side.
    pub levels: [Vec<RawLevel>; 2],
}

/// A decoded frame on an L2 subscription socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookMessage {
    /// Subscription acknowledgement.
    Subscribed,
    /// Application-level heartbeat response.
    Pong,
    /// Complete authoritative visible book image.
    Book(BookImage),
    /// Valid envelope from an unrequested channel.
    Other { channel: String },
}

#[derive(Deserialize)]
struct Envelope {
    channel: String,
    #[serde(default)]
    data: serde_json::Value,
}

/// Decode one L2 WebSocket envelope.
///
/// # Errors
///
/// Returns a serde error if the envelope or `l2Book` image is malformed.
pub fn parse_book_message(json: &str) -> Result<BookMessage, serde_json::Error> {
    let envelope: Envelope = serde_json::from_str(json)?;
    match envelope.channel.as_str() {
        "subscriptionResponse" => Ok(BookMessage::Subscribed),
        "pong" => Ok(BookMessage::Pong),
        "l2Book" => serde_json::from_value(envelope.data).map(BookMessage::Book),
        _ => Ok(BookMessage::Other {
            channel: envelope.channel,
        }),
    }
}

/// Honest ledger for one capture task.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BookStats {
    /// Complete images received.
    pub images: u64,
    /// First accepted images of generations.
    pub snapshots: u64,
    /// Changed images published as deltas.
    pub deltas: u64,
    /// Images identical to the previous accepted one.
    pub unchanged: u64,
    /// Crossed/locked images rejected whole.
    pub crossed: u64,
    /// Images rejected due to symbol, time, price, or size.
    pub malformed: u64,
    /// Images rejected because venue time moved behind the last published event.
    pub timestamp_regressions: u64,
}

/// A complete image that cannot be published honestly.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BookMapError {
    /// Image belongs to another coin.
    #[error("expected {expected} book, got {got}")]
    Symbol { expected: String, got: String },
    /// Epoch timestamp is negative.
    #[error("invalid book timestamp {0}")]
    Timestamp(i64),
    /// Venue time moved behind the last event published by this capture task.
    #[error("book timestamp regressed to {got_ms} after {last_published_ms}")]
    TimestampRegression {
        /// Last factual timestamp published by the mapper.
        last_published_ms: i64,
        /// Regressive timestamp supplied by the venue.
        got_ms: i64,
    },
    /// Level price is not positive decimal data.
    #[error("invalid {side} price {value:?}")]
    Price {
        /// `bid` or `ask`.
        side: &'static str,
        /// Invalid token.
        value: String,
    },
    /// Level size is not positive decimal data.
    #[error("invalid {side} size {value:?}")]
    Size {
        /// `bid` or `ask`.
        side: &'static str,
        /// Invalid token.
        value: String,
    },
    /// Image exceeded the documented public-book coverage.
    #[error("{side} image has {got} levels; maximum is {max}")]
    LevelCount {
        /// `bid` or `ask`.
        side: &'static str,
        /// Levels carried by the image.
        got: usize,
        /// Maximum levels Hyperliquid documents per side.
        max: usize,
    },
}

/// What one accepted image says to quantick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookFrame {
    /// The first image of a connection: the whole window.
    Snapshot {
        time_ms: i64,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    /// The levels that changed; a zero quantity removes one.
    Delta {
        time_ms: i64,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
}

type Side = BTreeMap<Decimal, Decimal>;

/// Stateful full-image differ for one coin.
#[derive(Debug)]
pub struct BookMapper {
    symbol: String,
    /// The last image accepted on this connection.
    held: Option<(Side, Side)>,
    last_event_ms: Option<i64>,
    /// Mapping and rejection counters.
    pub stats: BookStats,
}

impl BookMapper {
    /// A mapper whose next valid image is a snapshot.
    #[must_use]
    pub fn new(symbol: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into().to_uppercase(),
            held: None,
            last_event_ms: None,
            stats: BookStats::default(),
        }
    }

    /// A new connection: its first image is a snapshot again. Venue time still
    /// may not move behind what was already sent.
    pub fn restart(&mut self) {
        self.held = None;
    }

    /// Whether this connection has accepted its starting image.
    #[must_use]
    pub fn is_synchronized(&self) -> bool {
        self.held.is_some()
    }

    /// Observe one complete image. `None` means unchanged or crossed.
    ///
    /// # Errors
    ///
    /// Rejects the complete image if any field is malformed or its timestamp
    /// regresses. A partial book or invented replacement time is never
    /// substituted for an authoritative image.
    pub fn map(&mut self, image: &BookImage) -> Result<Option<BookFrame>, BookMapError> {
        self.stats.images = self.stats.images.saturating_add(1);
        let result = self.map_inner(image);
        if let Err(error) = &result {
            self.stats.malformed = self.stats.malformed.saturating_add(1);
            if matches!(error, BookMapError::TimestampRegression { .. }) {
                self.stats.timestamp_regressions =
                    self.stats.timestamp_regressions.saturating_add(1);
            }
        }
        result
    }

    fn map_inner(&mut self, image: &BookImage) -> Result<Option<BookFrame>, BookMapError> {
        if !image.coin.eq_ignore_ascii_case(&self.symbol) {
            return Err(BookMapError::Symbol {
                expected: self.symbol.clone(),
                got: image.coin.clone(),
            });
        }
        if image.time < 0 {
            return Err(BookMapError::Timestamp(image.time));
        }
        if let Some(last_published_ms) = self.last_event_ms
            && image.time < last_published_ms
        {
            return Err(BookMapError::TimestampRegression {
                last_published_ms,
                got_ms: image.time,
            });
        }
        validate_level_count(&image.levels[0], "bid")?;
        validate_level_count(&image.levels[1], "ask")?;
        let (mut bids, mut asks) = (Side::new(), Side::new());
        read_levels(&image.levels[0], "bid", &mut bids)?;
        read_levels(&image.levels[1], "ask", &mut asks)?;

        if let (Some((bid, _)), Some((ask, _))) = (bids.last_key_value(), asks.first_key_value())
            && bid >= ask
        {
            self.stats.crossed = self.stats.crossed.saturating_add(1);
            return Ok(None);
        }
        let time_ms = image.time;
        let frame = match &self.held {
            None => {
                self.stats.snapshots = self.stats.snapshots.saturating_add(1);
                BookFrame::Snapshot {
                    time_ms,
                    bids: levels(&bids),
                    asks: levels(&asks),
                }
            }
            Some((held_bids, held_asks)) => {
                let (bid_changes, ask_changes) =
                    (changes(held_bids, &bids), changes(held_asks, &asks));
                if bid_changes.is_empty() && ask_changes.is_empty() {
                    self.stats.unchanged = self.stats.unchanged.saturating_add(1);
                    return Ok(None);
                }
                self.stats.deltas = self.stats.deltas.saturating_add(1);
                BookFrame::Delta {
                    time_ms,
                    bids: bid_changes,
                    asks: ask_changes,
                }
            }
        };
        self.held = Some((bids, asks));
        self.last_event_ms = Some(time_ms);
        Ok(Some(frame))
    }
}

fn level(price: Decimal, quantity: Decimal) -> PluginBookLevelWire {
    PluginBookLevelWire { price, quantity }
}

fn levels(side: &Side) -> Vec<PluginBookLevelWire> {
    side.iter().map(|(&p, &q)| level(p, q)).collect()
}

/// Absolute updates carrying `next` from `held`, by ascending price.
fn changes(held: &Side, next: &Side) -> Vec<PluginBookLevelWire> {
    let gone = held.keys().filter(|&price| !next.contains_key(price));
    let mut updates: BTreeMap<Decimal, Decimal> =
        gone.map(|&price| (price, Decimal::ZERO)).collect();
    let changed = (next.iter()).filter(|&(price, quantity)| held.get(price) != Some(quantity));
    updates.extend(changed.map(|(&p, &q)| (p, q)));
    levels(&updates)
}

fn validate_level_count(raw: &[RawLevel], side: &'static str) -> Result<(), BookMapError> {
    if raw.len() > HYPERLIQUID_LEVELS_PER_SIDE {
        return Err(BookMapError::LevelCount {
            side,
            got: raw.len(),
            max: HYPERLIQUID_LEVELS_PER_SIDE,
        });
    }
    Ok(())
}

fn read_levels(
    raw: &[RawLevel],
    side: &'static str,
    target: &mut BTreeMap<Decimal, Decimal>,
) -> Result<(), BookMapError> {
    target.clear();
    for level in raw {
        let price = Decimal::from_str(&level.price).map_err(|_| BookMapError::Price {
            side,
            value: level.price.clone(),
        })?;
        if price <= Decimal::ZERO {
            return Err(BookMapError::Price {
                side,
                value: level.price.clone(),
            });
        }
        let size = Decimal::from_str(&level.size).map_err(|_| BookMapError::Size {
            side,
            value: level.size.clone(),
        })?;
        if size <= Decimal::ZERO {
            return Err(BookMapError::Size {
                side,
                value: level.size.clone(),
            });
        }
        // A venue may split one price across rows; the book holds one quantity.
        let held = target.entry(price).or_insert(Decimal::ZERO);
        *held = held.saturating_add(size);
    }
    Ok(())
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod book_tests;
