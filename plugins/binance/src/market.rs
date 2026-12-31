//! Binance market identity and public endpoint routing. The display suffix
//! identifies a perpetual; it never reaches Binance's wire symbol.

/// What a perpetual's symbol carries in quantick; it never reaches the venue.
pub const SUFFIX: &str = ".p";

/// One independently sequenced Binance market.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BinanceMarket {
    /// The existing cash-market source.
    #[default]
    Spot,
    /// USDT-margined perpetual futures.
    UsdM,
}

impl BinanceMarket {
    /// The market a symbol names: every request says only the symbol.
    #[must_use]
    pub fn of(symbol: &str) -> Self {
        if symbol.to_ascii_lowercase().ends_with(SUFFIX) {
            Self::UsdM
        } else {
            Self::Spot
        }
    }

    /// Public REST origin for this market.
    #[must_use]
    pub const fn rest_base(self) -> &'static str {
        match self {
            Self::Spot => "https://api.binance.com",
            Self::UsdM => "https://fapi.binance.com",
        }
    }

    /// REST path prefix shared by trades, depth and candles.
    #[must_use]
    pub const fn rest_prefix(self) -> &'static str {
        match self {
            Self::Spot => "/api/v3",
            Self::UsdM => "/fapi/v1",
        }
    }

    /// Raw aggregate-trade socket origin/path.
    #[must_use]
    pub const fn trade_ws_base(self) -> &'static str {
        match self {
            Self::Spot => "wss://stream.binance.com:9443/ws",
            Self::UsdM => "wss://fstream.binance.com/market/ws",
        }
    }

    /// Depth and aggregate trades use different Futures socket services.
    #[must_use]
    pub const fn depth_ws_base(self) -> &'static str {
        match self {
            Self::Spot => "wss://stream.binance.com:9443/ws",
            Self::UsdM => "wss://fstream.binance.com/public/ws",
        }
    }

    /// Exchange symbol; `.p` is an application display identity only.
    #[must_use]
    pub fn wire_symbol(self, symbol: &str) -> String {
        match self {
            Self::Spot => symbol.to_ascii_uppercase(),
            Self::UsdM => {
                let upper = symbol.to_ascii_uppercase();
                let suffix = SUFFIX.to_ascii_uppercase();
                upper.strip_suffix(&suffix).unwrap_or(&upper).to_owned()
            }
        }
    }

    /// Canonical identity on the application's independent market channels.
    #[must_use]
    pub fn display_symbol(self, symbol: &str) -> String {
        match self {
            Self::Spot => self.wire_symbol(symbol),
            Self::UsdM => format!("{}{SUFFIX}", self.wire_symbol(symbol)),
        }
    }

    /// The error code this market answers an `aggTrades` page with once the
    /// IDs asked for are older than its retention: history ends there,
    /// nothing failed. `None` where the market keeps its whole history.
    #[must_use]
    pub const fn history_expired_code(self) -> Option<i64> {
        match self {
            Self::Spot => None,
            Self::UsdM => Some(-4166),
        }
    }

    /// Maximum depth snapshot supported by this market.
    #[must_use]
    pub const fn max_depth(self) -> u16 {
        match self {
            Self::Spot => 5_000,
            Self::UsdM => 1_000,
        }
    }
}

#[cfg(test)]
#[path = "market_tests.rs"]
mod market_tests;
