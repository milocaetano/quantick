//! The facts of the providers built into quantick: a manifest each, with no
//! command.

use std::sync::LazyLock;

use quantick_plugin_protocol::{
    PLUGIN_MANIFEST_SCHEMA_V1, PLUGIN_RECOVERY_HINT, PluginCapabilitiesWire, PluginCapabilityKind,
    PluginFeed, PluginManifest,
};

use crate::history_reach::CAMPAIGN_PAGE_PRINTS;

/// The built-in MetaTrader provider's id. Its own rules ask for it by this:
/// side source, terminals, order venue, port checks and replay download.
pub const METATRADER: &str = "metatrader";

/// The look every crypto venue opens on.
pub const CRYPTO_LOOK: &str = "Crypto default";

/// What a public venue's reader is told to try.
const NETWORK_HINT: &str =
    "Check this machine's internet connection, then reconnect, or pick another feed.";

/// What every key of a manifest defaults to.
fn manifest(id: &str, name: &str, chip: char) -> PluginManifest {
    PluginManifest {
        schema: PLUGIN_MANIFEST_SCHEMA_V1,
        id: id.to_owned(),
        name: name.to_owned(),
        short_name: name.to_owned(),
        chip,
        version: env!("CARGO_PKG_VERSION").to_owned(),
        description: String::new(),
        capabilities: vec![PluginCapabilityKind::MarketData],
        command: Vec::new(),
        single_connection: false,
        bridged: false,
        default_symbols: Vec::new(),
        asset_families: Vec::new(),
        screen: Vec::new(),
        icon: String::new(),
        recovery_hint: PLUGIN_RECOVERY_HINT.to_owned(),
        opening_look: None,
        history_page_size: None,
        may_count_deals: true,
        starting_capabilities: PluginCapabilitiesWire::default(),
        feeds: Vec::new(),
        settings: Vec::new(),
    }
}

/// A public crypto venue. Every print is an execution with its real size.
fn crypto(id: &str, name: &str, chip: char) -> PluginManifest {
    PluginManifest {
        recovery_hint: NETWORK_HINT.to_owned(),
        opening_look: Some(CRYPTO_LOOK.to_owned()),
        may_count_deals: false,
        starting_capabilities: PluginCapabilitiesWire {
            book_capture: true,
            history_paging: true,
            traded_volume: true,
            ohlcv_history: true,
            ohlcv_aggressor_split: true,
            native_candle_intervals: true,
            ..PluginCapabilitiesWire::default()
        },
        ..manifest(id, name, chip)
    }
}

/// USD-M perpetuals share their names with Spot, so theirs carry the suffix.
fn crypto_perpetuals(id: &str, name: &str, chip: char) -> PluginManifest {
    let mut facts = crypto(id, name, chip);
    facts.feeds = vec![PluginFeed {
        id: id.to_owned(),
        name: name.to_owned(),
        symbol_suffix: Some(crate::perpetual::SUFFIX.to_owned()),
        ..PluginFeed::default()
    }];
    facts
}

/// `recentTrades` is a short recovery window, not a pageable history: older
/// trades are withheld, never made up out of the candles, which the venue does
/// keep for months.
fn hyperliquid() -> PluginManifest {
    let mut facts = crypto("hyperliquid", "Hyperliquid", 'H');
    facts.starting_capabilities.history_paging = false;
    facts.starting_capabilities.ohlcv_aggressor_split = false;
    facts
}

/// The bridge streams the terminal's Depth of Market; whether a session really
/// has one is learned at hello. Candle history starts off: here it means "a
/// block is in hand", which only the bridge's own push makes true, and a
/// consumer told otherwise would cache an empty answer and never ask again.
fn metatrader() -> PluginManifest {
    PluginManifest {
        capabilities: vec![
            PluginCapabilityKind::MarketData,
            PluginCapabilityKind::Execution,
        ],
        bridged: true,
        // The one data path through an application the trader can restart.
        recovery_hint: "Check that MetaTrader 5 is running and the QuantickBridge chart is \
                        still attached."
            .to_owned(),
        // The local bridge serves one capped block per loop.
        history_page_size: Some(CAMPAIGN_PAGE_PRINTS),
        starting_capabilities: PluginCapabilitiesWire {
            book_capture: true,
            traded_volume: true,
            order_routing: true,
            ..PluginCapabilitiesWire::default()
        },
        ..manifest(METATRADER, "MetaTrader 5", '5')
    }
}

static BUILT_IN: LazyLock<[PluginManifest; 4]> = LazyLock::new(|| {
    [
        crypto("binance", "Binance", 'B'),
        crypto_perpetuals("binance-futures", "Binance Futures", 'B'),
        hyperliquid(),
        metatrader(),
    ]
});

/// A plugin nothing is known of: bridged, its chip a `P`.
static UNKNOWN: LazyLock<PluginManifest> = LazyLock::new(|| PluginManifest {
    bridged: true,
    ..manifest(super::PLUGIN_PROVIDER, "Plugin", 'P')
});

/// The providers built into quantick. Each is listed and switched off like an
/// installed plugin, under its manifest's id.
#[must_use]
pub fn built_in_providers() -> &'static [PluginManifest] {
    BUILT_IN.as_slice()
}

/// What quantick knows of the provider `id` before any plugin is asked.
#[must_use]
pub fn provider_manifest(id: &str) -> &'static PluginManifest {
    let built_in = BUILT_IN.iter().find(|manifest| manifest.id == id);
    built_in.unwrap_or(&UNKNOWN)
}
