//! The [`Bar`] output type.

use rust_decimal::Decimal;

use crate::{Side, Trade};

/// A closed or in-progress bar: the summary of the trades in one sampling bucket.
/// Buy and sell volume are stored apart so delta and CVD stay exact. Closed or partial
/// is known from where the bar came from, not from its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// Timestamp of the first trade in the bar (epoch ms).
    pub open_time: i64,
    /// Timestamp of the latest-stamped trade in the bar (epoch ms); never before `open_time`.
    pub close_time: i64,
    /// Price of the first trade.
    pub open: Decimal,
    /// Highest trade price in the bar.
    pub high: Decimal,
    /// Lowest trade price in the bar.
    pub low: Decimal,
    /// Price of the trade stamped `close_time`; of several, the last to arrive.
    pub close: Decimal,
    /// Quantity traded on the buy (taker-buy) side.
    pub buy_volume: Decimal,
    /// Quantity traded on the sell (taker-sell) side.
    pub sell_volume: Decimal,
    /// Number of trades aggregated into the bar.
    pub trade_count: u64,
}

impl Bar {
    /// Open a fresh one-trade bar on `trade`.
    /// With [`extend`](Bar::extend) this is the one fold every builder and consumer shares,
    /// so a prefix of the tape summarises to the same numbers everywhere.
    #[must_use]
    pub fn opened_by(trade: &Trade) -> Self {
        let (buy_volume, sell_volume) = split_volume(trade);
        Self {
            open_time: trade.timestamp_ms,
            close_time: trade.timestamp_ms,
            open: trade.price,
            high: trade.price,
            low: trade.price,
            close: trade.price,
            buy_volume,
            sell_volume,
            trade_count: 1,
        }
    }

    /// Fold `trade` into this in-progress bar. See [`opened_by`](Bar::opened_by).
    ///
    /// The close rule (#1355): the close is the print with the latest timestamp, and a stamp tie
    /// goes to the later arrival. A print stamped before `close_time` arrived out of order: it
    /// adds its volume, count and extremes but never moves the open, the close or their stamps,
    /// so `open_time <= close_time` always holds. Builders that label such a print count it.
    pub fn extend(&mut self, trade: &Trade) {
        self.high = self.high.max(trade.price);
        self.low = self.low.min(trade.price);
        if trade.timestamp_ms >= self.close_time {
            self.close = trade.price;
            self.close_time = trade.timestamp_ms;
        }
        // Saturating for the same reason as a builder's accumulator: untrusted
        // feed quantities must not panic if a running side total overflows.
        match trade.side {
            Side::Buy => self.buy_volume = self.buy_volume.saturating_add(trade.quantity),
            Side::Sell => self.sell_volume = self.sell_volume.saturating_add(trade.quantity),
        }
        self.trade_count += 1;
    }

    /// Fold `later`, the bar that follows this one, into this one.
    /// Keeps the first open and stamp, takes extremes, and adds volumes and counts (saturating).
    /// The close follows [`extend`](Bar::extend)'s rule: `later`'s close and stamp replace this
    /// one's unless `later` closed earlier.
    pub fn absorb(&mut self, later: &Self) {
        self.high = self.high.max(later.high);
        self.low = self.low.min(later.low);
        if later.close_time >= self.close_time {
            self.close = later.close;
            self.close_time = later.close_time;
        }
        self.buy_volume = self.buy_volume.saturating_add(later.buy_volume);
        self.sell_volume = self.sell_volume.saturating_add(later.sell_volume);
        self.trade_count = self.trade_count.saturating_add(later.trade_count);
    }

    /// Total traded quantity: `buy_volume + sell_volume`; saturates instead of panicking.
    #[must_use]
    pub fn volume(&self) -> Decimal {
        self.buy_volume.saturating_add(self.sell_volume)
    }

    /// Order-flow delta: `buy_volume - sell_volume`; saturates instead of panicking.
    #[must_use]
    pub fn delta(&self) -> Decimal {
        self.buy_volume.saturating_sub(self.sell_volume)
    }
}

/// A trade contributes its quantity to exactly one side.
fn split_volume(trade: &Trade) -> (Decimal, Decimal) {
    match trade.side {
        Side::Buy => (trade.quantity, Decimal::ZERO),
        Side::Sell => (Decimal::ZERO, trade.quantity),
    }
}

#[cfg(test)]
#[path = "bar_tests.rs"]
mod bar_tests;
