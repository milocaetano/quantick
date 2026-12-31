//! The facts of the providers built into quantick: a manifest each, with no
//! command.

use std::sync::LazyLock;

use quantick_plugin_protocol::{
    PLUGIN_MANIFEST_SCHEMA_V1, PLUGIN_RECOVERY_HINT, PluginCapabilitiesWire, PluginCapabilityKind,
    PluginManifest,
};

use crate::history_reach::CAMPAIGN_PAGE_PRINTS;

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
        ..manifest("metatrader", "MetaTrader 5", '5')
    }
}

/// In the order of [`super::ProviderKind`]'s variants. The last is a plugin
/// nothing is known of yet: bridged, its chip a `P`.
pub(super) static MANIFESTS: LazyLock<[PluginManifest; 5]> = LazyLock::new(|| {
    [
        crypto("binance", "Binance", 'B'),
        crypto("binance-futures", "Binance Futures", 'B'),
        hyperliquid(),
        metatrader(),
        PluginManifest {
            bridged: true,
            ..manifest("plugin", "Plugin", 'P')
        },
    ]
});
