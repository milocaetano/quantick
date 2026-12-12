//! Headless contract for out-of-process Quantick provider plugins (Protocol v1).
//!
//! Defines the `plugin.toml` manifest schema, capability wire flags, and the
//! bidirectional NDJSON message vocabulary documented in
//! `docs/plugins/PROTOCOL.md`. Strictly headless — no async, no network, no
//! clock — so config validation, catalogs, and the plugin host share one
//! definition.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::config::FeedCapabilities;
use crate::error::SourceError;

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
}

impl PluginCapabilitiesWire {
    /// Convert wire capability flags into the chart's [`FeedCapabilities`].
    #[must_use]
    pub fn to_feed_capabilities(self) -> FeedCapabilities {
        FeedCapabilities {
            transport: true,
            book_capture: self.book_capture,
            history_paging: self.history_paging,
            history_boundary: None,
            traded_volume: self.traded_volume,
            deal_counter: self.deal_counter,
            ohlcv_history: self.ohlcv_history,
            ohlcv_generation: 0,
            ohlcv_daily_generation: 0,
            ohlcv_aggressor_split: self.ohlcv_aggressor_split,
            native_candle_intervals: self.native_candle_intervals,
            order_routing: self.order_routing,
        }
    }
}

impl From<PluginCapabilitiesWire> for FeedCapabilities {
    fn from(wire: PluginCapabilitiesWire) -> Self {
        wire.to_feed_capabilities()
    }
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
    pub command: Vec<String>,
    #[serde(default)]
    pub single_connection: bool,
    #[serde(default)]
    pub bridged: bool,
    #[serde(default)]
    pub default_symbols: Vec<String>,
}

/// Validate a plugin identifier: non-empty lowercase kebab-case (`a-z`, `0-9`,
/// `-`), starting and ending with an ASCII alphanumeric character, with no
/// consecutive hyphens.
///
/// # Errors
///
/// Returns a human-readable error explaining why `id` is invalid.
pub fn validate_plugin_id(id: &str) -> Result<(), SourceError> {
    if id.is_empty() {
        return Err(SourceError::invalid("plugin id must not be empty"));
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return Err(SourceError::invalid(format!(
            "plugin id '{id}' must start with a lowercase ASCII letter or digit"
        )));
    }
    let last = bytes[bytes.len() - 1];
    if !last.is_ascii_lowercase() && !last.is_ascii_digit() {
        return Err(SourceError::invalid(format!(
            "plugin id '{id}' must end with a lowercase ASCII letter or digit"
        )));
    }
    let mut prev_hyphen = false;
    for &b in bytes {
        if b == b'-' {
            if prev_hyphen {
                return Err(SourceError::invalid(format!(
                    "plugin id '{id}' must not contain consecutive hyphens"
                )));
            }
            prev_hyphen = true;
        } else if b.is_ascii_lowercase() || b.is_ascii_digit() {
            prev_hyphen = false;
        } else {
            return Err(SourceError::invalid(format!(
                "plugin id '{id}' must be lowercase kebab-case (a-z, 0-9, '-')"
            )));
        }
    }
    Ok(())
}

impl PluginManifest {
    /// Validate all manifest invariants before registering or launching a plugin.
    ///
    /// # Errors
    ///
    /// Returns a human-readable message describing the first violation found.
    pub fn validate(&self) -> Result<(), SourceError> {
        if self.schema != PLUGIN_MANIFEST_SCHEMA_V1 {
            return Err(SourceError::invalid(format!(
                "unsupported plugin manifest schema {} (expected {PLUGIN_MANIFEST_SCHEMA_V1})",
                self.schema
            )));
        }
        validate_plugin_id(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' has an empty name",
                self.id
            )));
        }
        if self.short_name.trim().is_empty() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' has an empty short_name",
                self.id
            )));
        }
        if self.chip.is_whitespace() || self.chip.is_control() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' has an invalid chip character",
                self.id
            )));
        }
        if self.version.trim().is_empty() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' has an empty version",
                self.id
            )));
        }
        if self.capabilities.is_empty() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' must declare at least one capability",
                self.id
            )));
        }
        if self.command.is_empty() || self.command[0].trim().is_empty() {
            return Err(SourceError::invalid(format!(
                "plugin '{}' must declare a non-empty command",
                self.id
            )));
        }
        for symbol in &self.default_symbols {
            if symbol.trim().is_empty() {
                return Err(SourceError::invalid(format!(
                    "plugin '{}' lists an empty default symbol",
                    self.id
                )));
            }
            if symbol.trim() != symbol {
                return Err(SourceError::invalid(format!(
                    "plugin '{}' lists default symbol '{symbol}' with surrounding whitespace",
                    self.id
                )));
            }
        }
        Ok(())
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
    #[serde(default)]
    pub deal_count: Option<u64>,
}

/// Wire order-book price level (`quantity == 0` removes a level in a delta).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginBookLevelWire {
    pub price: Decimal,
    pub quantity: Decimal,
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
    Trade {
        symbol: String,
        trade: PluginTradeWire,
    },
    TradesBatch {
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
    },
    BookDelta {
        symbol: String,
        timestamp_ms: i64,
        #[serde(default)]
        sequence: Option<u64>,
        bids: Vec<PluginBookLevelWire>,
        asks: Vec<PluginBookLevelWire>,
    },
    OhlcvHistory {
        request_id: u64,
        symbol: String,
        interval_ms: i64,
        candles: Vec<PluginCandleWire>,
        #[serde(default)]
        is_last: bool,
    },
    HistoryPrepended {
        request_id: u64,
        symbol: String,
        trades: Vec<PluginTradeWire>,
        #[serde(default)]
        exhausted: bool,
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
    },
    DealCounter {
        symbol: String,
        timestamp_ms: i64,
        deals: u64,
    },
    SymbolsList {
        request_id: u64,
        symbols: Vec<PluginSymbolInfoWire>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> PluginManifest {
        PluginManifest {
            schema: PLUGIN_MANIFEST_SCHEMA_V1,
            id: "cedro-b3".to_string(),
            name: "Cedro Crystal Data".to_string(),
            short_name: "CED".to_string(),
            chip: 'C',
            version: "0.1.0".to_string(),
            description: "B3 market data via Cedro Crystal Data.".to_string(),
            capabilities: vec![PluginCapabilityKind::MarketData],
            command: vec!["quantick-plugin-cedro".to_string()],
            single_connection: true,
            bridged: false,
            default_symbols: vec!["WINZ26".to_string(), "WDOZ26".to_string()],
        }
    }

    #[test]
    fn valid_manifest_passes_validation_and_toml_roundtrip() {
        let manifest = sample_manifest();
        assert!(manifest.validate().is_ok());

        let raw = toml::to_string(&manifest).expect("manifest serializes to toml");
        let parsed: PluginManifest = toml::from_str(&raw).expect("manifest parses from toml");
        assert_eq!(parsed, manifest);
        assert!(parsed.validate().is_ok());
    }

    #[test]
    fn manifest_validation_refuses_bad_schema_ids_and_commands() {
        let mut wrong_schema = sample_manifest();
        wrong_schema.schema = 2;
        assert!(wrong_schema.validate().is_err());

        for bad_id in [
            "",
            "Cedro",
            "cedro_b3",
            "-cedro",
            "cedro-",
            "cedro--b3",
            "cedro b3",
        ] {
            let mut m = sample_manifest();
            m.id = bad_id.to_string();
            assert!(m.validate().is_err(), "expected refusal for id '{bad_id}'");
        }

        let mut empty_name = sample_manifest();
        empty_name.name = "   ".to_string();
        assert!(empty_name.validate().is_err());

        let mut empty_short = sample_manifest();
        empty_short.short_name = String::new();
        assert!(empty_short.validate().is_err());

        let mut bad_chip = sample_manifest();
        bad_chip.chip = ' ';
        assert!(bad_chip.validate().is_err());

        let mut empty_version = sample_manifest();
        empty_version.version = String::new();
        assert!(empty_version.validate().is_err());

        let mut no_caps = sample_manifest();
        no_caps.capabilities.clear();
        assert!(no_caps.validate().is_err());

        let mut empty_cmd = sample_manifest();
        empty_cmd.command.clear();
        assert!(empty_cmd.validate().is_err());

        let mut blank_cmd = sample_manifest();
        blank_cmd.command = vec!["  ".to_string()];
        assert!(blank_cmd.validate().is_err());

        let mut padded_symbol = sample_manifest();
        padded_symbol.default_symbols = vec![" WINZ26 ".to_string()];
        assert!(padded_symbol.validate().is_err());
    }

    #[test]
    fn wire_capabilities_convert_to_feed_capabilities() {
        let wire = PluginCapabilitiesWire {
            book_capture: true,
            history_paging: true,
            traded_volume: true,
            deal_counter: true,
            ohlcv_history: true,
            ohlcv_aggressor_split: false,
            native_candle_intervals: true,
            order_routing: false,
        };
        let caps: FeedCapabilities = wire.into();
        assert!(caps.transport);
        assert!(caps.book_capture);
        assert!(caps.history_paging);
        assert_eq!(caps.history_boundary, None);
        assert!(caps.traded_volume);
        assert!(caps.deal_counter);
        assert!(caps.ohlcv_history);
        assert!(!caps.ohlcv_aggressor_split);
        assert!(caps.native_candle_intervals);
        assert!(!caps.order_routing);
    }

    #[test]
    fn host_to_plugin_messages_roundtrip_json() {
        let messages = vec![
            HostToPluginMsg::Ping { seq: 42 },
            HostToPluginMsg::SubscribeTape {
                symbol: "WINZ26".to_string(),
                backfill_count: Some(500),
            },
            HostToPluginMsg::UnsubscribeTape {
                symbol: "WINZ26".to_string(),
            },
            HostToPluginMsg::SubscribeBook {
                symbol: "WINZ26".to_string(),
                depth: Some(20),
            },
            HostToPluginMsg::UnsubscribeBook {
                symbol: "WINZ26".to_string(),
            },
            HostToPluginMsg::FetchOhlcv {
                request_id: 7,
                symbol: "WINZ26".to_string(),
                interval_ms: 60_000,
                span_ms: 86_400_000,
                before_ms: Some(1_700_000_000_000),
            },
            HostToPluginMsg::LoadOlder {
                request_id: 8,
                symbol: "WINZ26".to_string(),
                before_ms: 1_700_000_000_000,
                count: 1000,
            },
            HostToPluginMsg::ListSymbols {
                request_id: 9,
                query: Some("WIN".to_string()),
            },
            HostToPluginMsg::Shutdown,
        ];

        for msg in messages {
            let json = serde_json::to_string(&msg).expect("serialize host msg");
            assert!(json.contains("\"type\":\""), "missing type tag in {json}");
            let decoded: HostToPluginMsg =
                serde_json::from_str(&json).expect("deserialize host msg");
            assert_eq!(decoded, msg);
        }
    }

    #[test]
    fn plugin_to_host_messages_roundtrip_json() {
        let sample_trade = PluginTradeWire {
            timestamp_ms: 1_700_000_000_123,
            price: Decimal::new(131_250, 0),
            quantity: Decimal::new(5, 0),
            side: PluginTradeSide::Buy,
            trade_id: Some("t-1".to_string()),
            deal_count: Some(100),
        };
        let sample_level = PluginBookLevelWire {
            price: Decimal::new(131_255, 0),
            quantity: Decimal::new(12, 0),
        };
        let sample_candle = PluginCandleWire {
            open_time_ms: 1_700_000_000_000,
            close_time_ms: 1_700_000_059_999,
            open: Decimal::new(131_200, 0),
            high: Decimal::new(131_300, 0),
            low: Decimal::new(131_150, 0),
            close: Decimal::new(131_250, 0),
            volume: Decimal::new(250, 0),
            buy_volume: Some(Decimal::new(140, 0)),
            sell_volume: Some(Decimal::new(110, 0)),
            trade_count: Some(45),
        };

        let messages = vec![
            PluginToHostMsg::Hello {
                protocol: PLUGIN_PROTOCOL_VERSION_V1,
                plugin_id: "cedro-b3".to_string(),
                version: "0.1.0".to_string(),
                secret: "s3cr3t".to_string(),
                data_mode: PluginDataMode::Realtime,
                capabilities: PluginCapabilitiesWire {
                    book_capture: true,
                    traded_volume: true,
                    ..PluginCapabilitiesWire::default()
                },
            },
            PluginToHostMsg::Pong { seq: 42 },
            PluginToHostMsg::Notice {
                level: PluginNoticeLevel::Attention,
                symbol: Some("WINZ26".to_string()),
                headline: Some("Authentication failed".to_string()),
                next_step: Some("Check credentials in plugin config.".to_string()),
                unlisted: None,
            },
            PluginToHostMsg::SymbolCapabilities {
                symbol: "WINZ26".to_string(),
                data_mode: PluginDataMode::Delay,
                capabilities: PluginCapabilitiesWire {
                    traded_volume: true,
                    ..PluginCapabilitiesWire::default()
                },
            },
            PluginToHostMsg::TapeBackfill {
                symbol: "WINZ26".to_string(),
                trades: vec![sample_trade.clone()],
                complete: true,
            },
            PluginToHostMsg::Trade {
                symbol: "WINZ26".to_string(),
                trade: sample_trade.clone(),
            },
            PluginToHostMsg::TradesBatch {
                symbol: "WINZ26".to_string(),
                trades: vec![sample_trade.clone()],
            },
            PluginToHostMsg::BookSnapshot {
                symbol: "WINZ26".to_string(),
                timestamp_ms: 1_700_000_000_200,
                sequence: Some(10),
                bids: vec![sample_level.clone()],
                asks: vec![sample_level.clone()],
            },
            PluginToHostMsg::BookDelta {
                symbol: "WINZ26".to_string(),
                timestamp_ms: 1_700_000_000_250,
                sequence: Some(11),
                bids: vec![sample_level],
                asks: Vec::new(),
            },
            PluginToHostMsg::OhlcvHistory {
                request_id: 7,
                symbol: "WINZ26".to_string(),
                interval_ms: 60_000,
                candles: vec![sample_candle],
                is_last: true,
            },
            PluginToHostMsg::HistoryPrepended {
                request_id: 8,
                symbol: "WINZ26".to_string(),
                trades: vec![sample_trade],
                exhausted: false,
            },
            PluginToHostMsg::QuoteReference {
                symbol: "WINZ26".to_string(),
                timestamp_ms: 1_700_000_000_300,
                prev_close: Some(Decimal::new(131_000, 0)),
                open: Some(Decimal::new(131_100, 0)),
                high: Some(Decimal::new(131_400, 0)),
                low: Some(Decimal::new(130_900, 0)),
                last: Some(Decimal::new(131_250, 0)),
                tick_size: Some(Decimal::new(5, 0)),
                data_mode: PluginDataMode::Realtime,
            },
            PluginToHostMsg::DealCounter {
                symbol: "WINZ26".to_string(),
                timestamp_ms: 1_700_000_000_350,
                deals: 1234,
            },
            PluginToHostMsg::SymbolsList {
                request_id: 9,
                symbols: vec![PluginSymbolInfoWire {
                    symbol: "WINZ26".to_string(),
                    description: Some("Mini Ibovespa Future".to_string()),
                    exchange: Some("B3".to_string()),
                    tick_size: Some(Decimal::new(5, 0)),
                }],
            },
        ];

        for msg in messages {
            let json = serde_json::to_string(&msg).expect("serialize plugin msg");
            assert!(json.contains("\"type\":\""), "missing type tag in {json}");
            let decoded: PluginToHostMsg =
                serde_json::from_str(&json).expect("deserialize plugin msg");
            assert_eq!(decoded, msg);
        }
    }

    #[test]
    fn manifest_description_and_quote_reference_optional_fields_default() {
        let minimal_toml = r#"
            schema = 1
            id = "cedro-b3"
            name = "Cedro B3"
            short_name = "CED"
            chip = "C"
            version = "0.1.0"
            capabilities = ["market_data"]
            command = ["quantick-plugin-cedro"]
        "#;
        let manifest: PluginManifest =
            toml::from_str(minimal_toml).expect("manifest without description parses");
        assert!(manifest.description.is_empty());
        assert!(manifest.validate().is_ok());

        let minimal_quote = r#"{"type":"quote_reference","symbol":"WINZ26"}"#;
        let decoded: PluginToHostMsg =
            serde_json::from_str(minimal_quote).expect("quote_reference with defaults parses");
        assert_eq!(
            decoded,
            PluginToHostMsg::QuoteReference {
                symbol: "WINZ26".to_string(),
                timestamp_ms: 0,
                prev_close: None,
                open: None,
                high: None,
                low: None,
                last: None,
                tick_size: None,
                data_mode: PluginDataMode::Unknown,
            }
        );
    }
}
