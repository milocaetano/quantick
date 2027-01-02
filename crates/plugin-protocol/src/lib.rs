//! The contract between Quantick and an out-of-process provider plugin (Protocol v1).
//!
//! Owns the `plugin.toml` manifest schema, the capability flags and both NDJSON
//! message enums documented in `docs/plugins/PROTOCOL.md` and `EXECUTION.md`;
//! [`execution`] holds the order types. The core and a plugin depend on this crate alone for the wire, so
//! it links no quantick crate. Headless: no async, no network, no clock.

use std::fmt;

/// The number type of the wire, so a plugin needs no second dependency for it.
pub use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

pub mod execution;
mod replay;
mod settings;

pub use execution::{
    AccountName, EntryGate, ExecutionQuote, FLATTEN_ID_PREFIX, FlattenCancels, MarginMode,
    OrderKind, OrderPlace, OrderReport, OrderRole, OrderSide, OrderStatus,
    PLUGIN_EXECUTION_VERSION_V1, PluginExecution, PositionReport, ProtectPlace, RefusalReason,
    StopStyle, TradeMode,
};
pub use replay::{PluginReplay, ReplayAnswer, ReplayAsk, ReplayChoice, ReplayDay};
pub use settings::{
    ChildSettings, MIN_SECRET_BYTES, Secret, SettingKind, SettingSpec, SettingValue, is_time,
};

/// A manifest, plugin id or order that breaks a rule of the protocol. Display is
/// the sentence a person reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolError(String);

impl ProtocolError {
    fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProtocolError {}

/// Supported `plugin.toml` manifest schema version.
pub const PLUGIN_MANIFEST_SCHEMA_V1: u32 = 1;

/// Supported Provider Plugin wire protocol version.
pub const PLUGIN_PROTOCOL_VERSION_V1: u32 = 1;

/// Broad capability domains a provider plugin can declare in `plugin.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCapabilityKind {
    /// Streams market data (trades, L2 depth, candles, references).
    MarketData,
    /// Routes orders and execution reports.
    Execution,
    /// A folder of scripts, run by quantick's script engine: no program.
    Scripts,
}

/// Timeliness mode reported by a plugin session or symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginDataMode {
    /// Live exchange feed.
    Realtime,
    /// Delayed feed (e.g. 15-minute exchange delay).
    Delay,
    /// End-of-day snapshot only.
    Eod,
    /// Timeliness not declared by the plugin.
    #[default]
    Unknown,
}

/// Aggressor side reported on a plugin trade print.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginTradeSide {
    /// Buyer-initiated print.
    Buy,
    /// Seller-initiated print.
    Sell,
    /// Aggressor side not reported by the venue.
    #[default]
    Unknown,
}

/// Transport or operator notice level emitted by a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginNoticeLevel {
    /// Live transport established.
    Connected,
    /// Background progress (connecting, authenticating, warming up).
    Working,
    /// Previously connected transport dropped and is retrying.
    Reconnecting,
    /// Operator action required.
    Attention,
    /// Clear any active notice card.
    Clear,
}

/// Wire representation of per-session or per-symbol feed capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginCapabilitiesWire {
    pub book_capture: bool,
    pub history_paging: bool,
    pub traded_volume: bool,
    pub deal_counter: bool,
    pub ohlcv_history: bool,
    pub ohlcv_aggressor_split: bool,
    pub native_candle_intervals: bool,
    pub order_routing: bool,
    /// The venue keeps no executions older than the chart holds: no more
    /// *load older*, and the chart says why.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub history_retention_reached: bool,
}

/// Static manifest loaded from a plugin's `plugin.toml` (schema v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub chip: char,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub capabilities: Vec<PluginCapabilityKind>,
    /// The program to start; none for a folder of scripts.
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub single_connection: bool,
    #[serde(default)]
    pub bridged: bool,
    #[serde(default)]
    pub default_symbols: Vec<String>,
    /// Families of dated contracts that are one market (`"WIN*"`), for every
    /// feed of this plugin that declares none. Empty, each symbol is its own.
    #[serde(default)]
    pub asset_families: Vec<String>,
    /// The files that draw this folder's panel in the drawer, joined in this
    /// order and run as one script. Only a folder of scripts has one.
    #[serde(default)]
    pub screen: Vec<String>,
    /// The screen's button on the drawer's strip, by name; else `chip` is.
    #[serde(default)]
    pub icon: String,
    /// The one line to try when the feed stops delivering: one sentence,
    /// capitalized, ending in a full stop.
    #[serde(default = "plugin_recovery_hint")]
    pub recovery_hint: String,
    /// The shipped bubble look its markets open on; none, the presets file's.
    #[serde(default)]
    pub opening_look: Option<String>,
    /// Prints one page of a long history reach asks for; none, the
    /// configured page.
    #[serde(default)]
    pub history_page_size: Option<usize>,
    /// Accepted from plugin manifests; the host reads no deal counter.
    #[serde(default = "yes")]
    pub may_count_deals: bool,
    /// What the feed can do before `hello` says otherwise; transport is implied.
    #[serde(default)]
    pub starting_capabilities: PluginCapabilitiesWire,
    /// The feeds it offers; none listed, one with the plugin's id and
    /// `default_symbols`. It answers for each id listed here as for its own.
    #[serde(default)]
    pub feeds: Vec<PluginFeed>,
    /// What its user sets, one entry a setting.
    #[serde(default)]
    pub settings: Vec<SettingSpec>,
    /// How it downloads days to replay; absent, it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<PluginReplay>,
}

/// One feed a plugin offers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginFeed {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub symbols: Vec<String>,
    /// The tag of its chart tabs; none, the manifest's `short_name`.
    #[serde(default)]
    pub short_name: Option<String>,
    /// The ending every symbol of this feed carries (`".p"`), and no symbol of
    /// the plugin's other feeds may.
    #[serde(default)]
    pub symbol_suffix: Option<String>,
}

/// [`PluginManifest::recovery_hint`] of a manifest that gives none.
pub const PLUGIN_RECOVERY_HINT: &str =
    "Check that the provider plugin is installed and configured, then reconnect.";

fn plugin_recovery_hint() -> String {
    PLUGIN_RECOVERY_HINT.to_owned()
}

fn yes() -> bool {
    true
}

/// Validate a plugin identifier: non-empty lowercase kebab-case (`a-z`, `0-9`,
/// `-`), starting and ending with an ASCII alphanumeric character, with no
/// consecutive hyphens.
///
/// # Errors
///
/// Returns a human-readable error explaining why `id` is invalid.
pub fn validate_plugin_id(id: &str) -> Result<(), ProtocolError> {
    if id.is_empty() {
        return Err(ProtocolError::new("plugin id must not be empty"));
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(ProtocolError::new(format!(
            "plugin id '{id}' must start with a lowercase ASCII letter or digit"
        )));
    }
    let last = bytes[bytes.len() - 1];
    if !last.is_ascii_lowercase() && !last.is_ascii_digit() {
        return Err(ProtocolError::new(format!(
            "plugin id '{id}' must end with a lowercase ASCII letter or digit"
        )));
    }
    let mut prev_hyphen = false;
    for &b in bytes {
        if b == b'-' {
            if prev_hyphen {
                return Err(ProtocolError::new(format!(
                    "plugin id '{id}' must not contain consecutive hyphens"
                )));
            }
            prev_hyphen = true;
        } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
            prev_hyphen = false;
        } else {
            return Err(ProtocolError::new(format!(
                "plugin id '{id}' must be lowercase kebab-case (a-z, 0-9, '-')"
            )));
        }
    }
    Ok(())
}

impl PluginManifest {
    /// Whether the folder holds scripts and no program.
    #[must_use]
    pub fn is_scripts(&self) -> bool {
        self.capabilities.contains(&PluginCapabilityKind::Scripts)
    }

    /// The feeds it offers: [`Self::feeds`], else the one it is itself.
    #[must_use]
    pub fn offered_feeds(&self) -> Vec<PluginFeed> {
        if !self.feeds.is_empty() {
            return self.feeds.clone();
        }
        vec![PluginFeed {
            id: self.id.clone(),
            name: self.name.clone(),
            symbols: self.default_symbols.clone(),
            ..PluginFeed::default()
        }]
    }

    /// Whether it answers for the provider `id`: its own, or a listed feed's.
    #[must_use]
    pub fn answers(&self, id: &str) -> bool {
        self.id == id || self.feeds.iter().any(|feed| feed.id == id)
    }

    /// What the feed `id` takes, when it would not take `symbol`.
    #[must_use]
    pub fn refused_symbol(&self, id: &str, symbol: &str) -> Option<String> {
        let own = self.feeds.iter().find(|feed| feed.id == id);
        if let Some(suffix) = own.and_then(|feed| feed.symbol_suffix.as_deref()) {
            let plain = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit();
            let stem = symbol.strip_suffix(suffix);
            let fits = stem.is_some_and(|stem| !stem.is_empty() && stem.bytes().all(plain));
            let takes = || format!("symbols of upper-case letters and digits ending in '{suffix}'");
            return (!fits).then(takes);
        }
        let lower = symbol.to_ascii_lowercase();
        let mut siblings = self.feeds.iter().filter_map(|f| f.symbol_suffix.as_deref());
        siblings
            .find(|suffix| lower.ends_with(&suffix.to_ascii_lowercase()))
            .map(|suffix| {
                format!("symbols without '{suffix}', which another feed of the same venue takes")
            })
    }

    /// Validate all manifest invariants before registering or launching a plugin.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message describing the first violation found.
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.schema != PLUGIN_MANIFEST_SCHEMA_V1 {
            return Err(ProtocolError::new(format!(
                "unsupported plugin manifest schema {} (expected {PLUGIN_MANIFEST_SCHEMA_V1})",
                self.schema
            )));
        }
        validate_plugin_id(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' has an empty name",
                self.id
            )));
        }
        if self.short_name.trim().is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' has an empty short_name",
                self.id
            )));
        }
        if self.chip.is_whitespace() || self.chip.is_control() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' has an invalid chip character",
                self.id
            )));
        }
        if self.version.trim().is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' has an empty version",
                self.id
            )));
        }
        if self.capabilities.is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' must declare at least one capability",
                self.id
            )));
        }
        if self.is_scripts() {
            if self.capabilities.len() > 1 || !self.command.is_empty() {
                return Err(ProtocolError::new(format!(
                    "plugin '{}' is a folder of scripts: it takes no other capability and no command",
                    self.id
                )));
            }
        } else if self.command.is_empty() || self.command[0].trim().is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}' must declare a non-empty command",
                self.id
            )));
        }
        let plain = |file: &String| file.ends_with(".js") && !file.contains(['/', '\\', ':']);
        if !(self.screen.is_empty() || self.is_scripts()) || !self.screen.iter().all(plain) {
            return Err(ProtocolError::new(format!(
                "plugin '{}': `screen` names .js files of a folder of scripts",
                self.id
            )));
        }
        for feed in &self.feeds {
            validate_plugin_id(&feed.id)?;
            if feed.name.trim().is_empty() {
                return Err(ProtocolError::new(format!(
                    "plugin '{}' lists a feed with an empty name",
                    self.id
                )));
            }
            let padded = |text: &String| text.is_empty() || text.trim() != text;
            if feed
                .short_name
                .iter()
                .chain(&feed.symbol_suffix)
                .any(padded)
            {
                return Err(ProtocolError::new(format!(
                    "plugin '{}': feed '{}' has an empty or padded short_name or symbol_suffix",
                    self.id, feed.id
                )));
            }
            for symbol in &feed.symbols {
                if let Some(takes) = self.refused_symbol(&feed.id, symbol) {
                    return Err(ProtocolError::new(format!(
                        "plugin '{}': feed '{}' takes {takes}, not '{symbol}'",
                        self.id, feed.id
                    )));
                }
            }
        }
        let offered = self.feeds.iter().flat_map(|feed| &feed.symbols);
        for (what, names) in [
            ("default symbol", self.default_symbols.iter().collect()),
            ("feed symbol", offered.collect::<Vec<_>>()),
            ("asset family", self.asset_families.iter().collect()),
        ] {
            for name in names {
                if name.trim().is_empty() {
                    return Err(ProtocolError::new(format!(
                        "plugin '{}' lists an empty {what}",
                        self.id
                    )));
                }
                if name.trim() != name {
                    return Err(ProtocolError::new(format!(
                        "plugin '{}' lists {what} '{name}' with surrounding whitespace",
                        self.id
                    )));
                }
            }
        }
        if self.is_scripts() && !self.settings.is_empty() {
            return Err(ProtocolError::new(format!(
                "plugin '{}': only a program takes `settings`",
                self.id
            )));
        }
        if let Some(replay) = &self.replay {
            let program = replay.command.first();
            if self.is_scripts() || program.is_none_or(|program| program.trim().is_empty()) {
                return Err(ProtocolError::new(format!(
                    "plugin '{}': `[replay]` takes a non-empty command and no scripts",
                    self.id
                )));
            }
        }
        settings::validate(&self.id, &self.settings)
    }
}

/// Wire trade print delivered by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTradeWire {
    pub timestamp_ms: i64,
    pub price: Decimal,
    pub quantity: Decimal,
    #[serde(default)]
    pub side: PluginTradeSide,
    #[serde(default)]
    pub trade_id: Option<String>,
    /// Exchange deals folded into this print; the host counts deals from it, so a plugin sends
    /// either this or `deal_counter` messages for a symbol, never both.
    #[serde(default)]
    pub deal_count: Option<u64>,
}

/// Wire order-book price level (`quantity == 0` removes a level in a delta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginBookLevelWire {
    pub price: Decimal,
    pub quantity: Decimal,
}

/// How much of the book a `book_snapshot` covers, when not all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginBookCoverage {
    /// At most this many levels a side.
    Limited(u32),
    /// A ladder of at most this many levels a side that slides with the price:
    /// a level leaving its far end was not reported gone.
    Window(u32),
}

/// Wire venue-native candle delivered in `ohlcv_history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCandleWire {
    pub open_time_ms: i64,
    pub close_time_ms: i64,
    pub open: Decimal,
    pub high: Decimal,
    pub low: Decimal,
    pub close: Decimal,
    pub volume: Decimal,
    #[serde(default)]
    pub buy_volume: Option<Decimal>,
    #[serde(default)]
    pub sell_volume: Option<Decimal>,
    #[serde(default)]
    pub trade_count: Option<u64>,
}

/// Wire symbol descriptor returned in `symbols_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSymbolInfoWire {
    pub symbol: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub tick_size: Option<Decimal>,
}

/// Messages sent from the Quantick host to the provider plugin (NDJSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostToPluginMsg {
    Ping {
        seq: u64,
    },
    SubscribeTape {
        symbol: String,
        #[serde(default)]
        backfill_count: Option<usize>,
    },
    UnsubscribeTape {
        symbol: String,
    },
    SubscribeBook {
        symbol: String,
        #[serde(default)]
        depth: Option<u32>,
    },
    UnsubscribeBook {
        symbol: String,
    },
    FetchOhlcv {
        request_id: u64,
        symbol: String,
        interval_ms: i64,
        span_ms: i64,
        #[serde(default)]
        before_ms: Option<i64>,
    },
    LoadOlder {
        request_id: u64,
        symbol: String,
        before_ms: i64,
        count: usize,
    },
    ListSymbols {
        request_id: u64,
        #[serde(default)]
        query: Option<String>,
    },
    Shutdown,
    ExecWatch {
        symbol: String,
    },
    OrderPlace(OrderPlace),
    ProtectPlace(ProtectPlace),
    /// Changes prices only; a new size is a cancel, its confirmation, then a new order.
    OrderAmend {
        account: AccountName,
        request: u64,
        id: String,
        #[serde(
            default,
            with = "execution::exact::option",
            skip_serializing_if = "Option::is_none"
        )]
        price: Option<Decimal>,
        #[serde(
            default,
            with = "execution::exact::option",
            skip_serializing_if = "Option::is_none"
        )]
        stop_price: Option<Decimal>,
        #[serde(
            default,
            with = "execution::exact::option",
            skip_serializing_if = "Option::is_none"
        )]
        stop_limit: Option<Decimal>,
    },
    OrderCancel {
        account: AccountName,
        request: u64,
        id: String,
    },
    /// Closes the account's whole net position on `symbol`.
    Flatten {
        account: AccountName,
        request: u64,
        symbol: String,
    },
    ExecSnapshotRequest {
        request: u64,
        symbol: String,
    },
}

impl HostToPluginMsg {
    /// The account a message is meant for: `None` if it can send nothing to the broker.
    #[must_use]
    pub fn account(&self) -> Option<&AccountName> {
        match self {
            Self::OrderPlace(order) => Some(&order.account),
            Self::ProtectPlace(set) => Some(&set.account),
            Self::OrderAmend { account, .. }
            | Self::OrderCancel { account, .. }
            | Self::Flatten { account, .. } => Some(account),
            Self::Ping { .. }
            | Self::SubscribeTape { .. }
            | Self::UnsubscribeTape { .. }
            | Self::SubscribeBook { .. }
            | Self::UnsubscribeBook { .. }
            | Self::FetchOhlcv { .. }
            | Self::LoadOlder { .. }
            | Self::ListSymbols { .. }
            | Self::Shutdown
            | Self::ExecWatch { .. }
            | Self::ExecSnapshotRequest { .. } => None,
        }
    }

    /// Check an execution message against its rules at a plugin that declared
    /// `execution`. Every other message passes.
    ///
    /// # Errors
    ///
    /// Returns the first rule the message breaks.
    pub fn validate(&self, execution: &PluginExecution) -> Result<(), ProtocolError> {
        match self {
            Self::OrderPlace(order) => order.validate(execution),
            Self::ProtectPlace(set) => set.validate(execution),
            Self::OrderAmend {
                id,
                price: None,
                stop_price: None,
                stop_limit: None,
                ..
            } => Err(ProtocolError::new(format!(
                "order_amend '{id}' carries no price"
            ))),
            Self::OrderAmend {
                account,
                id,
                price,
                stop_price,
                stop_limit,
                ..
            } => {
                account.validate()?;
                execution::validate_id(id)?;
                if stop_limit.is_some() && execution.stops == StopStyle::Market {
                    return Err(ProtocolError::new(format!(
                        "order_amend '{id}' carries a stop_limit the plugin's stops do not have"
                    )));
                }
                execution::validate_prices(id, &[*price, *stop_price, *stop_limit])
            }
            Self::OrderCancel { account, id, .. } => {
                account.validate()?;
                execution::validate_id(id)
            }
            Self::Flatten {
                account, symbol, ..
            } => {
                account.validate()?;
                execution::validate_symbol(symbol)
            }
            Self::ExecWatch { symbol } | Self::ExecSnapshotRequest { symbol, .. } => {
                execution::validate_symbol(symbol)
            }
            _ => Ok(()),
        }
    }
}

/// Messages sent from the provider plugin to the Quantick host (NDJSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PluginToHostMsg {
    Hello {
        protocol: u32,
        plugin_id: String,
        version: String,
        secret: String,
        #[serde(default)]
        data_mode: PluginDataMode,
        #[serde(default)]
        capabilities: PluginCapabilitiesWire,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        execution: Option<PluginExecution>,
    },
    Pong {
        seq: u64,
    },
    Notice {
        level: PluginNoticeLevel,
        #[serde(default)]
        symbol: Option<String>,
        #[serde(default)]
        headline: Option<String>,
        #[serde(default)]
        next_step: Option<String>,
        #[serde(default)]
        unlisted: Option<String>,
    },
    SymbolCapabilities {
        symbol: String,
        #[serde(default)]
        data_mode: PluginDataMode,
        capabilities: PluginCapabilitiesWire,
    },
    TapeBackfill {
        symbol: String,
        trades: Vec<PluginTradeWire>,
        #[serde(default)]
        complete: bool,
    },
    /// Market time inside the backfill no recording covers (the plugin was not running and
    /// the venue's snapshot did not reach back that far). Sent after the backfill it qualifies.
    TapeGap {
        symbol: String,
        from_ms: i64,
        to_ms: i64,
        /// Source messages known to be missing; absent, the loss is unknown.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        missing_messages: Option<u64>,
        /// A repeated or backwards source id, not a stretch: the times are not
        /// read.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        non_monotonic: bool,
    },
    Trade {
        symbol: String,
        trade: PluginTradeWire,
    },
    TradesBatch {
        symbol: String,
        trades: Vec<PluginTradeWire>,
    },
    /// Prints made while the plugin was not hearing the venue, recovered after: oldest
    /// first, newer than every print sent, older than every print still to come. History:
    /// they build bars and never fill an order, fire a strategy or ring an alarm.
    RecoveredTrades {
        symbol: String,
        trades: Vec<PluginTradeWire>,
    },
    BookSnapshot {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        sequence: Option<u64>,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
        /// Absent, the whole book.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        coverage: Option<PluginBookCoverage>,
    },
    BookDelta {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        sequence: Option<u64>,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    /// The venue's book is lost: what the chart shows is not live until the
    /// next `book_snapshot`.
    BookDown {
        symbol: String,
        /// The venue still answers and the book is being rebuilt; else the
        /// connection is gone.
        #[serde(default)]
        resyncing: bool,
    },
    OhlcvHistory {
        request_id: u64,
        symbol: String,
        interval_ms: i64,
        candles: Vec<PluginCandleWire>,
        #[serde(default)]
        is_last: bool,
        /// On the last frame: part of the asked span could not be read.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        incomplete: bool,
    },
    HistoryPrepended {
        request_id: u64,
        symbol: String,
        trades: Vec<PluginTradeWire>,
        #[serde(default)]
        exhausted: bool,
        /// The page was cut by the venue's trade id: its prints stamped
        /// `before_ms` are not among those the chart holds.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_trade_id: bool,
    },
    QuoteReference {
        symbol: String,
        #[serde(default)]
        timestamp_ms: i64,
        #[serde(default)]
        prev_close: Option<Decimal>,
        #[serde(default)]
        open: Option<Decimal>,
        #[serde(default)]
        high: Option<Decimal>,
        #[serde(default)]
        low: Option<Decimal>,
        #[serde(default)]
        last: Option<Decimal>,
        #[serde(default)]
        tick_size: Option<Decimal>,
        #[serde(default)]
        data_mode: PluginDataMode,
        /// The open of the UTC day holding `timestamp_ms`, for a venue that
        /// measures its day from it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_open: Option<Decimal>,
        /// The first millisecond `prev_close` holds for, and the first it no
        /// longer does, for a broker whose trading day is not the UTC day.
        /// Each absent end is that of the UTC day holding `timestamp_ms`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        valid_from_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        valid_until_ms: Option<i64>,
    },
    DealCounter {
        symbol: String,
        timestamp_ms: i64,
        deals: u64,
    },
    SymbolsList {
        request_id: u64,
        symbols: Vec<PluginSymbolInfoWire>,
        /// Why the venue's list could not be read, in the trader's words.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    ExecAccount {
        login: u64,
        server: String,
        company: String,
        trade_mode: TradeMode,
        margin_mode: MarginMode,
        #[serde(
            default,
            with = "execution::exact::option",
            skip_serializing_if = "Option::is_none"
        )]
        balance: Option<Decimal>,
        currency: String,
    },
    ExecLink {
        up: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sentence: Option<String>,
    },
    ExecStatus {
        entries: EntryGate,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sentence: Option<String>,
    },
    OrderReport(OrderReport),
    PositionReport(PositionReport),
    RequestResult {
        request: u64,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<RefusalReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Answers `flatten`. It never says that the position is flat.
    FlattenResult {
        request: u64,
        /// `false` when part of the position may have got no close.
        sent: bool,
        /// Every order of the symbol still working or unknown. With
        /// [`RefusalReason::AccountMismatch`] also those this flatten cancelled.
        orders: Vec<OrderReport>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<RefusalReason>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    ExecSnapshot {
        request: u64,
        symbol: String,
        orders: Vec<OrderReport>,
        position: PositionReport,
        /// `false` when an order or the position may be missing.
        complete: bool,
    },
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod lib_tests;
