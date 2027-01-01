//! The [`Trade`] input type and aggressor [`Side`].

use rust_decimal::Decimal;

/// The aggressor (taker) side of a trade: the side that removed liquidity.
/// # Venue mappings
/// A venue's `is_buyer_maker` `true` is [`Side::Sell`], `false` is [`Side::Buy`] ([`Side::from_buyer_is_maker`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// A buy-initiated (taker-buy) trade — the aggressor lifted the offer.
    Buy,
    /// A sell-initiated (taker-sell) trade — the aggressor hit the bid.
    Sell,
}

impl Side {
    /// Map a venue's `is_buyer_maker` flag to the aggressor side; see [type docs](Side#venue-mappings).
    #[must_use]
    pub fn from_buyer_is_maker(is_buyer_maker: bool) -> Self {
        if is_buyer_maker {
            Side::Sell
        } else {
            Side::Buy
        }
    }

    /// The lower-case token used in fixture files: `"buy"` or `"sell"`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Buy => "buy",
            Side::Sell => "sell",
        }
    }

    /// The other side: [`Side::Buy`] for [`Side::Sell`] and vice versa.
    #[must_use]
    pub fn opposite(self) -> Self {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

/// A single executed trade: the engine's sole input, the smallest execution unit a source
/// publishes. [`agg_id`](Trade::agg_id) is monotonic per source stream, venue-assigned or synthetic.
/// Prices and quantities are [`Decimal`] (exact); timestamps are exchange epoch ms, never a clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    /// Source trade id, monotonic within one symbol/session stream.
    pub agg_id: u64,
    /// Trade time, in milliseconds since the Unix epoch.
    pub timestamp_ms: i64,
    /// Execution price.
    pub price: Decimal,
    /// Executed quantity, in base-asset units.
    pub quantity: Decimal,
    /// Aggressor side (see [`Side`]).
    pub side: Side,
}

impl Trade {
    /// Notional value of the trade: `price * quantity`.
    /// Saturates at [`Decimal::MAX`] instead of panicking: feed input is untrusted and must never
    /// panic a builder, backtest or bot.
    #[must_use]
    pub fn notional(&self) -> Decimal {
        self.price.saturating_mul(self.quantity)
    }
}

/// One reading of a venue's session deal counter, as the MetaTrader bridge reports it. No bar is
/// cut from it; the type is what `quantick-feed-mt5` hands its plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DealSample {
    /// When the reading was taken, epoch ms on the tape's own clock (the prints' clock).
    pub time_ms: i64,
    /// Deals the venue had counted for the session at that instant.
    pub session_deals: u64,
}

#[cfg(test)]
#[path = "trade_tests.rs"]
mod trade_tests;
