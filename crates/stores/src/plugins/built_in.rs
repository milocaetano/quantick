//! The market providers built into quantick. Each is listed and switched off
//! like an installed plugin, under an id of its own.

use quantick_sources::config::ProviderKind;

/// One provider built into quantick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltInProvider {
    pub id: &'static str,
    pub name: &'static str,
    pub provider: ProviderKind,
    /// Whether the config may also grant it orders.
    pub executes: bool,
}

const fn market_data(
    id: &'static str,
    name: &'static str,
    provider: ProviderKind,
) -> BuiltInProvider {
    BuiltInProvider {
        id,
        name,
        provider,
        executes: false,
    }
}

pub static BUILT_IN_PROVIDERS: [BuiltInProvider; 4] = [
    market_data("binance", "Binance", ProviderKind::Binance),
    market_data(
        "binance-futures",
        "Binance Futures",
        ProviderKind::BinanceFutures,
    ),
    market_data("hyperliquid", "Hyperliquid", ProviderKind::Hyperliquid),
    BuiltInProvider {
        executes: true,
        ..market_data("metatrader", "MetaTrader 5", ProviderKind::MetaTrader)
    },
];
